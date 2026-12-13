//! The preview of an import as a tree: folders, then the sessions in them
//! (`docs/11` M2-T16). Pure layout; the dialog draws it.

use nsn_import::Preview;

/// One row of the tree, in the order it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    /// A folder, with every session at or under it.
    Folder {
        name: String,
        depth: u8,
        sessions: Vec<usize>,
    },
    /// A session, by its index in the preview.
    Session { index: usize, depth: u8 },
}

#[derive(Default)]
struct Node {
    folders: Vec<(String, Node)>,
    sessions: Vec<usize>,
}

impl Node {
    fn insert(&mut self, path: &[String], index: usize) {
        let Some((name, rest)) = path.split_first() else {
            self.sessions.push(index);
            return;
        };
        let at = self
            .folders
            .iter()
            .position(|(known, _)| known == name)
            .unwrap_or_else(|| {
                self.folders.push((name.clone(), Self::default()));
                self.folders.len() - 1
            });
        self.folders[at].1.insert(rest, index);
    }

    fn all(&self) -> Vec<usize> {
        let mut found = self.sessions.clone();
        for (_, child) in &self.folders {
            found.extend(child.all());
        }
        found
    }

    fn flatten(&self, depth: u8, out: &mut Vec<Entry>) {
        for (name, child) in &self.folders {
            out.push(Entry::Folder {
                name: name.clone(),
                depth,
                sessions: child.all(),
            });
            child.flatten(depth.saturating_add(1), out);
        }
        out.extend(
            self.sessions
                .iter()
                .map(|&index| Entry::Session { index, depth }),
        );
    }
}

/// The rows of `preview`: each folder before what is in it, a folder's
/// subfolders before its own sessions.
pub(super) fn layout(preview: &Preview) -> Vec<Entry> {
    let mut root = Node::default();
    for (index, session) in preview.sessions.iter().enumerate() {
        root.insert(&session.folder, index);
    }
    let mut entries = Vec::new();
    root.flatten(0, &mut entries);
    entries
}

#[cfg(test)]
mod tests {
    use nsn_import::{ImportSession, Target};

    use super::*;

    fn session(name: &str, folder: &[&str]) -> ImportSession {
        ImportSession {
            name: name.to_owned(),
            folder: folder.iter().map(|part| (*part).to_owned()).collect(),
            target: Target::Ssh {
                host: name.to_owned(),
                port: 22,
            },
            jump: None,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn folders_come_before_their_contents_and_root_sessions_last() {
        let preview = Preview {
            sessions: vec![
                session("root", &[]),
                session("core1", &["Lab", "Core"]),
                session("lab1", &["Lab"]),
                session("core2", &["Lab", "Core"]),
            ],
            warnings: Vec::new(),
        };
        assert_eq!(
            layout(&preview),
            vec![
                Entry::Folder {
                    name: "Lab".to_owned(),
                    depth: 0,
                    sessions: vec![2, 1, 3]
                },
                Entry::Folder {
                    name: "Core".to_owned(),
                    depth: 1,
                    sessions: vec![1, 3]
                },
                Entry::Session { index: 1, depth: 2 },
                Entry::Session { index: 3, depth: 2 },
                Entry::Session { index: 2, depth: 1 },
                Entry::Session { index: 0, depth: 0 },
            ]
        );
    }
}
