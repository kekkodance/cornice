//! Minimal local HTTP + RFC 6455 WebSocket Chrome DevTools Protocol client.

use crate::json::{json_escape_str, Json, JsonParser};
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const CDP_HOST: &str = "127.0.0.1";
pub const STEAM_UI_ORIGIN: &str = "https://steamloopback.host";
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_WS_MESSAGE_LEN: usize = 16 * 1024 * 1024;
const MAX_HTTP_RESPONSE_LEN: u64 = 4 * 1024 * 1024;
const WS_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(60);
pub const WS_POLL_INTERVAL: Duration = Duration::from_secs(2);

pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    for chunk in msg.as_chunks::<64>().0 {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC_u32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn next_nonce_bytes() -> [u8; 20] {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut seed = Vec::with_capacity(28);
    seed.extend_from_slice(&nanos.to_le_bytes());
    seed.extend_from_slice(&pid.to_le_bytes());
    seed.extend_from_slice(&seq.to_le_bytes());
    sha1(&seed)
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

fn decode_chunked(body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < body.len() {
        let crlf = body[pos..].windows(2).position(|w| w == b"\r\n")?;
        let size_line = std::str::from_utf8(&body[pos..pos + crlf]).ok()?;
        let size_hex = size_line.split(';').next()?.trim();
        let chunk_len = usize::from_str_radix(size_hex, 16).ok()?;
        pos = pos.checked_add(crlf)?.checked_add(2)?;
        if chunk_len == 0 {
            if body.get(pos..pos + 2) == Some(b"\r\n")
                || body[pos..].windows(4).any(|w| w == b"\r\n\r\n")
            {
                return Some(out);
            }
            return None;
        }
        let end = pos.checked_add(chunk_len)?;
        if end > body.len() {
            return None;
        }
        out.extend_from_slice(&body[pos..end]);
        pos = end;
        if body.get(pos..pos + 2) != Some(b"\r\n") {
            return None;
        }
        pos += 2;
    }
    None
}

fn parse_content_length(hdr_str: &str) -> Option<usize> {
    for line in hdr_str.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                return v.trim().parse().ok();
            }
        }
    }
    None
}

fn is_chunked_encoding(hdr_str: &str) -> bool {
    for line in hdr_str.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
            {
                return true;
            }
        }
    }
    false
}

pub fn http_get_localhost(port: u16, path: &str) -> io::Result<String> {
    let addr: SocketAddr = format!("{}:{}", CDP_HOST, port)
        .parse()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;

    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n\r\n",
        path, CDP_HOST, port
    );
    stream.write_all(req.as_bytes())?;

    let mut raw = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut hdr_end_opt: Option<usize> = None;
    let mut content_len: Option<usize> = None;
    let mut is_chunked = false;
    let mut decoded_chunked: Option<Vec<u8>> = None;

    while (raw.len() as u64) < MAX_HTTP_RESPONSE_LEN {
        let n = match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        raw.extend_from_slice(&tmp[..n]);

        if hdr_end_opt.is_none() {
            if let Some(end) = find_header_end(&raw) {
                let hdr_str = String::from_utf8_lossy(&raw[..end]);
                let status_line = hdr_str.lines().next().unwrap_or("");
                let status_code = status_line.split_whitespace().nth(1).unwrap_or("");
                if !status_line.starts_with("HTTP/") || status_code != "200" {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("unexpected HTTP status: {}", status_line),
                    ));
                }
                content_len = parse_content_length(&hdr_str);
                is_chunked = is_chunked_encoding(&hdr_str);
                hdr_end_opt = Some(end);
            }
        }

        if let Some(hdr_end) = hdr_end_opt {
            if is_chunked {
                if let Some(decoded) = decode_chunked(&raw[hdr_end..]) {
                    decoded_chunked = Some(decoded);
                    break;
                }
            } else if let Some(cl) = content_len {
                if (hdr_end as u64).saturating_add(cl as u64) > MAX_HTTP_RESPONSE_LEN {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "HTTP Content-Length too large",
                    ));
                }
                if raw.len() >= hdr_end.saturating_add(cl) {
                    break;
                }
            }
        }
    }

    let hdr_end = hdr_end_opt
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "malformed HTTP response"))?;
    let decoded = if is_chunked {
        match decoded_chunked {
            Some(d) => d,
            None => decode_chunked(&raw[hdr_end..]).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "invalid chunked body")
            })?,
        }
    } else if let Some(cl) = content_len {
        let needed = hdr_end.saturating_add(cl);
        if raw.len() < needed {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated HTTP response",
            ));
        }
        raw[hdr_end..needed].to_vec()
    } else {
        if (raw.len() as u64) >= MAX_HTTP_RESPONSE_LEN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP response too large",
            ));
        }
        raw[hdr_end..].to_vec()
    };
    Ok(String::from_utf8_lossy(&decoded).into_owned())
}

