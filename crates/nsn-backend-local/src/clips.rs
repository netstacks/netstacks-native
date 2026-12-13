//! Clipboard history in `store.db`: scrubbed before storage, pruned on every write.

use async_trait::async_trait;
use nsn_ai::scrub_credentials;
use nsn_backend::{ClipCopy, ClipEntry, ClipOrigin, ClipboardHistory};
use nsn_core::BackendError;
use nsn_store::{Clip, ClipPatch, NewClip, RequiredPatch, Store, StoreError};

use crate::db::{Db, correlation_id, now};

/// Setting key: most unpinned clips kept.
const COUNT_KEY: &str = "clips.max_count";
/// Setting key: days an unpinned clip is kept.
const AGE_KEY: &str = "clips.max_age_days";
/// Unpinned clips kept when the setting is absent.
pub(crate) const DEFAULT_MAX_COUNT: usize = 200;
/// Days an unpinned clip is kept when the setting is absent.
pub(crate) const DEFAULT_MAX_AGE_DAYS: i64 = 30;
/// The largest clip stored. Bigger copies are not snippets worth re-pasting.
pub(crate) const MAX_CLIP_BYTES: usize = 64 * 1024;
/// The longest tab title kept as provenance.
const MAX_TAB_CHARS: usize = 80;
const SECONDS_PER_DAY: i64 = 86_400;
/// Separates the origin from the tab title inside `clips.source`.
const SOURCE_SEPARATOR: char = '\t';

/// The history over the shared store.
#[derive(Clone)]
pub(crate) struct LocalClips {
    db: Db,
}

impl LocalClips {
    pub(crate) fn new(db: Db) -> Self {
        Self { db }
    }
}

/// Retention read from settings; an absent or unreadable value is the default.
fn retention(store: &Store) -> Result<(usize, i64), StoreError> {
    let read = |key: &str| -> Result<Option<String>, StoreError> {
        Ok(store.settings().get(key)?.map(|setting| setting.value))
    };
    let count = read(COUNT_KEY)?
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(DEFAULT_MAX_COUNT);
    let days = read(AGE_KEY)?
        .and_then(|value| value.trim().parse().ok())
        .filter(|days| *days >= 0)
        .unwrap_or(DEFAULT_MAX_AGE_DAYS);
    Ok((count, days))
}

/// A tab title safe to keep: credentials scrubbed, no control characters, short.
fn clean_tab(tab: &str) -> String {
    scrub_credentials(tab)
        .text
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_TAB_CHARS)
        .collect()
}

fn entry(clip: Clip) -> ClipEntry {
    let (origin, tab) = clip
        .source
        .split_once(SOURCE_SEPARATOR)
        .and_then(|(origin, tab)| Some((ClipOrigin::parse(origin)?, tab.to_owned())))
        .unwrap_or((ClipOrigin::Selection, String::new()));
    ClipEntry {
        id: clip.id,
        content: clip.content,
        origin,
        tab,
        copied_at: clip.created_at,
        pinned: clip.pinned,
    }
}

#[async_trait]
impl ClipboardHistory for LocalClips {
    async fn record(&self, copy: ClipCopy) -> Result<Option<ClipEntry>, BackendError> {
        // Scrub before the text goes anywhere near the store or the blocking pool.
        let content = scrub_credentials(&copy.content).text;
        if content.trim().is_empty() || content.len() > MAX_CLIP_BYTES {
            return Ok(None);
        }
        let source = format!(
            "{}{SOURCE_SEPARATOR}{}",
            copy.origin.as_str(),
            clean_tab(&copy.tab)
        );
        let id = format!("clip-{}", correlation_id());
        self.db
            .run("saving a clipboard entry", move |store| {
                let clips = store.clips();
                if clips.has_pinned_content(&content)? {
                    return Ok(None);
                }
                clips.delete_unpinned_content(&content)?;
                let created_at = now();
                clips.create(&NewClip {
                    id: id.clone(),
                    content,
                    source,
                    session_id: None,
                    created_at,
                    pinned: false,
                })?;
                let (keep, days) = retention(store)?;
                clips.prune(
                    keep,
                    created_at.saturating_sub(days.saturating_mul(SECONDS_PER_DAY)),
                )?;
                Ok(clips.get(&id)?.map(entry))
            })
            .await
    }

