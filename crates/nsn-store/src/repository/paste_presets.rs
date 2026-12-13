use nsn_core::PastePreset;
use rusqlite::{Connection, Row, params};

use super::optional;
use crate::error::Result;

/// The presets that ship with the app, mirroring migration 14's seed: id, name,
/// steps and the flavours each is picked for.
const BUILT_INS: [(&str, &str, &str, &str); 5] = [
    (
        "ios-clean",
        "IOS clean paste",
        "normalize-lf,strip-trailing-ws,collapse-blank-lines,strip-comments",
        "cisco-ios,cisco-ios-xr,cisco-nxos,arista",
    ),
    (
        "junos-set",
        "Junos set-mode",
        "normalize-lf,strip-trailing-ws,display-set-to-set",
        "juniper",
    ),
    (
        "panos",
        "PAN-OS",
        "normalize-lf,strip-trailing-ws",
        "paloalto,fortinet",
    ),
    ("linux-shell", "Linux shell", "normalize-lf", "linux"),
    ("raw", "Raw", "", ""),
];

const COLUMNS: &str = "id, name, steps, auto_for, built_in";

/// Repository for `paste_presets`.
pub struct PastePresetRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> PastePresetRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Every preset, in list order.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<PastePreset>> {
        let mut statement = self.connection.prepare(&format!(
            "SELECT {COLUMNS} FROM paste_presets ORDER BY position, id"
        ))?;
        let rows = statement.query_map([], map_preset)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Fetch a preset by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<PastePreset>> {
        optional(self.connection.query_row(
            &format!("SELECT {COLUMNS} FROM paste_presets WHERE id = ?1"),
            [id],
            map_preset,
        ))
    }

    /// Insert a preset after the last one.
    /// # Errors
    /// Returns an error if SQLite rejects the operation, including an
    /// identifier already in use.
    pub fn create(&self, preset: &PastePreset) -> Result<()> {
        self.connection.execute(
            "INSERT INTO paste_presets (id, name, steps, auto_for, built_in, position) \
             VALUES (?1, ?2, ?3, ?4, ?5, \
                     (SELECT COALESCE(MAX(position) + 1, 0) FROM paste_presets))",
            params![
                preset.id,
                preset.name,
                preset.steps.join(","),
                preset.auto_for.join(","),
                preset.built_in
            ],
        )?;
        Ok(())
    }

    /// Replace a preset's name, steps and flavours; whether it exists.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn replace(&self, preset: &PastePreset) -> Result<bool> {
        Ok(self.connection.execute(
            "UPDATE paste_presets SET name = ?2, steps = ?3, auto_for = ?4 WHERE id = ?1",
            params![
                preset.id,
                preset.name,
                preset.steps.join(","),
                preset.auto_for.join(",")
            ],
        )? > 0)
    }

    /// Delete a preset that is not built in; whether one was deleted.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        Ok(self.connection.execute(
            "DELETE FROM paste_presets WHERE id = ?1 AND built_in = 0",
            [id],
        )? > 0)
    }

    /// Take `flavours` away from every preset but `keep`, so a flavour picks
    /// one preset only.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn release_flavours(&self, keep: &str, flavours: &[String]) -> Result<()> {
        for preset in self.list()? {
            if preset.id == keep || !preset.auto_for.iter().any(|f| flavours.contains(f)) {
                continue;
            }
            let remaining = PastePreset {
                auto_for: preset
                    .auto_for
                    .iter()
                    .filter(|flavour| !flavours.contains(flavour))
                    .cloned()
                    .collect(),
                ..preset
            };
            self.replace(&remaining)?;
        }
        Ok(())
    }

    /// Put the five built-in presets back as shipped, keeping the user's own.
    /// A flavour a built-in claims is released by the user's presets.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn restore_built_ins(&self) -> Result<()> {
        for (position, (id, name, steps, auto_for)) in (0_i64..).zip(BUILT_INS) {
            self.connection.execute(
                "INSERT INTO paste_presets (id, name, steps, auto_for, built_in, position) \
                 VALUES (?1, ?2, ?3, ?4, 1, ?5) \
                 ON CONFLICT(id) DO UPDATE SET \
                    name = excluded.name, steps = excluded.steps, \
                    auto_for = excluded.auto_for, built_in = 1, position = excluded.position",
                params![id, name, steps, auto_for, position],
            )?;
        }
        for (id, _, _, auto_for) in BUILT_INS {
            self.release_flavours(id, &split(auto_for))?;
        }
        Ok(())
    }
}

