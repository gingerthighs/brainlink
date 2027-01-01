//! Validation that both sides apply. Paths and names arrive from other
//! people's machines, so nothing here may be skipped on either side.

/// Checks a note path. It must be safe to join to the vault folder on every
/// supported system, including Windows with its reserved names.
pub fn check_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty() || path.len() > 240 {
        return Err("path is empty or too long");
    }
    if !path.to_ascii_lowercase().ends_with(".md") {
        return Err("only .md files are synced");
    }
    for seg in path.split('/') {
        check_segment(seg)?;
    }
    Ok(())
}

fn check_segment(seg: &str) -> Result<(), &'static str> {
    if seg.is_empty() || seg.len() > 120 {
        return Err("path has an empty or too long part");
    }
    if seg.starts_with('.') {
        return Err("hidden files and '..' are not synced");
    }
    if seg.ends_with('.') || seg.ends_with(' ') || seg.starts_with(' ') {
        return Err("path part ends with a dot or has outer spaces");
    }
    if seg.chars().any(|c| c.is_control() || "<>:\"\\|?*".contains(c)) {
        return Err("path has a character that Windows does not allow");
    }
    let stem = seg.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p)
            .is_some_and(|r| matches!(r, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
    };
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$")
        || numbered("COM")
        || numbered("LPT")
    {
        return Err("path uses a name that Windows reserves");
    }
    Ok(())
}

/// Project ids, user names and agent kinds: `a-z`, `0-9` and `-`.
pub fn check_id(id: &str) -> Result<(), &'static str> {
    let ok = !id.is_empty()
        && id.len() <= 40
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !id.starts_with('-')
        && !id.ends_with('-');
    if !ok {
        return Err("use 1-40 characters: a-z, 0-9 and '-'");
    }
    // A project id is also a folder name.
    check_segment(id)
}

/// Turns free text into a valid id, or `None` if nothing usable is left.
pub fn slug(text: &str) -> Option<String> {
    let mut out = String::new();
    for c in text.chars() {
        let mapped = match c {
            'ä' | 'Ä' => "ae",
            'ö' | 'Ö' => "oe",
            'ü' | 'Ü' => "ue",
            'ß' => "ss",
            c if c.is_ascii_alphanumeric() => {
                out.push(c.to_ascii_lowercase());
                continue;
            }
            _ => "-",
        };
        if mapped != "-" || (!out.ends_with('-') && !out.is_empty()) {
            out.push_str(mapped);
        }
    }
    out.truncate(40);
    let out = out.trim_matches('-').to_string();
    check_id(&out).is_ok().then_some(out)
}

/// One short line for the name of a session, whatever its program sent.
pub fn title(text: &str) -> String {
    let clean: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let words: Vec<&str> = clean.split_whitespace().collect();
    words.join(" ").chars().take(80).collect::<String>().trim_end().into()
}

/// Who news of the server itself come from. No user may have this name.
pub const SERVER: &str = "brainlink";

/// The user part of a handle: `anna/claude-1` and `anna` both belong to `anna`.
pub fn user_of(party: &str) -> &str {
    party.split('/').next().unwrap_or(party)
}

/// A party is a user or one of a user's agents.
pub fn check_party(party: &str) -> Result<(), &'static str> {
    let mut parts = party.split('/');
    check_id(parts.next().unwrap_or(""))?;
    if let Some(agent) = parts.next() {
        check_id(agent)?;
    }
    if parts.next().is_some() {
        return Err("expected 'user' or 'user/agent'");
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum Conv<'a> {
    /// Group chat of a project, with an optional topic.
    Group {
        project: &'a str,
    },
    Private(&'a str, &'a str),
}