pub fn parse_ws_url(url: &str) -> Option<(String, u16, String)> {
    let rest = url.strip_prefix("ws://")?;
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if path.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return None;
    }
    let (host, port) = if let Some(after_bracket) = host_port.strip_prefix('[') {
        let end_bracket = after_bracket.find(']')?;
        let host = after_bracket[..end_bracket].to_string();
        let tail = &after_bracket[end_bracket + 1..];
        let port = if tail.is_empty() {
            80
        } else {
            tail.strip_prefix(':')?.parse().ok()?
        };
        (host, port)
    } else {
        match host_port.rfind(':') {
            Some(idx) => (
                host_port[..idx].to_string(),
                host_port[idx + 1..].parse().ok()?,
            ),
            None => (host_port.to_string(), 80),
        }
    };
    Some((host, port, path.to_string()))
}

pub struct WebSocket {
    stream: TcpStream,
    buf: Vec<u8>,
    awaiting_pong: bool,
    last_rx: Instant,
    last_ping: Instant,
    read_timeout: Duration,
}

impl WebSocket {
    pub fn connect(ws_url: &str) -> io::Result<Self> {
        let (host, port, path) = parse_ws_url(ws_url)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid ws URL"))?;
        let ip: IpAddr = if host.eq_ignore_ascii_case("localhost") {
            IpAddr::from([127, 0, 0, 1])
        } else {
            host.parse()
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?
        };
        if !ip.is_loopback() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "refusing non-loopback CDP WebSocket target",
            ));
        }
        let addr = SocketAddr::new(ip, port);
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;

        let nonce = next_nonce_bytes();
        let key = base64_encode(&nonce[..16]);
        let host_hdr = if host.contains(':') {
            format!("[{}]", host)
        } else {
            host.clone()
        };
        let req = format!(
            "GET {} HTTP/1.1\r\n\
             Host: {}:{}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n",
            path, host_hdr, port, key
        );
        stream.write_all(req.as_bytes())?;

        let mut resp = Vec::new();
        let mut tmp = [0u8; 4096];
        let hdr_end = loop {
            let n = match stream.read(&mut tmp) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "WS handshake EOF",
                ));
            }
            resp.extend_from_slice(&tmp[..n]);
            if let Some(end) = find_header_end(&resp) {
                break end;
            }
            if resp.len() > 65536 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "WS handshake too large",
                ));
            }
        };

        let hdr_str = String::from_utf8_lossy(&resp[..hdr_end]);
        let status_line = hdr_str.lines().next().unwrap_or("");
        if status_line.split_whitespace().nth(1) != Some("101") {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                format!("WS handshake rejected: {}", status_line),
            ));
        }

        let expected = base64_encode(&sha1(format!("{}{}", key, WS_GUID).as_bytes()));
        let accept_ok = hdr_str.lines().skip(1).any(|line| {
            line.split_once(':').is_some_and(|(k, v)| {
                k.trim().eq_ignore_ascii_case("sec-websocket-accept") && v.trim() == expected
            })
        });
        if !accept_ok {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid Sec-WebSocket-Accept",
            ));
        }

        let leftover = resp[hdr_end..].to_vec();
        stream.set_read_timeout(Some(WS_POLL_INTERVAL))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        let now = Instant::now();
        Ok(Self {
            stream,
            buf: leftover,
            awaiting_pong: false,
            last_rx: now,
            last_ping: now,
            read_timeout: WS_POLL_INTERVAL,
        })
    }

    pub fn set_poll_interval(&mut self, dur: Duration) -> io::Result<()> {
        if self.read_timeout != dur {
            self.stream.set_read_timeout(Some(dur))?;
            self.read_timeout = dur;
        }
        Ok(())
    }

    fn read_exact_buf(&mut self, n: usize) -> io::Result<Vec<u8>> {
        let mut tmp = [0u8; 4096];
        while self.buf.len() < n {
            let read = match self.stream.read(&mut tmp) {
                Ok(r) => r,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            if read == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "WebSocket closed",
                ));
            }
            self.buf.extend_from_slice(&tmp[..read]);
        }
        let out: Vec<u8> = self.buf.drain(..n).collect();
        Ok(out)
    }

    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let mask_full = next_nonce_bytes();
        let mask = [mask_full[0], mask_full[1], mask_full[2], mask_full[3]];
        let len = payload.len();

        let mut frame = Vec::with_capacity(len + 14);
        frame.push(0x80 | (opcode & 0x0F));
        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len < 65536 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i & 3]);
        }
        self.stream.write_all(&frame)
    }

    pub fn send_text(&mut self, text: &str) -> io::Result<()> {
        self.send_frame(0x1, text.as_bytes())
    }

    pub fn recv_text_or_tick(&mut self) -> io::Result<Option<String>> {
        let mut fragments = Vec::new();
        let mut in_text_message = false;
        loop {
            let hdr = match self.read_exact_buf(2) {
                Ok(h) => h,
                Err(e)
                    if (e.kind() == io::ErrorKind::WouldBlock
                        || e.kind() == io::ErrorKind::TimedOut)
                        && self.buf.is_empty()
                        && fragments.is_empty()
                        && !in_text_message =>
                {
                    if self.awaiting_pong {
                        if self.last_ping.elapsed() >= WS_HEARTBEAT_INTERVAL {
                            return Err(io::Error::new(
                                io::ErrorKind::TimedOut,
                                "WebSocket heartbeat timed out",
                            ));
                        }
                    } else if self.last_rx.elapsed() >= WS_HEARTBEAT_INTERVAL {
                        self.awaiting_pong = true;
                        self.last_ping = Instant::now();
                        self.send_frame(0x9, b"hb")?;
                    }
                    return Ok(None);
                }
                Err(e) => return Err(e),
            };
            self.awaiting_pong = false;
            self.last_rx = Instant::now();
            let fin = (hdr[0] & 0x80) != 0;
            let opcode = hdr[0] & 0x0F;
            let masked = (hdr[1] & 0x80) != 0;
            let mut len = (hdr[1] & 0x7F) as u64;
            if len == 126 {
                let ext = self.read_exact_buf(2)?;
                len = u16::from_be_bytes([ext[0], ext[1]]) as u64;
            } else if len == 127 {
                let ext = self.read_exact_buf(8)?;
                len = u64::from_be_bytes([
                    ext[0], ext[1], ext[2], ext[3], ext[4], ext[5], ext[6], ext[7],
                ]);
            }
            if len > MAX_WS_MESSAGE_LEN as u64 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "WebSocket frame too large",
                ));
            }
            let mask = if masked {
                Some(self.read_exact_buf(4)?)
            } else {
                None
            };
            let mut payload = self.read_exact_buf(len as usize)?;
            if let Some(m) = mask {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= m[i & 3];
                }
            }

            match opcode {
                0x8 => {
                    return Err(io::Error::new(
                        io::ErrorKind::ConnectionReset,
                        "WebSocket peer closed",
                    ));
                }
                0x9 => {
                    self.send_frame(0xA, &payload)?;
                }
                0xA => {}
                0x1 => {
                    fragments.clear();
                    fragments.extend_from_slice(&payload);
                    if fin {
                        return Ok(Some(String::from_utf8_lossy(&fragments).into_owned()));
                    }
                    in_text_message = true;
                }
                0x0 => {
                    if !in_text_message {
                        continue;
                    }
                    if fragments.len().saturating_add(payload.len()) > MAX_WS_MESSAGE_LEN {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "WebSocket message too large",
                        ));
                    }
                    fragments.extend_from_slice(&payload);
                    if fin {
                        return Ok(Some(String::from_utf8_lossy(&fragments).into_owned()));
                    }
                }
                0x2 => {
                    fragments.clear();
                    in_text_message = false;
                }
                _ => {}
            }
        }
    }
}

