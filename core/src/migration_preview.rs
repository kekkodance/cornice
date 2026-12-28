use crate::json::{jstr, obj, Json};
use crate::state::create_secure_temp_dir;
use std::path::PathBuf;
use std::process::{Child, Command};

#[derive(Default)]
pub struct MigrationPreview {
    child: Option<Child>,
    directory: Option<PathBuf>,
    status: &'static str,
    serial: u32,
}

impl MigrationPreview {
    pub fn launch(&mut self, scenario: &str) {
        if self.child.is_some() {
            return;
        }
        self.serial = self.serial.wrapping_add(1);
        self.status = "error";
        if !matches!(
            scenario,
            "normal" | "first" | "cached" | "download" | "auth" | "release"
        ) {
            return;
        }
        let Ok(dir) = create_secure_temp_dir(&std::env::temp_dir(), "cornice-preview") else {
            return;
        };
        // Same user session as the standalone launcher's Konsole fallback.
        // Never run the installed migration shortcut or accept command text.
        let child = Command::new("/usr/bin/konsole")
            .env(
                "DISPLAY",
                std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into()),
            )
            .args([
                "--separate",
                "-e",
                "/bin/sh",
                "-c",
                include_str!("../ui/migration-preview.sh"),
                "cornice-preview",
                scenario,
            ])
            .arg(dir.join("complete"))
            .spawn();
        self.directory = Some(dir);
        match child {
            Ok(child) => {
                self.child = Some(child);
                self.status = "running";
            }
            Err(_) => self.cleanup(),
        }
    }

    fn cleanup(&mut self) {
        if let Some(dir) = self.directory.take() {
            let _ = std::fs::remove_file(dir.join("complete"));
            let _ = std::fs::remove_dir(dir);
        }
    }

    pub fn snapshot(&mut self) -> Json {
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(None) => {}
                result => {
                    self.status = if self
                        .directory
                        .as_ref()
                        .is_some_and(|d| d.join("complete").is_file())
                    {
                        "complete"
                    } else if result.is_err() {
                        "error"
                    } else {
                        "closed"
                    };
                    self.child = None;
                    self.cleanup();
                }
            }
        }
        obj(vec![
            ("status", jstr(self.status)),
            ("serial", jstr(self.serial.to_string())),
        ])
    }
}

impl Drop for MigrationPreview {
    fn drop(&mut self) {
        self.cleanup();
        if let Some(mut child) = self.child.take() {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}
