//! The interface for people. The server shows it as a web page, and the app
//! shows the same files in its window.

use std::borrow::Cow;

/// Only files from this program, and nothing that a note could sneak in.
/// `github.com` is asked for new versions.
pub const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; \
    connect-src 'self' https://api.github.com; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

macro_rules! files {
    ($($name:literal),* $(,)?) => {
        const FILES: &[(&str, &[u8])] = &[$(($name, include_bytes!(concat!("../web/", $name)))),*];
    };
}

files![
    "index.html",
    "style.css",
    "icon.svg",
    "js/main.js",
    "js/api.js",
    "js/core.js",
    "js/enter.js",
    "js/frame.js",
    "js/store.js",
    "js/parts.js",
    "js/home.js",
    "js/project.js",
    "js/chat.js",
    "js/notes.js",
    "js/map.js",
    "js/tasks.js",
    "js/proposals.js",
    "js/people.js",
    "js/palette.js",
    "js/settings.js",
    "fonts/figtree.woff2",
    "fonts/figtree-ext.woff2",
    "fonts/geist-mono.woff2",
];

/// Content type and content of a file, by its path in the address.
pub fn file(path: &str) -> Option<(&'static str, Cow<'static, [u8]>)> {
    let path = match path.trim_start_matches('/') {
        "" => "index.html",
        path => path,
    };
    let (name, body) = FILES.iter().find(|(name, _)| *name == path)?;
    let kind = match name.rsplit('.').next()? {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "svg" => "image/svg+xml",
        _ => "font/woff2",
    };
    // While developing, a reload of the page is enough to see a change.
    #[cfg(debug_assertions)]
    if let Ok(body) = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web").join(name)) {
        return Some((kind, Cow::Owned(body)));
    }
    Some((kind, Cow::Borrowed(body)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_is_listed() {
        fn walk(dir: &std::path::Path, prefix: &str, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
                if entry.path().is_dir() {
                    walk(&entry.path(), &format!("{name}/"), out);
                } else {
                    out.push(name);
                }
            }
        }
        let mut found = Vec::new();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web"), "", &mut found);
        found.sort();
        let mut listed: Vec<_> = FILES.iter().map(|(name, _)| name.to_string()).collect();
        listed.sort();
        assert_eq!(found, listed);
        assert!(file("/").unwrap().1.starts_with(b"<!doctype html>"));
        assert!(file("/../Cargo.toml").is_none() && file("/js/").is_none());
    }
}