pub fn is_steam_ui_url(url: &str) -> bool {
    url == STEAM_UI_ORIGIN
        || url
            .strip_prefix(STEAM_UI_ORIGIN)
            .is_some_and(|path| path.starts_with('/'))
}

pub fn select_steam_target(body: &str, port: u16) -> Option<String> {
    let json = JsonParser::parse(body)?;
    let items = json.as_arr()?;
    let mut matches = items.iter().filter_map(|item| {
        if item.get("title")?.as_str()? != "SharedJSContext"
            || item.get("type")?.as_str()? != "page"
            || !is_steam_ui_url(item.get("url")?.as_str()?)
        {
            return None;
        }
        let url = item.get("webSocketDebuggerUrl")?.as_str()?;
        let (host, target_port, path) = parse_ws_url(url)?;
        (target_port == port
            && matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1")
            && path
                .strip_prefix("/devtools/page/")
                .is_some_and(|id| !id.is_empty()))
        .then_some(url)
    });
    let target = matches.next()?;
    matches.next().is_none().then(|| target.to_owned())
}

pub fn find_shared_js_target(port: u16) -> Option<String> {
    let body = http_get_localhost(port, "/json").ok()?;
    select_steam_target(&body, port)
}

pub fn cdp_send(
    ws: &mut WebSocket,
    next_id: &mut u64,
    method: &str,
    params_json: Option<&str>,
) -> io::Result<u64> {
    let id = *next_id;
    *next_id += 1;
    let msg = match params_json {
        Some(p) => format!(
            "{{\"id\":{},\"method\":{},\"params\":{}}}",
            id,
            json_escape_str(method),
            p
        ),
        None => format!("{{\"id\":{},\"method\":{}}}", id, json_escape_str(method)),
    };
    ws.send_text(&msg)?;
    Ok(id)
}

