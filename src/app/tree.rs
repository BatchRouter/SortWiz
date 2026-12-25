//! The folders as they will be, for the preview.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::Path;

use crate::plan::Plan;

#[derive(Debug, Default)]
struct Node {
    folders: BTreeMap<String, Node>,
    /// The new name, the entry of the plan and the move in it.
    files: Vec<(String, usize, usize)>,
    count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Folder {
        depth: usize,
        path: String,
        name: String,
        count: usize,
        open: bool,
    },
    File {
        depth: usize,
        name: String,
        entry: usize,
        at: usize,
    },
}

#[derive(Debug, Default)]
pub struct Tree {
    top: Node,
    pub rows: Vec<Row>,
}

fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_owned()
    } else {
        format!("{path}/{name}")
    }
}

impl Tree {
    pub fn of(plan: &Plan, target: &Path) -> Self {
        let mut top = Node::default();
        for (entry, step) in plan.entries.iter().enumerate() {
            for (at, (_, to)) in step.moves.iter().enumerate() {
                let inside = to.strip_prefix(target).unwrap_or(to);
                let mut parts: Vec<String> = inside
                    .iter()
                    .map(|part| part.to_string_lossy().into_owned())
                    .collect();
                let Some(name) = parts.pop() else { continue };
                top.count += 1;
                let mut node = &mut top;
                for part in parts {
                    node = node.folders.entry(part).or_default();
                    node.count += 1;
                }
                node.files.push((name, entry, at));
            }
        }
        Self {
            top,
            rows: Vec::new(),
        }
    }

    pub fn count(&self) -> usize {
        self.top.count
    }

    /// The folders to open at first: as many as fit in a window, the ones at
    /// the top first.
    pub fn first_look(&self) -> HashSet<String> {
        const FITS: usize = 24;
        let mut open = HashSet::new();
        let mut rows = self.top.folders.len() + self.top.files.len();
        let mut next = VecDeque::from([(String::new(), &self.top)]);
        while let Some((path, node)) = next.pop_front() {
            for (name, folder) in &node.folders {
                let path = join(&path, name);
                rows += folder.folders.len() + folder.files.len();
                if rows > FITS {
                    return open;
                }
                open.insert(path.clone());
                next.push_back((path, folder));
            }
        }
        open
    }

    /// Lists what can be seen.
    pub fn show(&mut self, open: &HashSet<String>) {
        fn list(
            node: &Node,
            depth: usize,
            path: &str,
            open: &HashSet<String>,
            rows: &mut Vec<Row>,
        ) {
            for (name, folder) in &node.folders {
                let path = join(path, name);
                let is_open = open.contains(&path);
                rows.push(Row::Folder {
                    depth,
                    path: path.clone(),
                    name: name.clone(),
                    count: folder.count,
                    open: is_open,
                });
                if is_open {
                    list(folder, depth + 1, &path, open, rows);
                }
            }
            let mut files: Vec<_> = node.files.iter().collect();
            files.sort();
            rows.extend(files.into_iter().map(|(name, entry, at)| Row::File {
                depth,
                name: name.clone(),
                entry: *entry,
                at: *at,
            }));
        }
        self.rows.clear();
        list(&self.top, 0, "", open, &mut self.rows);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{Entry, State};

    #[test]
    fn folders_open_and_count_what_is_in_them() {
        let entry = |to: &str| Entry {
            item: 0,
            state: State::Move,
            moves: vec![("/x/a".into(), Path::new("/t").join(to))],
            unsure: None,
        };
        let plan = Plan {
            entries: vec![entry("M/b/2"), entry("M/a/1"), entry("top")],
            problems: vec![],
        };
        let mut tree = Tree::of(&plan, Path::new("/t"));
        tree.show(&HashSet::new());
        assert_eq!(tree.count(), 3);
        assert_eq!(tree.rows.len(), 2);
        assert!(matches!(
            &tree.rows[0],
            Row::Folder {
                count: 2,
                open: false,
                ..
            }
        ));
        tree.show(&HashSet::from(["M".into(), "M/a".into()]));
        let names: Vec<_> = tree
            .rows
            .iter()
            .map(|row| match row {
                Row::Folder { depth, name, .. } | Row::File { depth, name, .. } => {
                    format!("{depth}{name}")
                }
            })
            .collect();
        assert_eq!(names, ["0M", "1a", "21", "1b", "0top"]);
        let all = ["M", "M/a", "M/b"].map(str::to_owned);
        assert_eq!(tree.first_look(), HashSet::from(all));
        // More than a window can show stays closed.
        let many: Vec<_> = (0..30).map(|n| entry(&format!("M/{n}"))).collect();
        let plan = Plan {
            entries: many,
            problems: vec![],
        };
        assert!(Tree::of(&plan, Path::new("/t")).first_look().is_empty());
    }
}
