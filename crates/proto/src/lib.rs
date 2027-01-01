//! Types shared by the server, the background service, the CLI and the app.

pub mod ipc;
pub mod rules;
#[cfg(feature = "ticket")]
pub mod ticket;
pub mod wire;

pub use wire::*;

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Content hash of a note. Notes are always hashed with LF line endings.
pub fn hash(content: &str) -> String {
    blake3::hash(content.as_bytes()).to_hex()[..32].to_string()
}

/// Windows editors may save CRLF. The vault only ever stores LF.
pub fn normalize(content: &str) -> String {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    if content.contains('\r') {
        content.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        content.to_string()
    }
}
