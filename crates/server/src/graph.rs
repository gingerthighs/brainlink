//! The web of notes: which note points to which, and which are about the same.

use crate::meaning::DIMS;
use brainlink_proto::{Graph, GraphLink, GraphNode};
use std::collections::{HashMap, HashSet};

/// Comparing all pairs is quick up to here. Larger vaults still show real links.
const MAX_COMPARED: usize = 1500;
/// Similarity after the common ground of all notes has been taken out.
const NEAR: f32 = 0.25;
const NEAR_PER_NOTE: usize = 2;

#[derive(Debug)]
pub struct Source {
    pub node: GraphNode,
    pub content: String,
    pub vector: [f32; DIMS],
}

pub fn build(notes: Vec<Source>) -> Graph {
    let index = Index::new(&notes);
    let mut links = Vec::new();
    let mut seen = HashSet::new();
    for (from, note) in notes.iter().enumerate() {
        for target in targets(&note.content) {
            let Some(to) = index.find(&note.node, &target) else { continue };
            if to != from && seen.insert((from.min(to), from.max(to))) {
                links.push(GraphLink { a: from as u32, b: to as u32, near: None });
            }
        }
    }
    if notes.len() <= MAX_COMPARED {
        let mut pairs = near(&notes);
        pairs.retain(|&(a, b, _)| seen.insert((a, b)));
        links.extend(pairs.into_iter().map(|(a, b, v)| GraphLink { a: a as u32, b: b as u32, near: Some(v) }));
    }
    Graph { nodes: notes.into_iter().map(|n| n.node).collect(), links }
}

/// The first heading, or the name of the file.
pub fn title(path: &str, content: &str) -> String {
    let heading = content.lines().take(40).find_map(|l| l.strip_prefix("# ")).map(str::trim);
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = name.get(..name.len().saturating_sub(3)).unwrap_or(name);
    heading.filter(|h| !h.is_empty()).unwrap_or(name).chars().take(120).collect()
}

/// Everything in a text that may name another note: `[[wiki links]]`,
/// `[links](to/a.md)` and plain paths such as `decisions/auth.md`.
fn targets(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = content;
    while let Some(start) = rest.find("[[") {
        rest = &rest[start + 2..];
        let Some(end) = rest.find("]]") else { break };
        let inner = &rest[..end];
        if !inner.contains('\n') {
            let name = inner.split(['|', '#']).next().unwrap_or_default().trim();
            if !name.is_empty() {
                out.push(name.to_lowercase());
            }
        }
        rest = &rest[end + 2..];
    }
    let ends = |c: char| c.is_whitespace() || "()[]<>{}\"'`´„“”,;:!|*=".contains(c);
    for token in content.split(ends) {
        let name = token.split('#').next().unwrap_or_default().trim_end_matches('.').to_lowercase();
        if name.len() > 3 && name.ends_with(".md") {
            out.push(name.replace("%20", " ").replace('\\', "/"));
        }
    }
    out
}

struct Index {
    paths: HashMap<(String, String), usize>,
    /// By file name alone, as in Obsidian. The shortest path wins.
    names: HashMap<(String, String), usize>,
}

impl Index {
    fn new(notes: &[Source]) -> Self {
        let (mut paths, mut names) = (HashMap::new(), HashMap::new());
        let mut order: Vec<usize> = (0..notes.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(notes[i].node.path.len()));
        for i in order {
            let node = &notes[i].node;
            let path = node.path.to_lowercase();
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            names.insert((node.project.clone(), name), i);
            paths.insert((node.project.clone(), path), i);
        }
        Self { paths, names }
    }

    fn find(&self, from: &GraphNode, target: &str) -> Option<usize> {
        let target = if target.ends_with(".md") { target.to_string() } else { format!("{target}.md") };
        let by_path = |path: String| self.paths.get(&(from.project.clone(), path)).copied();
        let own = from.path.to_lowercase();
        let mut folder: Vec<&str> = own.split('/').collect();
        folder.pop();
        for part in target.split('/') {
            match part {
                "" | "." => {}
                ".." => drop(folder.pop()),
                part => folder.push(part),
            }
        }
        by_path(folder.join("/")).or_else(|| by_path(target.trim_start_matches(['.', '/']).to_string())).or_else(|| {
            (!target.contains('/')).then(|| self.names.get(&(from.project.clone(), target))).flatten().copied()
        })
    }
}