pub fn evaluate(
    ws: &mut WebSocket,
    next_id: &mut u64,
    context: u64,
    expression: &str,
) -> io::Result<u64> {
    cdp_send(
        ws,
        next_id,
        "Runtime.evaluate",
        Some(&format!(
            "{{\"contextId\":{},\"expression\":{},\"returnByValue\":true}}",
            context,
            json_escape_str(expression)
        )),
    )
}

pub fn main_world_id(params: &Json, root_frame: &str) -> Option<u64> {
    let context = params.get("context")?;
    let aux = context.get("auxData")?;
    if context.get("origin")?.as_str()? == STEAM_UI_ORIGIN
        && aux.get("isDefault")?.as_bool()?
        && aux.get("frameId")?.as_str()? == root_frame
    {
        context.get("id")?.as_u64()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn test_sha1_and_ws_accept_rfc6455() {
        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        let accept = base64_encode(&sha1(format!("{}{}", key, WS_GUID).as_bytes()));
        assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn test_select_steam_target_strict() {
        let body = r#"[
            {"title": "Other", "type": "page", "url": "https://steamloopback.host/", "webSocketDebuggerUrl": "ws://127.0.0.1:8080/devtools/page/1"},
            {"title": "SharedJSContext", "type": "page", "url": "https://steamloopback.host/routes/library/home", "webSocketDebuggerUrl": "ws://127.0.0.1:8080/devtools/page/2"}
        ]"#;
        assert_eq!(
            select_steam_target(body, 8080).as_deref(),
            Some("ws://127.0.0.1:8080/devtools/page/2")
        );
        assert_eq!(select_steam_target(body, 9999), None);
    }

    #[test]
    fn test_decode_chunked() {
        let payload = b"hello 0\r\n\r\n world";
        let encoded = format!(
            "{:x}\r\n{}\r\n0\r\n\r\n",
            payload.len(),
            std::str::from_utf8(payload).unwrap()
        );
        assert_eq!(decode_chunked(encoded.as_bytes()), Some(payload.to_vec()));
        assert_eq!(decode_chunked(b"5\r\nhello\r\n"), None);
    }

    #[test]
    fn test_ws_loopback_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().expect("accept");
            let mut req_buf = [0u8; 4096];
            let n = conn.read(&mut req_buf).expect("read");
            let req = String::from_utf8_lossy(&req_buf[..n]);
            let key = req
                .lines()
                .find_map(|l| l.strip_prefix("Sec-WebSocket-Key:"))
                .expect("key")
                .trim()
                .to_string();
            let accept = base64_encode(&sha1(format!("{}{}", key, WS_GUID).as_bytes()));
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                accept
            );
            conn.write_all(resp.as_bytes()).expect("write resp");
            conn.write_all(&[0x81, 2, b'o', b'k']).expect("write ok");
        });
        let mut ws = WebSocket::connect(&format!("ws://127.0.0.1:{}/devtools/page/T", port))
            .expect("connect");
        assert_eq!(
            ws.recv_text_or_tick().expect("recv"),
            Some("ok".to_string())
        );
        server.join().expect("server");
    }
}
