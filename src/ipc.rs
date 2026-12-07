//! swaync IPC client — the real swaync control channel.
//!
//! swaync exposes a Unix socket per instance:
//! `$XDG_RUNTIME_DIR/swaync-<hash>/swaync-control.sock`. Commands are
//! newline-delimited JSON objects `{"id": N, "event": "...", "data": {...}}`;
//! replies arrive as JSON lines on the same connection.
//!
//! Discovery: `SWAYNC_SOCKET` env/`--socket` override, else the sole
//! `swaync-*/swaync-control.sock` under `$XDG_RUNTIME_DIR`.

use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Errors for IPC operations.
#[derive(Debug)]
pub enum IpcError {
    NoSocket(String),
    Io(std::io::Error),
    BadReply(String),
}

impl fmt::Display for IpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSocket(m) => write!(f, "no swaync socket: {m}"),
            Self::Io(e) => write!(f, "ipc i/o error: {e}"),
            Self::BadReply(m) => write!(f, "bad reply: {m}"),
        }
    }
}

impl std::error::Error for IpcError {}

impl From<std::io::Error> for IpcError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

const TIMEOUT: Duration = Duration::from_secs(5);

/// Locate the control socket.
pub fn socket_path(override_path: Option<&Path>) -> Result<PathBuf, IpcError> {
    if let Some(p) = override_path {
        if p.exists() {
            return Ok(p.to_path_buf());
        }
        return Err(IpcError::NoSocket(format!(
            "{} does not exist",
            p.display()
        )));
    }
    if let Ok(p) = std::env::var("SWAYNC_SOCKET") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Ok(p);
        }
    }
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    let base = Path::new(&runtime);
    let mut found = Vec::new();
    if let Ok(rd) = std::fs::read_dir(base) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("swaync-") {
                let p = e.path().join("swaync-control.sock");
                if p.exists() {
                    found.push(p);
                }
            }
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(IpcError::NoSocket(format!(
            "no swaync-*/swaync-control.sock under {} (is swaync running?)",
            base.display()
        ))),
        _ => Err(IpcError::NoSocket(format!(
            "multiple swaync instances under {}",
            base.display()
        ))),
    }
}

/// JSON-escape a string for embedding in a command object.
pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Build the wire command for `event` with optional raw `data` JSON.
pub fn build_command(id: u64, event: &str, data: Option<&str>) -> String {
    match data {
        Some(d) if !d.trim().is_empty() => {
            format!(
                "{{\"id\":{id},\"event\":\"{}\",\"data\":{d}}}",
                json_escape(event)
            )
        }
        _ => format!("{{\"id\":{id},\"event\":\"{}\"}}", json_escape(event)),
    }
}

/// Send `command` (already JSON) and return the reply line.
pub fn send_at(sock: &Path, command: &str) -> Result<String, IpcError> {
    let stream = UnixStream::connect(sock)
        .map_err(|e| IpcError::NoSocket(format!("connect {}: {e}", sock.display())))?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;

    let mut writer = stream.try_clone()?;
    writer.write_all(command.as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let reply = line.trim().to_string();
    if reply.is_empty() {
        return Err(IpcError::BadReply("empty reply".into()));
    }
    Ok(reply)
}

/// Resolve socket and send `command`.
pub fn send(command: &str) -> Result<String, IpcError> {
    send_with_socket(None, command)
}

pub fn send_with_socket(sock: Option<&Path>, command: &str) -> Result<String, IpcError> {
    let path = socket_path(sock)?;
    send_at(&path, command)
}

/// Convenience: send an event, return raw reply JSON.
pub fn event(event_name: &str, data: Option<&str>) -> Result<String, IpcError> {
    event_with_socket(None, event_name, data)
}

pub fn event_with_socket(
    sock: Option<&Path>,
    event_name: &str,
    data: Option<&str>,
) -> Result<String, IpcError> {
    let cmd = build_command(1, event_name, data);
    send_with_socket(sock, &cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;

    #[test]
    fn test_build_command() {
        // Arrange + Act + Assert
        let c = build_command(7, "get_config", None);
        assert_eq!(c, "{\"id\":7,\"event\":\"get_config\"}");
        let c2 = build_command(1, "close", Some("{\"id\":3}"));
        assert!(c2.contains("\"data\":{\"id\":3}"));
    }

    #[test]
    fn test_json_escape() {
        // Arrange + Act + Assert
        assert_eq!(json_escape("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
    }

    #[test]
    fn test_send_roundtrip() {
        // Arrange: fake swaync socket replying with a JSON line
        let dir = std::env::temp_dir().join(format!("swaync-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock_path = dir.join("swaync-control.sock");
        let listener = std::os::unix::net::UnixListener::bind(&sock_path).unwrap();
        std::thread::spawn(move || {
            if let Ok((s, _)) = listener.accept() {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                assert!(line.contains("get_config"));
                let mut w = s;
                w.write_all(b"{\"id\":1,\"ok\":true}\n").unwrap();
            }
        });

        // Act
        let reply = send_at(&sock_path, &build_command(1, "get_config", None)).unwrap();

        // Assert
        assert!(reply.contains("\"ok\":true"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
