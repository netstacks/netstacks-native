use std::collections::BTreeMap;

use rusqlite::{Connection, params};

use crate::error::{Result, StoreError};
use crate::{Placement, TreeNode};

/// Place sessions and folders, all or none.
///
/// A folder may not end up inside itself or one of its own subfolders; the
/// whole change is rolled back when it would.
///
/// # Errors
/// Returns an error if SQLite rejects the operation or the result would put a
/// folder inside itself.
pub(crate) fn arrange(
    connection: &Connection,
    placements: &[Placement],
    updated_at: i64,
) -> Result<()> {
    let transaction = connection.unchecked_transaction()?;
    for placement in placements {
        let (table, id, parent_column) = match &placement.node {
            TreeNode::Session(id) => ("saved_sessions", id, "folder_id"),
            TreeNode::Folder(id) => ("folders", id, "parent_id"),
        };
        transaction.execute(
            &format!(
                "UPDATE {table} SET {parent_column} = ?1, position = ?2, updated_at = ?3 \
                 WHERE id = ?4"
            ),
            params![placement.parent_id, placement.position, updated_at, id],
        )?;
    }
    if has_loop(&transaction)? {
        return Err(StoreError::Invalid {
            what: "a folder cannot be inside itself",
        });
    }
    transaction.commit()?;
    Ok(())
}

/// Whether following any folder's parents ever returns to a folder seen before.
fn has_loop(connection: &Connection) -> Result<bool> {
    let mut statement = connection.prepare("SELECT id, parent_id FROM folders")?;
    let parents = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?
        .collect::<std::result::Result<BTreeMap<_, _>, _>>()?;
    Ok(parents.keys().any(|start| {
        let mut current = parents.get(start).and_then(Option::as_ref);
        let mut steps = 0;
        while let Some(parent) = current {
            if parent == start || steps > parents.len() {
                return true;
            }
            steps += 1;
            current = parents.get(parent).and_then(Option::as_ref);
        }
        false
    }))
}

#[cfg(test)]
mod tests {
    use crate::repository::test_store;
    use crate::{Folder, NewFolder, Placement, StoreError, TreeNode};

    fn folder(store: &crate::Store, id: &str, parent: Option<&str>, position: i64) {
        store
            .folders()
            .create(&NewFolder {
                id: id.into(),
                name: id.into(),
                parent_id: parent.map(Into::into),
                position,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
    }

    fn get(store: &crate::Store, id: &str) -> Folder {
        store.folders().get(id).unwrap().unwrap()
    }

    #[test]
    fn placements_apply_together_and_stamp_the_time() {
        let store = test_store();
        folder(&store, "a", None, 0);
        folder(&store, "b", None, 1);
        store
            .arrange(
                &[
                    Placement {
                        node: TreeNode::Folder("b".into()),
                        parent_id: Some("a".into()),
                        position: 4,
                    },
                    Placement {
                        node: TreeNode::Folder("a".into()),
                        parent_id: None,
                        position: 7,
                    },
                ],
                50,
            )
            .unwrap();
        let (a, b) = (get(&store, "a"), get(&store, "b"));
        assert_eq!((a.parent_id, a.position, a.updated_at), (None, 7, 50));
        assert_eq!(
            (b.parent_id.as_deref(), b.position, b.updated_at),
            (Some("a"), 4, 50)
        );
    }

    #[test]
    fn a_folder_cannot_move_into_itself_or_a_descendant_and_nothing_changes() {
        let store = test_store();
        folder(&store, "a", None, 0);
        folder(&store, "b", Some("a"), 0);
        folder(&store, "c", None, 1);
        for (moved, into) in [("a", "a"), ("a", "b")] {
            let result = store.arrange(
                &[
                    Placement {
                        node: TreeNode::Folder("c".into()),
                        parent_id: Some("a".into()),
                        position: 9,
                    },
                    Placement {
                        node: TreeNode::Folder(moved.into()),
                        parent_id: Some(into.into()),
                        position: 0,
                    },
                ],
                50,
            );
            assert!(matches!(result, Err(StoreError::Invalid { .. })), "{moved}");
            assert_eq!(get(&store, "c").parent_id, None, "rolled back");
            assert_eq!(get(&store, "a").parent_id, None);
        }
    }
}