/// Parses a conversation id as stored in `Message::conv`.
pub fn parse_conv(conv: &str) -> Result<Conv<'_>, &'static str> {
    if let Some(rest) = conv.strip_prefix('#') {
        let mut parts = rest.splitn(2, '/');
        let project = parts.next().unwrap_or("");
        check_id(project)?;
        if let Some(topic) = parts.next() {
            check_id(topic)?;
        }
        return Ok(Conv::Group { project });
    }
    let (a, b) = conv.split_once('|').ok_or("expected '#project' or 'a|b'")?;
    check_party(a)?;
    check_party(b)?;
    if a >= b {
        return Err("private chat parties must be sorted and different");
    }
    Ok(Conv::Private(a, b))
}

/// Builds the conversation id for a message from `from` to `to`.
pub fn conv_for(from: &str, to: &str) -> Result<String, &'static str> {
    if to.starts_with('#') {
        parse_conv(to)?;
        return Ok(to.to_string());
    }
    let to = to.strip_prefix('@').unwrap_or(to);
    check_party(to)?;
    match from.cmp(to) {
        std::cmp::Ordering::Less => Ok(format!("{from}|{to}")),
        std::cmp::Ordering::Greater => Ok(format!("{to}|{from}")),
        std::cmp::Ordering::Equal => Err("that is you"),
    }
}

/// Finds `@anna`, `@anna/claude-1` and `@all` in a message.
pub fn mentions(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut prev = ' ';
    for (i, c) in body.char_indices() {
        if c == '@' && !prev.is_alphanumeric() {
            let rest = &body[i + 1..];
            let end = rest
                .find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '/'))
                .unwrap_or(rest.len());
            let name = rest[..end].trim_end_matches(['-', '/']);
            if check_party(name).is_ok() && !out.iter().any(|m| m == name) {
                out.push(name.to_string());
            }
        }
        prev = c;
    }
    out
}

/// Whether `message` is aimed at `me` strongly enough to wake an idle agent:
/// a private chat with it, or a mention of it, its user or everybody.
pub fn wakes(conv: &str, from: &str, mentions: &[String], me: &str) -> bool {
    if from == me {
        return false;
    }
    match parse_conv(conv) {
        Ok(Conv::Private(a, b)) => a == me || b == me,
        Ok(Conv::Group { .. }) => mentions.iter().any(|m| m == me || m == "all" || m == user_of(me)),
        Err(_) => false,
    }
}

/// Repo-relative claim path: forward slashes, no `./`, no `..`.
pub fn clean_claim(path: &str) -> Result<String, &'static str> {
    let path = path.trim().replace('\\', "/");
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => return Err("claims must stay inside the repository"),
            s => out.push(s),
        }
    }
    if out.is_empty() || path.len() > 300 || path.chars().any(char::is_control) {
        return Err("claim path is empty or too long");
    }
    Ok(out.join("/"))
}

/// Conservative overlap test for two claim paths. `*` may stand for anything,
/// and a folder covers everything inside it.
pub fn overlaps(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let fixed = |p: &str| p.find('*').map(|i| p[..i].to_string());
    match (fixed(&a), fixed(&b)) {
        (None, None) => a == b || a.starts_with(&format!("{b}/")) || b.starts_with(&format!("{a}/")),
        (Some(p), None) => glob(&a, &b) || p.starts_with(&format!("{b}/")),
        (None, Some(p)) => glob(&b, &a) || p.starts_with(&format!("{a}/")),
        (Some(p), Some(q)) => p.starts_with(&q) || q.starts_with(&p),
    }
}

