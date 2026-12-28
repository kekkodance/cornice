//! Unix domain socket IPC between unprivileged `cornice ui` and root `corniced`.
//!
//! Enforces Linux `SO_PEERCRED` UID verification on every accepted connection
//! so only the configured Steam Frame owner user (or root) may issue allowlisted
//! typed RPC requests.

use crate::json::Json;
use std::time::Duration;

#[cfg(unix)]
pub const CONTROL_SOCK_PATH: &str = "/run/cornice/control.sock";
#[cfg(unix)]
const MAX_LINE_BYTES: usize = 64 * 1024;

#[cfg(unix)]
mod unix_impl {
    use super::*;
    use crate::json::JsonParser;
    use std::env;
    use std::fs;
    use std::io::{self, BufRead, BufReader, Write};
    use std::os::fd::{AsRawFd, FromRawFd, RawFd};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;

    // Linux generic values (identical on aarch64 and x86_64)
    const SOL_SOCKET: i32 = 1;
    const SO_PEERCRED: i32 = 17;

    #[repr(C)]
    struct Ucred {
        pid: i32,
        uid: u32,
        gid: u32,
    }

    extern "C" {
        fn getsockopt(
            sockfd: i32,
            level: i32,
            optname: i32,
            optval: *mut std::ffi::c_void,
            optlen: *mut u32,
        ) -> i32;
    }

    pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
        let mut cred = Ucred {
            pid: 0,
            uid: u32::MAX,
            gid: u32::MAX,
        };
        let mut len = std::mem::size_of::<Ucred>() as u32;
        let rc = unsafe {
            getsockopt(
                stream.as_raw_fd(),
                SOL_SOCKET,
                SO_PEERCRED,
                (&mut cred as *mut Ucred).cast(),
                &mut len,
            )
        };
        if rc != 0 || len as usize != std::mem::size_of::<Ucred>() {
            return Err(io::Error::last_os_error());
        }
        Ok(cred.uid)
    }

    pub fn bind_or_inherit_listener(path: &Path) -> io::Result<(UnixListener, bool)> {
        // Check systemd socket activation (SD_LISTEN_FDS_START = 3)
        if env::var("LISTEN_FDS").ok().as_deref() == Some("1") {
            let listen_pid = env::var("LISTEN_PID")
                .ok()
                .and_then(|s| s.parse::<u32>().ok());
            if listen_pid.is_none() || listen_pid == Some(std::process::id()) {
                let fd: RawFd = 3;
                let listener = unsafe { UnixListener::from_raw_fd(fd) };
                return Ok((listener, true));
            }
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let _ = fs::remove_file(path);
        let listener = UnixListener::bind(path)?;
        Ok((listener, false))
    }

    pub fn read_json_line(stream: &UnixStream) -> io::Result<Option<Json>> {
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        let mut total = 0usize;
        loop {
            let chunk = reader.fill_buf()?;
            if chunk.is_empty() {
                break;
            }
            if let Some(nl) = chunk.iter().position(|&b| b == b'\n') {
                let take = nl + 1;
                if total + take > MAX_LINE_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "IPC request exceeds limit",
                    ));
                }
                let s = std::str::from_utf8(&chunk[..nl])
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid UTF-8"))?;
                line.push_str(s);
                reader.consume(take);
                break;
            }
            let len = chunk.len();
            if total + len > MAX_LINE_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "IPC request exceeds limit",
                ));
            }
            let s = std::str::from_utf8(chunk)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid UTF-8"))?;
            line.push_str(s);
            total += len;
            reader.consume(len);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        JsonParser::parse(trimmed)
            .map(Some)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid JSON payload"))
    }

    pub fn write_json_line(stream: &mut UnixStream, value: &Json) -> io::Result<()> {
        let mut encoded = value.to_json_string();
        encoded.push('\n');
        stream.write_all(encoded.as_bytes())?;
        stream.flush()
    }

    pub fn call_daemon(request: &Json, timeout: Duration) -> Result<Json, String> {
        let sock_path =
            env::var("CORNICE_CONTROL_SOCK").unwrap_or_else(|_| CONTROL_SOCK_PATH.to_string());
        let mut stream = UnixStream::connect(&sock_path)
            .map_err(|e| format!("System helper unavailable: {e}"))?;
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        write_json_line(&mut stream, request).map_err(|e| format!("IPC write error: {e}"))?;
        let resp = read_json_line(&stream)
            .map_err(|e| format!("IPC read error: {e}"))?
            .ok_or_else(|| "System helper closed connection without reply".to_string())?;
        Ok(resp)
    }

    pub fn daemon_socket_exists() -> bool {
        let sock_path =
            env::var("CORNICE_CONTROL_SOCK").unwrap_or_else(|_| CONTROL_SOCK_PATH.to_string());
        Path::new(&sock_path).exists()
    }
}

#[cfg(unix)]
pub use unix_impl::{
    bind_or_inherit_listener, call_daemon, daemon_socket_exists, peer_uid, read_json_line,
    write_json_line,
};

#[cfg(not(unix))]
pub fn call_daemon(_request: &Json, _timeout: Duration) -> Result<Json, String> {
    Err("System helper is only supported on Linux.".into())
}

#[cfg(not(unix))]
pub fn daemon_socket_exists() -> bool {
    false
}
