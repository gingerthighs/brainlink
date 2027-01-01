//! Turns text into a vector, so that notes are found by what they mean, across
//! languages and without a language model at run time: every word part has a
//! fixed vector, and a text is the sum of its words.
//!
//! The table is part of the program file. The system loads only the pages that
//! are really used, and may drop them again when memory gets short.

static TABLE: &[u8] = include_bytes!("../model/words.bin");
pub const DIMS: usize = 192;
/// No word part in the table is longer, apart from a few oddities.
const MAX_PART: usize = 24;
/// Longer "words" are keys, hashes or encoded data.
const MAX_WORD: usize = 48;

struct Table {
    count: usize,
    offsets: &'static [u8],
    costs: &'static [u8],
    scales: &'static [u8],
    rows: &'static [u8],
    text: &'static [u8],
}

impl Table {
    /// The layout is described in `packaging/model.mjs`.
    fn get() -> Table {
        let (head, rest) = TABLE.split_at(12);
        let number = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap()) as usize;
        assert!(&head[..4] == b"BLV1" && number(8) == DIMS, "unknown model file");
        let count = number(4);
        let (offsets, rest) = rest.split_at(4 * (count + 1));
        let (costs, rest) = rest.split_at(2 * count);
        let (scales, rest) = rest.split_at(4 * count);
        let (rows, text) = rest.split_at(count * DIMS / 2);
        Table { count, offsets, costs, scales, rows, text }
    }

    fn word(&self, i: usize) -> &'static [u8] {
        let at = |i: usize| u32::from_le_bytes(self.offsets[4 * i..4 * i + 4].try_into().unwrap()) as usize;
        &self.text[at(i)..at(i + 1)]
    }

    fn cost(&self, i: usize) -> f32 {
        u16::from_le_bytes([self.costs[2 * i], self.costs[2 * i + 1]]) as f32 / 2048.0
    }

    fn add(&self, i: usize, weight: f32, sum: &mut [f32; DIMS]) {
        let scale = f32::from_le_bytes(self.scales[4 * i..4 * i + 4].try_into().unwrap()) * weight;
        let row = &self.rows[i * DIMS / 2..(i + 1) * DIMS / 2];
        for (pair, &byte) in sum.as_chunks_mut::<2>().0.iter_mut().zip(row) {
            pair[0] += ((byte & 15) as f32 - 8.0) * scale;
            pair[1] += ((byte >> 4) as f32 - 8.0) * scale;
        }
    }

    /// The first entry in `range` for which `before` is false.
    fn first(&self, mut range: std::ops::Range<usize>, before: impl Fn(&[u8]) -> bool) -> usize {
        while range.start < range.end {
            let mid = range.start + (range.end - range.start) / 2;
            if before(self.word(mid)) { range.start = mid + 1 } else { range.end = mid }
        }
        range.start
    }

    /// Splits a word into the most likely parts (Viterbi) and adds them up.
    fn add_word(&self, word: &str, weight: f32, sum: &mut [f32; DIMS]) {
        const UNKNOWN: f32 = 30.0;
        let text = format!("▁{word}");
        let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
        let n = ends.len() - 1;
        // Lowest cost to get to each position, where from, and with which part.
        let mut best = vec![(f32::INFINITY, 0, None); n + 1];
        best[0].0 = 0.0;
        for from in 0..n {
            let base = best[from].0;
            if best[from + 1].0 > base + UNKNOWN {
                best[from + 1] = (base + UNKNOWN, from, None);
            }
            // All entries that start with what has been read so far.
            let mut range = 0..self.count;
            for to in from + 1..=n.min(from + MAX_PART) {
                let part = &text.as_bytes()[ends[from]..ends[to]];
                range.start = self.first(range.clone(), |w| w < part);
                range.end = self.first(range.clone(), |w| w.starts_with(part));
                if range.is_empty() {
                    break;
                }
                // The shortest comes first, so an exact match is at the start.
                if self.word(range.start) == part {
                    let cost = base + self.cost(range.start);
                    if cost < best[to].0 {
                        best[to] = (cost, from, Some(range.start));
                    }
                }
            }
        }
        let mut at = n;
        while at > 0 {
            let (_, from, part) = best[at];
            if let Some(i) = part {
                self.add(i, weight, sum);
            }
            at = from;
        }
    }
}

pub fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

/// The meaning of a text, or `None` if it has no known word.
pub fn vector<'a>(texts: impl IntoIterator<Item = &'a str>) -> Option<[i8; DIMS]> {
    let table = Table::get();
    let mut sum = [0.0; DIMS];
    for word in texts.into_iter().flat_map(words).filter(|w| w.len() <= MAX_WORD) {
        // Half of the table is lower case only, and people write as they like.
        let lower = word.to_lowercase();
        if lower == word {
            table.add_word(word, 1.0, &mut sum);
        } else {
            table.add_word(word, 0.5, &mut sum);
            table.add_word(&lower, 0.5, &mut sum);
        }
    }
    let max = sum.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    (max > 0.0).then(|| sum.map(|v| (v / max * 127.0).round() as i8))
}

/// From -1 (opposite) to 1 (same).
pub fn similarity(a: &[i8; DIMS], b: &[u8]) -> f32 {
    if b.len() != DIMS {
        return 0.0;
    }
    let (mut ab, mut aa, mut bb) = (0i32, 0i32, 0i32);
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (x as i32, y as i8 as i32);
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    ab as f32 / ((aa as f32).sqrt() * (bb as f32).sqrt()).max(1.0)
}

pub fn bytes(vector: &[i8; DIMS]) -> [u8; DIMS] {
    vector.map(|v| v as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alike(a: &str, b: &str) -> f32 {
        similarity(&vector([a]).unwrap(), &bytes(&vector([b]).unwrap()))
    }

    #[test]
    fn same_meaning_is_closer_than_same_language() {
        assert!(
            alike("database backup", "Sicherung der Datenbank") > alike("database backup", "blue sky in summer") + 0.3
        );
        assert!(alike("Passwort vergessen", "forgotten password") > 0.5);
        assert!(alike("abc", "abc") > 0.999);
    }

    #[test]
    fn odd_input_is_fine() {
        for text in ["", " \n", "!?#", "漢字", &"x".repeat(5000)] {
            assert!(vector([text]).is_none(), "{text}");
        }
        for text in ["ß", "a", "İstanbul", "e\u{301}", "0f766e", "漢字 a 🎉"] {
            assert!(vector([text]).is_some(), "{text}");
        }
    }

    #[test]
    fn the_table_is_sorted() {
        let table = Table::get();
        assert!((1..table.count).all(|i| table.word(i - 1) < table.word(i)));
        assert_eq!(table.word(table.count - 1).as_ptr_range().end, TABLE.as_ptr_range().end);
    }
}