/// For every note the ones that are closest in meaning, within its project.
fn near(notes: &[Source]) -> Vec<(usize, usize, f32)> {
    let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, note) in notes.iter().enumerate() {
        groups.entry(&note.node.project).or_default().push(i);
    }
    let mut out = Vec::new();
    for group in groups.into_values().filter(|g| g.len() > 2) {
        let mut vectors: Vec<[f32; DIMS]> = group.iter().map(|&i| unit(notes[i].vector)).collect();
        // What all notes of a project have in common says nothing about a pair.
        // In a small group, though, it mostly is the pair itself.
        let n = group.len() as f32;
        let share = 0.8 * (1.0 - 4.0 / n).max(0.0) / n;
        let mut common = [0.0; DIMS];
        vectors.iter().for_each(|v| common.iter_mut().zip(v).for_each(|(c, x)| *c += x * share));
        for v in &mut vectors {
            v.iter_mut().zip(&common).for_each(|(x, c)| *x -= c);
            *v = unit(*v);
        }
        let mut pairs = HashMap::new();
        for a in 0..group.len() {
            let mut best: Vec<(f32, usize)> = (0..group.len())
                .filter(|&b| b != a)
                .map(|b| (vectors[a].iter().zip(&vectors[b]).map(|(x, y)| x * y).sum(), b))
                .filter(|&(v, _)| v >= NEAR)
                .collect();
            best.sort_by(|x, y| y.0.total_cmp(&x.0));
            for (value, b) in best.into_iter().take(NEAR_PER_NOTE) {
                pairs.insert((group[a].min(group[b]), group[a].max(group[b])), value);
            }
        }
        out.extend(pairs.into_iter().map(|((a, b), v)| (a, b, v)));
    }
    out.sort_by_key(|&(a, b, _)| (a, b));
    out
}

fn unit(mut v: [f32; DIMS]) -> [f32; DIMS] {
    let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if length > 0.0 {
        v.iter_mut().for_each(|x| *x /= length);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meaning;

    fn note(path: &str, content: &str) -> Source {
        let vector = meaning::vector([content]).map_or([0.0; DIMS], |v| v.map(|x| x as f32));
        let node = GraphNode {
            project: "app".into(),
            path: path.into(),
            title: title(path, content),
            words: 0,
            created: 0,
            updated: 0,
            by: "anna".into(),
        };
        Source { node, content: content.into(), vector }
    }

    fn real(notes: Vec<Source>) -> Vec<(u32, u32)> {
        build(notes).links.iter().filter(|l| l.near.is_none()).map(|l| (l.a, l.b)).collect()
    }

    #[test]
    fn finds_every_way_to_point_to_a_note() {
        let links = real(vec![
            note("README.md", "[[Auth]] und [Plan](docs/Mein%20Plan.md), siehe findings/bug.md."),
            note("decisions/auth.md", "Gegenstück: ../README.md und [[README#Start|hier]]"),
            note("docs/Mein Plan.md", "Mehr in `decisions/auth.md`, nicht in fehlt.md oder https://x.de/a.md"),
            note("findings/bug.md", "selbst: bug.md"),
        ]);
        assert_eq!(links, [(0, 1), (0, 2), (0, 3), (2, 1)]);
    }

    #[test]
    fn odd_text_is_fine() {
        assert!(targets("[[ ]] [[ohne ende [[a\nb]] .md ]] ](").is_empty());
        assert_eq!(targets("[[ä|b]] ../../x.md"), ["ä", "../../x.md"]);
        assert!(real(vec![note("a.md", "../../../etc/x.md ..md [[../..]]")]).is_empty());
    }

    #[test]
    fn notes_about_the_same_are_close() {
        let graph = build(vec![
            note("a.md", "Die Datenbank wird jede Nacht gesichert, die Sicherung bleibt 30 Tage."),
            note("b.md", "Database backup runs every night and keeps copies for a month."),
            note("c.md", "Farben der Oberfläche: dunkles Grau, heller Text, runde Ecken."),
            note("d.md", "Der Login nutzt Tokens, die nach einer Stunde ablaufen."),
        ]);
        let best = graph.links.iter().max_by(|a, b| a.near.partial_cmp(&b.near).unwrap()).unwrap();
        assert_eq!((best.a, best.b), (0, 1));
    }

    #[test]
    fn notes_about_different_things_stay_apart() {
        let cases = include_str!("search_cases.txt");
        let notes = cases.lines().skip_while(|l| *l != "[notes]").skip(1).take_while(|l| !l.is_empty());
        let notes: Vec<_> = notes
            .map(|l| {
                let part: Vec<_> = l.split(" | ").collect();
                note(part[0], &format!("# {}\n{}", part[1], part[2]))
            })
            .collect();
        // 24 notes on purpose about 24 things.
        assert!(notes.len() == 24 && build(notes).links.len() <= 5);
    }

    #[test]
    fn titles() {
        assert_eq!(title("x/plan.md", "text\n# Der Plan \n"), "Der Plan");
        assert_eq!(title("x/plan.md", "#\n"), "plan");
    }
}
