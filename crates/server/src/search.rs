//! Splits notes into sections and finds them again, by meaning and by words.

use crate::meaning;
use brainlink_proto::{Hit, WEAK_SCORE};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, params};
use std::collections::HashMap;

const CHUNK_BYTES: usize = 1200;

pub struct Chunk {
    pub heading: String,
    pub body: String,
}

/// One chunk per heading, long sections split at paragraphs.
pub fn chunks(path: &str, content: &str) -> Vec<Chunk> {
    let title = path.rsplit('/').next().unwrap_or(path);
    let title = title.get(..title.len().saturating_sub(3)).unwrap_or(title);
    let mut out: Vec<Chunk> = Vec::new();
    let mut heading = title.to_string();
    let mut body = String::new();
    let mut fence = false;
    let mut flush = |heading: &str, body: &mut String| {
        if !body.trim().is_empty() {
            out.push(Chunk { heading: heading.to_string(), body: body.trim().to_string() });
        }
        body.clear();
    };
    for line in content.lines() {
        if line.trim_start().starts_with("```") {
            fence = !fence;
        }
        let text = line.trim_start_matches('#');
        let level = line.len() - text.len();
        if !fence && (1..=6).contains(&level) && text.starts_with(' ') {
            flush(&heading, &mut body);
            heading = text.trim().to_string();
            continue;
        }
        if line.trim().is_empty() && body.len() > CHUNK_BYTES {
            flush(&heading, &mut body);
        }
        body.push_str(line);
        body.push('\n');
        // A wall of text without blank lines still has to end somewhere.
        if body.len() > 3 * CHUNK_BYTES {
            flush(&heading, &mut body);
        }
    }
    flush(&heading, &mut body);
    if out.is_empty() {
        out.push(Chunk { heading, body: String::new() });
    }
    out
}

/// Exact words count on top of the meaning. Found by trying it out with the
/// questions in `search_cases.txt`.
const WORD_WEIGHT: f32 = 0.3;
/// If nothing is better, this many weak hits are shown, down to this similarity.
const WEAK_HITS: usize = 3;
const MIN_SIMILARITY: f32 = 0.12;
/// The same for the matched share of the words, where rare words weigh more.
const MIN_WORDS: f32 = 0.4;
const SNIPPET_BYTES: usize = 400;

pub fn vector(key: &str, chunk: &Chunk) -> Option<[u8; meaning::DIMS]> {
    // The heading says most about a section, so it counts twice.
    let path = key.strip_suffix(".md").unwrap_or(key);
    meaning::vector([path, &chunk.heading, &chunk.heading, &chunk.body]).map(|v| meaning::bytes(&v))
}

/// Notes from before the search by meaning, or from another model.
pub fn fill_vectors(conn: &Connection) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare("SELECT id, key, heading, body FROM chunks WHERE length(vector) NOT IN (0, ?1)")?;
    let rows = stmt.query_map([meaning::DIMS as i64], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, Chunk { heading: r.get(2)?, body: r.get(3)? }))
    })?;
    for row in rows.collect::<rusqlite::Result<Vec<_>>>()? {
        let new = vector(&row.1, &row.2);
        conn.execute(
            "UPDATE chunks SET vector = ?1 WHERE id = ?2",
            params![new.as_ref().map_or(&[][..], |v| v), row.0],
        )?;
    }
    Ok(())
}

/// For each chunk the share of the words it contains. Rare words weigh more.
fn by_words(conn: &Connection, project: &str, words: &[String], total: usize) -> rusqlite::Result<HashMap<i64, f32>> {
    let mut stmt = conn.prepare_cached(
        "SELECT c.id FROM chunks_fts JOIN chunks c ON c.id = chunks_fts.rowid
         WHERE chunks_fts MATCH ?1 AND c.project = ?2",
    )?;
    let (mut found, mut sum) = (HashMap::<i64, f32>::new(), 0.0);
    for word in words {
        // In quotes, nothing is read as search syntax.
        let ids: Vec<i64> =
            stmt.query_map(params![format!("\"{word}\"*"), project], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        let weight = (1.0 + (total as f32 - ids.len() as f32 + 0.5) / (ids.len() as f32 + 0.5)).ln();
        sum += weight;
        for id in ids {
            *found.entry(id).or_default() += weight;
        }
    }
    found.values_mut().for_each(|v| *v /= sum);
    Ok(found)
}

pub fn run(conn: &Connection, project: &str, query: &str, limit: usize) -> rusqlite::Result<Vec<Hit>> {
    let mut words: Vec<String> = meaning::words(query).take(24).map(str::to_lowercase).collect();
    words.sort();
    words.dedup();
    let wanted = meaning::vector([query]);
    let mut scores: Vec<(i64, f32)> = conn
        .prepare_cached("SELECT id, vector FROM chunks WHERE project = ?1")?
        .query_map([project], |r| {
            let near = match (&wanted, r.get_ref(1)?) {
                (Some(wanted), ValueRef::Blob(vector)) => meaning::similarity(wanted, vector),
                _ => 0.0,
            };
            Ok((r.get(0)?, near))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let found = by_words(conn, project, &words, scores.len())?;
    let mut good = 0;
    scores.retain_mut(|(id, score)| {
        let share = found.get(id).copied().unwrap_or(0.0);
        let fits = *score >= WEAK_SCORE || share >= MIN_WORDS;
        let keep = fits || *score >= MIN_SIMILARITY;
        good += fits as usize;
        *score += WORD_WEIGHT * share;
        // The score alone has to tell the reader which kind of hit this is.
        *score = if fits { score.max(WEAK_SCORE) } else { score.min(WEAK_SCORE - 0.001) };
        keep
    });
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    scores.truncate(if good > 0 { good } else { WEAK_HITS });
    scores.truncate(limit);
    let mut stmt = conn.prepare_cached(
        "SELECT n.path, c.heading, c.body, n.by, n.updated FROM chunks c
         JOIN notes n ON n.project = c.project AND n.key = c.key WHERE c.id = ?1",
    )?;
    let hit = |(id, score)| {
        stmt.query_row([id], |r| {
            Ok(Hit {
                path: r.get(0)?,
                heading: r.get(1)?,
                snippet: snippet(r.get_ref(2)?.as_str()?, &words),
                score,
                by: r.get(3)?,
                updated: r.get(4)?,
            })
        })
    };
    scores.into_iter().map(hit).collect()
}

/// The part of the section that starts with the best matching line.
fn snippet(body: &str, words: &[String]) -> String {
    if body.len() <= SNIPPET_BYTES {
        return body.to_string();
    }
    let (mut start, mut most, mut at) = (0, 0, 0);
    for line in body.split_inclusive('\n') {
        let lower = line.to_lowercase();
        let count = words.iter().filter(|w| lower.contains(w.as_str())).count();
        if count > most {
            (start, most) = (at, count);
        }
        at += line.len();
    }
    let end = body.floor_char_boundary(start + SNIPPET_BYTES);
    let (before, after) = (if start > 0 { "… " } else { "" }, if end < body.len() { " …" } else { "" });
    format!("{before}{}{after}", body[start..end].trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_at_headings_but_not_in_code() {
        let c = chunks("x/Notiz.md", "intro\n# A\none\n```sh\n# comment\n```\n## B\ntwo\n");
        let got: Vec<_> = c.iter().map(|c| c.heading.as_str()).collect();
        assert_eq!(got, ["Notiz", "A", "B"]);
        assert!(c[1].body.contains("# comment"));
        assert_eq!(chunks("leer.md", "").len(), 1);
    }
}