fn split(list: &str) -> Vec<String> {
    list.split(',')
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

fn map_preset(row: &Row<'_>) -> rusqlite::Result<PastePreset> {
    Ok(PastePreset {
        id: row.get(0)?,
        name: row.get(1)?,
        steps: split(&row.get::<_, String>(2)?),
        auto_for: split(&row.get::<_, String>(3)?),
        built_in: row.get(4)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;

    fn no_flavours() -> Vec<String> {
        Vec::new()
    }

    fn custom(id: &str, auto_for: &[&str]) -> PastePreset {
        PastePreset {
            id: id.into(),
            name: "Mine".into(),
            steps: vec!["normalize-lf".into(), "dedent".into()],
            auto_for: auto_for
                .iter()
                .map(|flavour| (*flavour).to_owned())
                .collect(),
            built_in: false,
        }
    }

    #[test]
    fn migration_seeds_the_built_ins_the_restore_writes() {
        let store = test_store();
        let seeded = store.paste_presets().list().unwrap();
        let names: Vec<_> = seeded.iter().map(|preset| preset.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "IOS clean paste",
                "Junos set-mode",
                "PAN-OS",
                "Linux shell",
                "Raw"
            ]
        );
        assert!(seeded.iter().all(|preset| preset.built_in));
        store.paste_presets().restore_built_ins().unwrap();
        assert_eq!(store.paste_presets().list().unwrap(), seeded);
        assert_eq!(seeded[0].steps.len(), 4);
        assert_eq!(seeded[2].auto_for, ["paloalto", "fortinet"]);
        assert_eq!(seeded[4].steps, no_flavours());
    }

    #[test]
    fn a_preset_round_trips_in_list_order() {
        let store = test_store();
        let repository = store.paste_presets();
        repository.create(&custom("mine", &["linux"])).unwrap();
        repository.create(&custom("second", &[])).unwrap();
        assert_eq!(
            repository.get("mine").unwrap(),
            Some(custom("mine", &["linux"]))
        );
        let ids: Vec<_> = repository
            .list()
            .unwrap()
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(
            ids,
            [
                "ios-clean",
                "junos-set",
                "panos",
                "linux-shell",
                "raw",
                "mine",
                "second"
            ]
        );
        let renamed = PastePreset {
            name: "Renamed".into(),
            steps: vec![],
            ..custom("mine", &[])
        };
        assert!(repository.replace(&renamed).unwrap());
        assert_eq!(repository.get("mine").unwrap(), Some(renamed));
        assert!(!repository.replace(&custom("missing", &[])).unwrap());
        assert!(repository.create(&custom("mine", &[])).is_err());
    }

    #[test]
    fn only_a_custom_preset_can_be_deleted() {
        let store = test_store();
        let repository = store.paste_presets();
        repository.create(&custom("mine", &[])).unwrap();
        assert!(repository.delete("mine").unwrap());
        assert!(!repository.delete("mine").unwrap());
        assert!(!repository.delete("raw").unwrap());
        assert!(repository.get("raw").unwrap().is_some());
    }

    #[test]
    fn restore_resets_built_ins_and_keeps_the_users_presets() {
        let store = test_store();
        let repository = store.paste_presets();
        repository.create(&custom("mine", &["linux"])).unwrap();
        repository
            .release_flavours("mine", &["linux".into()])
            .unwrap();
        let mut edited = repository.get("panos").unwrap().unwrap();
        edited.steps.clear();
        edited.name = "Edited".into();
        repository.replace(&edited).unwrap();
        // The built-in Linux preset gave up `linux` when `mine` claimed it.
        assert_eq!(
            repository.get("linux-shell").unwrap().unwrap().auto_for,
            no_flavours()
        );

        repository.restore_built_ins().unwrap();
        let panos = repository.get("panos").unwrap().unwrap();
        assert_eq!(panos.name, "PAN-OS");
        assert_eq!(panos.steps, ["normalize-lf", "strip-trailing-ws"]);
        assert_eq!(
            repository.get("linux-shell").unwrap().unwrap().auto_for,
            ["linux"]
        );
        assert_eq!(
            repository.get("mine").unwrap().unwrap().auto_for,
            no_flavours()
        );
    }
}
