//! The bundled helper listens on a random loopback port with a random URL
//! capability. Neither the URL nor authentication material is logged.
use anyhow::{Context, Result, ensure};
use std::{
    io::{BufRead, BufReader, Read},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

pub(crate) struct LocalAnisette {
    child: Child,
    pub(crate) url: String,
}

fn valid_url(url: &str) -> bool {
    url.strip_prefix("http://127.0.0.1:")
        .and_then(|tail| tail.split_once('/'))
        .is_some_and(|(port, capability)| {
            port.parse::<u16>().is_ok_and(|n| n != 0)
                && capability.len() == 64
                && capability.bytes().all(|b| b.is_ascii_hexdigit())
        })
}

impl LocalAnisette {
    pub(crate) fn start() -> Result<Self> {
        let executable = std::env::current_exe()?
            .parent()
            .context("Missing helper directory")?
            .join("anisette-local");
        let mut child = Command::new(executable)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context(
                "The bundled local authentication helper is missing. Rebuild or reinstall IPAly.",
            )?;
        let output = child.stdout.take().context("Missing helper connection")?;
        let mut backend = Self {
            child,
            url: String::new(),
        };
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut line = String::new();
            let result = BufReader::new(output)
                .take(512)
                .read_line(&mut line)
                .map(|_| line);
            let _ = sender.send(result);
        });
        let line = receiver
            .recv_timeout(Duration::from_secs(30))
            .context("Local authentication helper did not start")??;
        ensure!(
            valid_url(line.trim()),
            "Local authentication helper failed to initialize"
        );
        backend.url = line.trim().to_owned();
        Ok(backend)
    }
}

impl Drop for LocalAnisette {
    fn drop(&mut self) {
        // Closing the private pipe tells the bundled helper to stop, including
        // when the parent itself is terminated during a sign-in attempt.
        drop(self.child.stdin.take());
        for _ in 0..50 {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_helper_capability_cannot_point_to_external_host() {
        let token = "a".repeat(64);
        assert!(valid_url(&format!("http://127.0.0.1:12345/{token}")));
        for url in [
            format!("https://example.invalid:12345/{token}"),
            format!("http://127.0.0.1:0/{token}"),
            format!("http://127.0.0.1:12345/{token}?query"),
            "http://127.0.0.1:123/short".into(),
        ] {
            assert!(!valid_url(&url));
        }
    }
}
