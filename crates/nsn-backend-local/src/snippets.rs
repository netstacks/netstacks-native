//! Snippets in `store.db`: plain text, stored unencrypted.

use async_trait::async_trait;
use nsn_backend::{Snippet, SnippetDraft, SnippetStore};
use nsn_core::BackendError;
use nsn_store::{NewSnippet, Patch, RequiredPatch, SnippetPatch};

use crate::db::{Db, correlation_id, now};

/// The longest body stored. A snippet is a command or a few, not a script file.
pub(crate) const MAX_BODY_BYTES: usize = 64 * 1024;

/// The snippets over the shared store.
#[derive(Clone)]
pub(crate) struct LocalSnippets {
    db: Db,
}

impl LocalSnippets {
    pub(crate) fn new(db: Db) -> Self {
        Self { db }
    }
}

/// A draft with its optional fields trimmed, or the field that is wrong.
fn checked(draft: SnippetDraft) -> Result<SnippetDraft, BackendError> {
    let invalid = |field: &str| BackendError::InvalidInput {
        field: field.to_owned(),
    };
    let optional = |value: Option<String>| {
        value
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let name = draft.name.trim().to_owned();
    if name.is_empty() {
        return Err(invalid("name"));
    }
    if draft.body.trim().is_empty() || draft.body.len() > MAX_BODY_BYTES {
        return Err(invalid("body"));
    }
    Ok(SnippetDraft {
        name,
        body: draft.body,
        folder: optional(draft.folder),
        host_filter: optional(draft.host_filter),
    })
}

fn snippet(row: nsn_store::Snippet) -> Snippet {
    Snippet {
        id: row.id,
        name: row.name,
        body: row.body,
        folder: row.folder,
        host_filter: row.host_filter,
    }
}

fn set_or_clear(value: Option<String>) -> Patch<String> {
    value.map_or(Patch::Clear, Patch::Set)
}

#[async_trait]
impl SnippetStore for LocalSnippets {
    async fn list(&self) -> Result<Vec<Snippet>, BackendError> {
        self.db
            .run("loading snippets", |store| {
                Ok(store.snippets().list()?.into_iter().map(snippet).collect())
            })
            .await
    }

    async fn create(&self, draft: SnippetDraft) -> Result<Snippet, BackendError> {
        let draft = checked(draft)?;
        let id = format!("snippet-{}", correlation_id());
        self.db
            .run("saving a snippet", move |store| {
                let stamp = now();
                let new = NewSnippet {
                    id,
                    name: draft.name,
                    body: draft.body,
                    folder: draft.folder,
                    host_filter: draft.host_filter,
                    created_at: stamp,
                    updated_at: stamp,
                };
                store.snippets().create(&new)?;
                Ok(Snippet {
                    id: new.id,
                    name: new.name,
                    body: new.body,
                    folder: new.folder,
                    host_filter: new.host_filter,
                })
            })
            .await
    }

    async fn update(&self, id: &str, draft: SnippetDraft) -> Result<bool, BackendError> {
        let draft = checked(draft)?;
        let id = id.to_owned();
        self.db
            .run("saving a snippet", move |store| {
                store.snippets().update(
                    &id,
                    SnippetPatch {
                        name: RequiredPatch::Set(draft.name),
                        body: RequiredPatch::Set(draft.body),
                        folder: set_or_clear(draft.folder),
                        host_filter: set_or_clear(draft.host_filter),
                    },
                    now(),
                )
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<bool, BackendError> {
        let id = id.to_owned();
        self.db
            .run("deleting a snippet", move |store| {
                store.snippets().delete(&id)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use nsn_store::Store;

    use super::*;

    fn snippets() -> LocalSnippets {
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
        LocalSnippets::new(Db::new(store))
    }

    fn draft(name: &str, body: &str) -> SnippetDraft {
        SnippetDraft {
            name: name.to_owned(),
            body: body.to_owned(),
            folder: None,
            host_filter: None,
        }
    }

    #[tokio::test]
    async fn create_list_update_and_delete_round_trip() {
        let snippets = snippets();
        let made = snippets
            .create(SnippetDraft {
                folder: Some(" Cisco ".into()),
                host_filter: Some("   ".into()),
                ..draft("  Version ", "show version")
            })
            .await
            .expect("create");
        assert_eq!(made.name, "Version");
        assert_eq!(made.folder.as_deref(), Some("Cisco"));
        assert_eq!(made.host_filter, None);
        assert_eq!(snippets.list().await.expect("list"), vec![made.clone()]);

        let changed = snippets
            .update(
                &made.id,
                SnippetDraft {
                    folder: None,
                    host_filter: Some("core-rtr".into()),
                    ..draft("Clock", "show clock\nshow ntp status")
                },
            )
            .await
            .expect("update");
        assert!(changed);
        let listed = snippets.list().await.expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Clock");
        assert_eq!(listed[0].body, "show clock\nshow ntp status");
        assert_eq!(listed[0].folder, None);
        assert_eq!(listed[0].host_filter.as_deref(), Some("core-rtr"));

        assert!(snippets.delete(&made.id).await.expect("delete"));
        assert!(!snippets.delete(&made.id).await.expect("delete again"));
        assert_eq!(snippets.list().await.expect("list").len(), 0);
    }

    #[tokio::test]
    async fn a_missing_snippet_is_not_updated() {
        let snippets = snippets();
        assert!(
            !snippets
                .update("missing", draft("a", "b"))
                .await
                .expect("update")
        );
    }

    #[tokio::test]
    async fn blank_or_oversized_fields_are_refused_and_nothing_is_stored() {
        let snippets = snippets();
        for (name, body, field) in [
            ("  ", "show clock", "name"),
            ("Clock", " \n ", "body"),
            ("Clock", &"x".repeat(MAX_BODY_BYTES + 1), "body"),
        ] {
            let refused = snippets.create(draft(name, body)).await;
            assert!(
                matches!(&refused, Err(BackendError::InvalidInput { field: f }) if f == field),
                "{refused:?}"
            );
        }
        assert_eq!(snippets.list().await.expect("list").len(), 0);
        let made = snippets.create(draft("a", "b")).await.expect("create");
        assert!(matches!(
            snippets.update(&made.id, draft("", "b")).await,
            Err(BackendError::InvalidInput { .. })
        ));
    }

    #[tokio::test]
    async fn the_list_is_by_name_ignoring_case() {
        let snippets = snippets();
        for name in ["banana", "Apple", "cherry"] {
            snippets.create(draft(name, "x")).await.expect("create");
        }
        let names: Vec<_> = snippets
            .list()
            .await
            .expect("list")
            .into_iter()
            .map(|snippet| snippet.name)
            .collect();
        assert_eq!(names, ["Apple", "banana", "cherry"]);
    }
}