    async fn list(&self) -> Result<Vec<ClipEntry>, BackendError> {
        self.db
            .run("loading clipboard history", |store| {
                let mut clips = store.clips().list()?;
                // The store lists newest first; the stable sort keeps that inside each group.
                clips.sort_by_key(|clip| !clip.pinned);
                Ok(clips.into_iter().map(entry).collect())
            })
            .await
    }

    async fn set_pinned(&self, id: &str, pinned: bool) -> Result<bool, BackendError> {
        let id = id.to_owned();
        self.db
            .run("pinning a clipboard entry", move |store| {
                store.clips().update(
                    &id,
                    ClipPatch {
                        pinned: RequiredPatch::Set(pinned),
                        ..ClipPatch::default()
                    },
                )
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<bool, BackendError> {
        let id = id.to_owned();
        self.db
            .run("deleting a clipboard entry", move |store| {
                store.clips().delete(&id)
            })
            .await
    }

    async fn clear_unpinned(&self) -> Result<usize, BackendError> {
        self.db
            .run("clearing the clipboard history", |store| {
                store.clips().delete_all_unpinned()
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use nsn_store::NewSetting;

    use super::*;

    fn history() -> (LocalClips, Arc<Mutex<Store>>) {
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
        (LocalClips::new(Db::new(store.clone())), store)
    }

    fn copy(content: &str) -> ClipCopy {
        ClipCopy {
            content: content.to_owned(),
            origin: ClipOrigin::Selection,
            tab: "core-rtr".to_owned(),
        }
    }

    fn set_setting(store: &Arc<Mutex<Store>>, key: &str, value: &str) {
        store
            .lock()
            .expect("store")
            .settings()
            .create(&NewSetting {
                key: key.to_owned(),
                value: value.to_owned(),
                updated_at: 1,
            })
            .expect("setting");
    }

    #[tokio::test]
    async fn a_copy_is_scrubbed_and_keeps_its_provenance() {
        let (history, store) = history();
        let stored = history
            .record(copy("enable secret 9 $9$hunter$two\nshow clock"))
            .await
            .expect("record")
            .expect("stored");
        assert_eq!(stored.content, "enable secret 9 [REDACTED]\nshow clock");
        assert_eq!(stored.origin, ClipOrigin::Selection);
        assert_eq!(stored.tab, "core-rtr");
        assert!(stored.copied_at > 0 && !stored.pinned);
        let row = store
            .lock()
            .expect("store")
            .clips()
            .get(&stored.id)
            .unwrap()
            .unwrap();
        assert!(!row.content.contains("hunter"));
        assert_eq!(row.source, "selection\tcore-rtr");
    }

    #[tokio::test]
    async fn a_credential_in_the_tab_title_is_scrubbed_too() {
        let (history, _) = history();
        let osc = ClipCopy {
            origin: ClipOrigin::Osc52,
            tab: "ssh password=hunter2\u{7}".to_owned(),
            ..copy("show version")
        };
        let stored = history.record(osc).await.unwrap().unwrap();
        assert_eq!(stored.origin, ClipOrigin::Osc52);
        assert_eq!(stored.tab, "ssh password=[REDACTED]");
    }

    #[tokio::test]
    async fn blank_and_oversized_copies_are_not_stored() {
        let (history, _) = history();
        assert!(history.record(copy("  \n\t")).await.unwrap().is_none());
        let huge = "a".repeat(MAX_CLIP_BYTES + 1);
        assert!(history.record(copy(&huge)).await.unwrap().is_none());
        assert_eq!(history.list().await.unwrap().len(), 0);
    }

    fn insert(store: &Arc<Mutex<Store>>, id: &str, created_at: i64, pinned: bool) {
        store
            .lock()
            .expect("store")
            .clips()
            .create(&NewClip {
                id: id.to_owned(),
                content: id.to_owned(),
                source: "selection\tcore-rtr".to_owned(),
                session_id: None,
                created_at,
                pinned,
            })
            .expect("clip");
    }

    fn contents(entries: Vec<ClipEntry>) -> Vec<String> {
        entries.into_iter().map(|entry| entry.content).collect()
    }

    #[tokio::test]
    async fn clearing_removes_the_unpinned_and_keeps_the_pinned() {
        let (history, store) = history();
        insert(&store, "old", 1, false);
        insert(&store, "keep", 2, true);
        insert(&store, "new", 3, false);
        assert_eq!(history.clear_unpinned().await.unwrap(), 2);
        assert_eq!(contents(history.list().await.unwrap()), ["keep"]);
        assert_eq!(history.clear_unpinned().await.unwrap(), 0);
    }

    #[tokio::test]
    async fn pinned_entries_list_first_then_newest() {
        let (history, store) = history();
        insert(&store, "one", 10, false);
        insert(&store, "two", 20, true);
        insert(&store, "three", 30, false);
        insert(&store, "four", 5, true);
        assert_eq!(
            contents(history.list().await.unwrap()),
            ["two", "four", "three", "one"]
        );
        assert!(history.set_pinned("one", true).await.unwrap());
        assert!(!history.set_pinned("missing", true).await.unwrap());
        assert_eq!(
            contents(history.list().await.unwrap()),
            ["two", "one", "four", "three"]
        );
        assert!(history.delete("two").await.unwrap());
        assert!(!history.delete("two").await.unwrap());
    }

    #[tokio::test]
    async fn the_defaults_keep_200_unpinned_clips_for_30_days() {
        assert_eq!((DEFAULT_MAX_COUNT, DEFAULT_MAX_AGE_DAYS), (200, 30));
        let (history, store) = history();
        insert(&store, "ancient-pinned", 1, true);
        insert(&store, "ancient", 2, false);
        for index in 0..DEFAULT_MAX_COUNT {
            insert(
                &store,
                &format!("recent-{index}"),
                now() - 60 - i64::try_from(index).unwrap(),
                false,
            );
        }
        history.record(copy("newest")).await.unwrap().unwrap();
        let kept = history.list().await.unwrap();
        assert_eq!(kept.len(), 1 + DEFAULT_MAX_COUNT);
        assert_eq!(
            kept[0].content, "ancient-pinned",
            "pinned stays, however old"
        );
        assert_eq!(kept[1].content, "newest");
        assert!(kept.iter().all(|entry| entry.content != "ancient"));
        assert!(
            kept.iter()
                .all(|entry| entry.content != format!("recent-{}", DEFAULT_MAX_COUNT - 1)),
            "the oldest unpinned clip beyond the count is dropped"
        );
    }

    #[tokio::test]
    async fn settings_override_the_count_and_age_and_bad_values_fall_back() {
        let (history, store) = history();
        set_setting(&store, COUNT_KEY, " 2 ");
        set_setting(&store, AGE_KEY, "not a number");
        insert(&store, "a", now() - 100, false);
        insert(&store, "b", now() - 50, false);
        history.record(copy("c")).await.unwrap().unwrap();
        assert_eq!(contents(history.list().await.unwrap()), ["c", "b"]);

        store
            .lock()
            .unwrap()
            .settings()
            .update(
                AGE_KEY,
                nsn_store::SettingPatch {
                    value: RequiredPatch::Set("0".to_owned()),
                },
                2,
            )
            .unwrap();
        history.record(copy("d")).await.unwrap().unwrap();
        // A zero-day age keeps nothing older than this second.
        assert!(!contents(history.list().await.unwrap()).contains(&"b".to_owned()));
    }

    #[tokio::test]
    async fn repeating_a_copy_replaces_the_old_entry_and_a_pinned_one_is_kept_as_is() {
        let (history, _) = history();
        history.record(copy("show clock")).await.unwrap().unwrap();
        history.record(copy("show clock")).await.unwrap().unwrap();
        let entries = history.list().await.unwrap();
        assert_eq!(entries.len(), 1);
        assert!(history.set_pinned(&entries[0].id, true).await.unwrap());
        assert!(history.record(copy("show clock")).await.unwrap().is_none());
        assert_eq!(history.list().await.unwrap().len(), 1);
    }
}
