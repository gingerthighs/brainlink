//! Types shared by the server, the background service, the CLI and the app.

pub mod ipc;
pub mod rules;
#[cfg(feature = "ticket")]
pub mod ticket;
pub mod wire;

pub use wire::*;

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// The version of this program. Tests let it pretend to be an older one.
pub fn own_version() -> String {
    let pretended = std::env::var("BRAINLINK_TEST_VERSION").ok().filter(|_| cfg!(debug_assertions));
    pretended.unwrap_or_else(|| env!("CARGO_PKG_VERSION").into())
}

/// A plain version such as 1.2.3. Anything else counts as older than everything.
pub fn version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let found = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(found)
}

#[cfg(test)]
#[test]
fn versions_compare_as_numbers() {
    assert!(version("v0.10.0") > version("0.9.9"));
    assert!(version("1.0.0") > version("0.99.99"));
    for odd in ["", "1.2", "1.2.3.4", "1.2.3-beta", "latest"] {
        assert!(version(odd).is_none() && version(odd) < version("0.0.0"), "{odd}");
    }
    assert!(version(env!("CARGO_PKG_VERSION")).is_some());
}

/// Content hash of a note. Notes are always hashed with LF line endings.
pub fn hash(content: &str) -> String {
    blake3::hash(content.as_bytes()).to_hex()[..32].to_string()
}

/// Windows editors may save CRLF. The vault only ever stores LF.
pub fn normalize(content: &str) -> String {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    if content.contains('\r') { content.replace("\r\n", "\n").replace('\r', "\n") } else { content.to_string() }
}
