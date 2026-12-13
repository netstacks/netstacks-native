//! Paste presets in `store.db` (`docs/11` M2-T13).

use async_trait::async_trait;
use nsn_backend::{PastePresetDraft, PastePresets};
use nsn_core::{BackendError, PastePreset};
use nsn_store::StoreError;
use nsn_term::{CliFlavour, PasteStep};

use crate::db::{Db, correlation_id};

/// The longest preset name kept.
const MAX_NAME_CHARS: usize = 80;

/// The presets over the shared store.
#[derive(Clone)]
pub(crate) struct LocalPastePresets {
    db: Db,
}

impl LocalPastePresets {
    pub(crate) fn new(db: Db) -> Self {
        Self { db }
    }
}

fn invalid(field: &str) -> BackendError {
    BackendError::InvalidInput {
        field: field.to_owned(),
    }
}

/// The draft as it is stored: a trimmed name, known steps once each in the
/// order they run, and known flavours (not `auto`) once each.
fn check(draft: PastePresetDraft) -> Result<(String, Vec<String>, Vec<String>), BackendError> {
    let name = draft.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(invalid("name"));
    }
    let mut chosen = Vec::new();
    for id in &draft.steps {
        chosen.push(PasteStep::from_id(id).ok_or_else(|| invalid("steps"))?);
    }
    let steps = PasteStep::ALL
        .into_iter()
        .filter(|step| chosen.contains(step))
        .map(|step| step.id().to_owned())
        .collect();
    let mut auto_for: Vec<String> = Vec::new();
    for id in draft.auto_for {
        let known = CliFlavour::ALL
            .into_iter()
            .any(|flavour| flavour != CliFlavour::Auto && flavour.id() == id);
        if !known {
            return Err(invalid("auto_for"));
        }
        if !auto_for.contains(&id) {
            auto_for.push(id);
        }
    }
    Ok((name, steps, auto_for))
}

#[async_trait]
impl PastePresets for LocalPastePresets {
    async fn list(&self) -> Result<Vec<PastePreset>, BackendError> {
        self.db
            .run("loading paste presets", |store| {
                store.paste_presets().list()
            })
            .await
    }

    async fn save(
        &self,
        id: Option<&str>,
        draft: PastePresetDraft,
    ) -> Result<PastePreset, BackendError> {
        let (name, steps, auto_for) = check(draft)?;
        let id = id.map(str::to_owned);
        let found = self
            .db
            .run("saving a paste preset", move |store| {
                let presets = store.paste_presets();
                let preset = if let Some(id) = id {
                    let Some(existing) = presets.get(&id)? else {
                        return Ok(None);
                    };
                    let preset = PastePreset {
                        name,
                        steps,
                        auto_for,
                        ..existing
                    };
                    presets.replace(&preset)?;
                    preset
                } else {
                    let preset = PastePreset {
                        id: format!("preset-{}", correlation_id()),
                        name,
                        steps,
                        auto_for,
                        built_in: false,
                    };
                    presets.create(&preset)?;
                    preset
                };
                presets.release_flavours(&preset.id, &preset.auto_for)?;
                Ok::<_, StoreError>(Some(preset))
            })
            .await?;
        found.ok_or_else(|| BackendError::NotFound {
            resource: "the paste preset".to_owned(),
        })
    }

    async fn delete(&self, id: &str) -> Result<bool, BackendError> {
        let id = id.to_owned();
        self.db
            .run("deleting a paste preset", move |store| {
                store.paste_presets().delete(&id)
            })
            .await
    }

    async fn restore_built_ins(&self) -> Result<(), BackendError> {
        self.db
            .run("restoring the built-in paste presets", |store| {
                store.paste_presets().restore_built_ins()
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use nsn_store::Store;

    use super::*;

    fn presets() -> LocalPastePresets {
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
        LocalPastePresets::new(Db::new(store))
    }

    fn draft(name: &str, steps: &[&str], auto_for: &[&str]) -> PastePresetDraft {
        let own = |items: &[&str]| items.iter().map(|item| (*item).to_owned()).collect();
        PastePresetDraft {
            name: name.to_owned(),
            steps: own(steps),
            auto_for: own(auto_for),
        }
    }

    #[tokio::test]
    async fn saving_orders_steps_and_a_flavour_picks_one_preset() {
        let presets = presets();
        let mine = presets
            .save(
                None,
                draft(" Mine ", &["dedent", "normalize-lf", "dedent"], &["linux"]),
            )
            .await
            .unwrap();
        assert_eq!(mine.name, "Mine");
        assert_eq!(mine.steps, ["normalize-lf", "dedent"]);
        assert!(!mine.built_in);
        let all = presets.list().await.unwrap();
        let linux = all
            .iter()
            .find(|preset| preset.id == "linux-shell")
            .unwrap();
        assert_eq!(linux.auto_for, Vec::<String>::new());
        assert_eq!(all.last().unwrap().id, mine.id);
    }

    #[tokio::test]
    async fn bad_drafts_are_refused_and_unknown_ids_are_not_found() {
        let presets = presets();
        for bad in [
            draft("  ", &[], &[]),
            draft("x", &["nope"], &[]),
            draft("x", &[], &["vyos"]),
            draft("x", &[], &["auto"]),
        ] {
            assert!(matches!(
                presets.save(None, bad).await,
                Err(BackendError::InvalidInput { .. })
            ));
        }
        assert!(matches!(
            presets.save(Some("missing"), draft("x", &[], &[])).await,
            Err(BackendError::NotFound { .. })
        ));
    }

    #[tokio::test]
    async fn built_ins_stay_and_restore_resets_them() {
        let presets = presets();
        assert!(!presets.delete("raw").await.unwrap());
        presets
            .save(Some("panos"), draft("Edited", &[], &[]))
            .await
            .unwrap();
        presets.restore_built_ins().await.unwrap();
        let all = presets.list().await.unwrap();
        let panos = all.iter().find(|preset| preset.id == "panos").unwrap();
        assert_eq!(panos.name, "PAN-OS");
        assert_eq!(panos.auto_for, ["paloalto", "fortinet"]);
        let mine = presets.save(None, draft("Mine", &[], &[])).await.unwrap();
        assert!(presets.delete(&mine.id).await.unwrap());
    }
}
