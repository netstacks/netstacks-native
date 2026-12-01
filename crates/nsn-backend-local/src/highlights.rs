//! Highlight rules in `store.db`: patterns and colours, never secrets.

use async_trait::async_trait;
use nsn_backend::{HighlightCategory, HighlightRule, HighlightRuleDraft, HighlightStore};
use nsn_core::BackendError;
use nsn_store::{HighlightRulePatch, NewHighlightRule, Patch, RequiredPatch};

use crate::db::{Db, correlation_id, now};

/// The highlight rules over the shared store.
#[derive(Clone)]
pub(crate) struct LocalHighlights {
    db: Db,
}

impl LocalHighlights {
    pub(crate) fn new(db: Db) -> Self {
        Self { db }
    }
}

fn rule(row: nsn_store::HighlightRule) -> HighlightRule {
    HighlightRule {
        id: row.id,
        draft: HighlightRuleDraft {
            name: row.name,
            pattern: row.pattern,
            is_regex: row.is_regex,
            case_sensitive: row.case_sensitive,
            whole_word: row.whole_word,
            foreground: row.foreground,
            background: row.background,
            bold: row.bold,
            italic: row.italic,
            underline: row.underline,
            category: HighlightCategory::from_label(&row.category),
            priority: row.priority,
            enabled: row.enabled,
            session_id: row.session_id,
        },
    }
}

fn set_or_clear(value: Option<String>) -> Patch<String> {
    value.map_or(Patch::Clear, Patch::Set)
}

fn new_row(id: String, position: i64, draft: HighlightRuleDraft, stamp: i64) -> NewHighlightRule {
    NewHighlightRule {
        id,
        name: draft.name,
        pattern: draft.pattern,
        foreground: draft.foreground,
        background: draft.background,
        bold: draft.bold,
        italic: draft.italic,
        underline: draft.underline,
        is_regex: draft.is_regex,
        case_sensitive: draft.case_sensitive,
        whole_word: draft.whole_word,
        category: draft.category.label().to_owned(),
        priority: draft.priority,
        session_id: draft.session_id,
        enabled: draft.enabled,
        position,
        created_at: stamp,
        updated_at: stamp,
    }
}

/// The ids of rules written so far, so a failed batch can take them back.
fn insert_all(
    store: &nsn_store::Store,
    drafts: Vec<HighlightRuleDraft>,
) -> Result<Vec<String>, nsn_store::StoreError> {
    let repository = store.highlight_rules();
    let first = repository
        .list()?
        .iter()
        .map(|rule| rule.position)
        .max()
        .map_or(0, |last| last + 1);
    let stamp = now();
    let mut written: Vec<String> = Vec::new();
    for (offset, draft) in drafts.into_iter().enumerate() {
        let position = first + i64::try_from(offset).unwrap_or(0);
        let id = format!("highlight-{}", correlation_id());
        if let Err(error) = repository.create(&new_row(id.clone(), position, draft, stamp)) {
            for id in &written {
                let _ = repository.delete(id);
            }
            return Err(error);
        }
        written.push(id);
    }
    Ok(written)
}

#[async_trait]
impl HighlightStore for LocalHighlights {
    async fn list(&self) -> Result<Vec<HighlightRule>, BackendError> {
        self.db
            .run("loading highlight rules", |store| {
                Ok(store
                    .highlight_rules()
                    .list()?
                    .into_iter()
                    .map(rule)
                    .collect())
            })
            .await
    }

    async fn create(&self, draft: HighlightRuleDraft) -> Result<HighlightRule, BackendError> {
        let draft = draft.checked()?;
        let stored = draft.clone();
        let ids = self
            .db
            .run("saving a highlight rule", move |store| {
                insert_all(store, vec![draft])
            })
            .await?;
        ids.into_iter()
            .next()
            .map(|id| HighlightRule { id, draft: stored })
            .ok_or(BackendError::NotFound {
                resource: "the highlight rule".to_owned(),
            })
    }

    async fn create_many(&self, drafts: Vec<HighlightRuleDraft>) -> Result<usize, BackendError> {
        let drafts = drafts
            .into_iter()
            .map(HighlightRuleDraft::checked)
            .collect::<Result<Vec<_>, _>>()?;
        self.db
            .run("importing highlight rules", move |store| {
                insert_all(store, drafts).map(|written| written.len())
            })
            .await
    }

