//! Keeps credentials out of the shared vault and chat.
//!
//! This is a safety net for accidents, not a guarantee: it knows common token
//! formats and obvious `password = ...` lines.

use regex_lite::Regex;
use std::sync::OnceLock;

const PATTERNS: &[(&str, &str)] = &[
    ("private key", r"-----BEGIN [A-Z ]*PRIVATE KEY"),
    ("GitHub token", r"\b(gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{40,})"),
    ("GitLab token", r"\bglpat-[A-Za-z0-9_-]{20,}"),
    ("API key", r"\bsk-[A-Za-z0-9_-]{24,}"),
    ("AWS key", r"\b(AKIA|ASIA)[A-Z0-9]{16}\b"),
    ("Google API key", r"\bAIza[A-Za-z0-9_-]{35}"),
    ("Slack token", r"\bxox[abeoprs]-[A-Za-z0-9-]{12,}"),
    ("npm token", r"\bnpm_[A-Za-z0-9]{36}"),
    ("JWT", r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}"),
    ("password in a URL", r"\b[a-z][a-z0-9+.-]*://[^/\s:@]+:[^/\s:@]{4,}@"),
];

const ASSIGNMENT: &str = r#"(?i)\b(?:password|passwd|passwort|secret|api[_-]?key|access[_-]?token|auth[_-]?token)["'`]?\s*[:=]\s*["'`]?([^\s"'`]{8,})"#;

/// Names the first credential found, with its line number.
pub fn find(text: &str) -> Option<String> {
    static COMPILED: OnceLock<(Vec<(&str, Regex)>, Regex)> = OnceLock::new();
    let (patterns, assignment) = COMPILED.get_or_init(|| {
        let list = PATTERNS.iter().map(|(name, p)| (*name, Regex::new(p).expect("valid pattern"))).collect();
        (list, Regex::new(ASSIGNMENT).expect("valid pattern"))
    });
    for (i, line) in text.lines().enumerate() {
        let named = patterns.iter().find(|(_, re)| re.is_match(line)).map(|(name, _)| *name);
        let found = named.or_else(|| {
            let value = assignment.captures(line)?.get(1)?.as_str();
            looks_random(value).then_some("password or token")
        });
        if let Some(name) = found {
            return Some(format!("{name} in line {}", i + 1));
        }
    }
    None
}

/// `password: process.env.DB_PASSWORD` and `password: <your password>` are
/// fine to share. Real values mix letters and digits.
fn looks_random(value: &str) -> bool {
    let placeholder =
        value.starts_with(['<', '$', '{', '%', '*']) || ["...", "(", "env."].iter().any(|p| value.contains(p));
    !placeholder && value.chars().any(|c| c.is_ascii_digit()) && value.chars().any(|c| c.is_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::find;

    #[test]
    fn finds_credentials() {
        let fake = "a1B2".repeat(10);
        for text in [
            format!("token: ghp_{fake}"),
            format!("ok\nkey sk-ant-{fake}"),
            "-----BEGIN OPENSSH PRIVATE KEY-----".into(),
            "Passwort: hunter2hunter2".into(),
            "API_KEY=\"abcd1234efgh\"".into(),
            "postgres://app:geheim99@db/x".into(),
        ] {
            assert!(find(&text).is_some(), "{text}");
        }
    }

    #[test]
    fn leaves_normal_notes_alone() {
        for text in [
            "Das Passwort: steht im Passwortmanager",
            "password = process.env.DB_PASSWORD2",
            "password: <your-password-1>",
            "api_key: ${API_KEY_2}",
            "Use task-runner and ask-question-before-you-start-working-2027",
            "https://example.com:8080/path",
            "secret: getSecret(1)",
        ] {
            assert_eq!(find(text), None, "{text}");
        }
    }
}