fn glob(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !text.starts_with(first) || text.len() < first.len() + last.len() || !text.ends_with(last) {
        return false;
    }
    let mut rest = &text[first.len()..text.len() - last.len()];
    for part in &parts[1..parts.len() - 1] {
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    true
}

/// Reduces the many spellings of a Git remote to `remote:host/path`.
pub fn remote_key(url: &str) -> Option<String> {
    let url = url.trim();
    let (host, path) = if let Some((_, rest)) = url.split_once("://") {
        let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
        rest.split_once('/')?
    } else {
        // scp style: git@host:owner/repo. A Windows path like C:\x is no remote.
        let (host, path) = url.split_once(':')?;
        if host.len() < 2 || host.contains('/') {
            return None;
        }
        (host.rsplit_once('@').map_or(host, |(_, h)| h), path)
    };
    let host = host.split(':').next()?.to_ascii_lowercase();
    let path = path.trim_matches('/').trim_end_matches(".git").to_ascii_lowercase();
    (!host.is_empty() && !path.is_empty()).then(|| format!("remote:{host}/{path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsafe_paths() {
        for bad in [
            "",
            "../x.md",
            "a/../b.md",
            "/etc/x.md",
            "C:/x.md",
            "a\\b.md",
            ".git/x.md",
            "a//b.md",
            "con.md",
            "x/COM1.md",
            "NUL .md",
            "a./b.md",
            "a /b.md",
            "x.txt",
            "x.exe",
            "a\0.md",
            "x.md:evil.md",
            "a/b.md/",
        ] {
            assert!(check_path(bad).is_err(), "{bad:?} must be rejected");
        }
        for good in ["README.md", "decisions/2027-01 Größe.md", "a/b/c.MD", "console.md", "com10.md"] {
            assert!(check_path(good).is_ok(), "{good:?} must be accepted");
        }
    }

    #[test]
    fn ids_and_slugs() {
        for bad in ["con", "..", "a/b", "a\\b", "C:", ""] {
            assert!(check_id(bad).is_err(), "{bad}");
        }
        assert!(check_id("Anna").is_err());
        assert_eq!(slug("Mein Projekt: Größe!").as_deref(), Some("mein-projekt-groesse"));
        assert_eq!(slug("!!!"), None);
    }

    #[test]
    fn conversations() {
        assert_eq!(conv_for("anna/claude-1", "ben/codex-1").unwrap(), "anna/claude-1|ben/codex-1");
        assert_eq!(conv_for("ben/codex-1", "@anna/claude-1").unwrap(), "anna/claude-1|ben/codex-1");
        assert_eq!(conv_for("anna", "#app/ui").unwrap(), "#app/ui");
        assert!(conv_for("anna", "anna").is_err());
        assert!(parse_conv("ben|anna").is_err());
        assert!(parse_conv("#a/b/c").is_err());
    }

    #[test]
    fn mention_and_wake() {
        let m = mentions("hi @anna/claude-1, mail x@ben.de and @all. (@ben)");
        assert_eq!(m, ["anna/claude-1", "all", "ben"]);
        assert!(wakes("#app", "ben", &m, "anna/claude-1"));
        assert!(!wakes("#app", "ben", &["anna/claude-2".into()], "anna/claude-1"));
        assert!(!wakes("#app", "anna/claude-1", &["all".into()], "anna/claude-1"));
        assert!(wakes("anna/claude-1|ben", "ben", &[], "anna/claude-1"));
        assert!(!wakes("anna|ben", "ben", &[], "anna/claude-1"));
    }

    #[test]
    fn claim_overlap() {
        assert!(overlaps("src", "src/main.rs"));
        assert!(!overlaps("src", "src2/main.rs"));
        assert!(overlaps("src/*.rs", "src/main.rs"));
        assert!(!overlaps("src/*.rs", "docs/a.rs"));
        assert!(overlaps("src/*", "src/ui/*"));
        assert!(!overlaps("src/a*", "src/b*"));
        assert!(overlaps("src/ui/*.rs", "src"));
        assert_eq!(clean_claim(".\\src\\main.rs").unwrap(), "src/main.rs");
        assert!(clean_claim("../x").is_err());
    }

    #[test]
    fn git_remotes() {
        for url in [
            "git@github.com:Anna/App.git",
            "https://github.com/anna/app",
            "https://token@github.com/anna/app.git",
            "ssh://git@github.com:22/anna/app.git",
        ] {
            assert_eq!(remote_key(url).as_deref(), Some("remote:github.com/anna/app"), "{url}");
        }
        assert_eq!(remote_key("C:\\repos\\app"), None);
        assert_eq!(remote_key("/srv/git/app"), None);
    }
}