    async fn update(&self, id: &str, draft: HighlightRuleDraft) -> Result<bool, BackendError> {
        let draft = draft.checked()?;
        let id = id.to_owned();
        self.db
            .run("saving a highlight rule", move |store| {
                store.highlight_rules().update(
                    &id,
                    HighlightRulePatch {
                        name: RequiredPatch::Set(draft.name),
                        pattern: RequiredPatch::Set(draft.pattern),
                        foreground: set_or_clear(draft.foreground),
                        background: set_or_clear(draft.background),
                        bold: RequiredPatch::Set(draft.bold),
                        italic: RequiredPatch::Set(draft.italic),
                        underline: RequiredPatch::Set(draft.underline),
                        is_regex: RequiredPatch::Set(draft.is_regex),
                        case_sensitive: RequiredPatch::Set(draft.case_sensitive),
                        whole_word: RequiredPatch::Set(draft.whole_word),
                        category: RequiredPatch::Set(draft.category.label().to_owned()),
                        priority: RequiredPatch::Set(draft.priority),
                        session_id: set_or_clear(draft.session_id),
                        enabled: RequiredPatch::Set(draft.enabled),
                        position: RequiredPatch::Keep,
                    },
                    now(),
                )
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<bool, BackendError> {
        let id = id.to_owned();
        self.db
            .run("deleting a highlight rule", move |store| {
                store.highlight_rules().delete(&id)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use nsn_store::Store;

    use super::*;

    fn highlights() -> LocalHighlights {
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
        LocalHighlights::new(Db::new(store))
    }

    #[tokio::test]
    async fn create_list_update_and_delete_round_trip() {
        let highlights = highlights();
        let mut draft = HighlightRuleDraft::new("  Down ", "down");
        draft.whole_word = true;
        draft.category = HighlightCategory::Status;
        draft.foreground = Some("RGB(255, 0, 0)".to_owned());
        draft.priority = 7;
        let made = highlights.create(draft).await.expect("create");
        assert_eq!(made.draft.name, "Down");
        assert_eq!(made.draft.foreground.as_deref(), Some("#ff0000"));
        assert_eq!(highlights.list().await.expect("list"), vec![made.clone()]);

        let mut changed = made.draft.clone();
        changed.pattern = "up".to_owned();
        changed.foreground = None;
        changed.is_regex = true;
        changed.case_sensitive = true;
        changed.priority = 3;
        changed.enabled = false;
        assert!(
            highlights
                .update(&made.id, changed.clone())
                .await
                .expect("update")
        );
        let listed = highlights.list().await.expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].draft, changed);

        assert!(!highlights.update("missing", changed).await.expect("update"));
        assert!(highlights.delete(&made.id).await.expect("delete"));
        assert!(!highlights.delete(&made.id).await.expect("delete again"));
    }

    #[tokio::test]
    async fn rules_keep_the_order_they_were_made_in() {
        let highlights = highlights();
        for name in ["c", "a", "b"] {
            highlights
                .create(HighlightRuleDraft::new(name, name))
                .await
                .expect("create");
        }
        let names = highlights
            .list()
            .await
            .expect("list")
            .into_iter()
            .map(|rule| rule.draft.name)
            .collect::<Vec<_>>();
        assert_eq!(names, ["c", "a", "b"]);
    }

    #[tokio::test]
    async fn bad_rules_are_refused_and_a_bad_batch_stores_nothing() {
        let highlights = highlights();
        let refused = highlights
            .create(HighlightRuleDraft {
                is_regex: true,
                ..HighlightRuleDraft::new("bad", "(")
            })
            .await;
        assert!(matches!(
            refused,
            Err(BackendError::InvalidInput { field }) if field == "pattern"
        ));
        let batch = highlights
            .create_many(vec![
                HighlightRuleDraft::new("fine", "x"),
                HighlightRuleDraft::new("", "y"),
            ])
            .await;
        assert!(batch.is_err());
        assert_eq!(highlights.list().await.expect("list").len(), 0);
        let count = highlights
            .create_many(vec![
                HighlightRuleDraft::new("one", "1"),
                HighlightRuleDraft::new("two", "2"),
            ])
            .await
            .expect("batch");
        assert_eq!(count, 2);
    }
}
