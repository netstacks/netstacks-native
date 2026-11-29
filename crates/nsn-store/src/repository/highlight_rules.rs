use rusqlite::{Connection, Row, params};

use super::{delete_by_id, optional, push_patch, push_required, update_by_id};
use crate::error::Result;
use crate::{Patch, RequiredPatch};

/// A regex and cell attributes for terminal-output highlighting.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightRule {
    /// Caller-supplied stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Regex source interpreted by the terminal model.
    pub pattern: String,
    /// Optional foreground colour token or value.
    pub foreground: Option<String>,
    /// Optional background colour token or value.
    pub background: Option<String>,
    /// Whether matching cells are bold.
    pub bold: bool,
    /// Whether matching cells are italic.
    pub italic: bool,
    /// Whether matching cells are underlined.
    pub underline: bool,
    /// Whether the rule participates in rendering.
    pub enabled: bool,
    /// Rule evaluation/display position.
    pub position: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Values required to create a highlight rule.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewHighlightRule {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Regex source.
    pub pattern: String,
    /// Optional foreground colour.
    pub foreground: Option<String>,
    /// Optional background colour.
    pub background: Option<String>,
    /// Bold attribute.
    pub bold: bool,
    /// Italic attribute.
    pub italic: bool,
    /// Underline attribute.
    pub underline: bool,
    /// Enabled state.
    pub enabled: bool,
    /// Evaluation/display position.
    pub position: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable highlight-rule fields. An all-`Keep` patch executes no SQL.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HighlightRulePatch {
    /// Replace or retain the display name.
    pub name: RequiredPatch<String>,
    /// Replace or retain the regex source.
    pub pattern: RequiredPatch<String>,
    /// Set, clear, or retain the foreground colour.
    pub foreground: Patch<String>,
    /// Set, clear, or retain the background colour.
    pub background: Patch<String>,
    /// Replace or retain bold.
    pub bold: RequiredPatch<bool>,
    /// Replace or retain italic.
    pub italic: RequiredPatch<bool>,
    /// Replace or retain underline.
    pub underline: RequiredPatch<bool>,
    /// Replace or retain enabled.
    pub enabled: RequiredPatch<bool>,
    /// Replace or retain the position.
    pub position: RequiredPatch<i64>,
    /// Replace or retain the modification timestamp.
    pub updated_at: RequiredPatch<i64>,
}

/// Repository for `highlight_rules`.
pub struct HighlightRuleRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> HighlightRuleRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Insert a highlight rule.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn create(&self, new: &NewHighlightRule) -> Result<()> {
        self.connection.execute(
            "INSERT INTO highlight_rules \
             (id, name, pattern, foreground, background, bold, italic, underline, \
              enabled, position, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                new.id,
                new.name,
                new.pattern,
                new.foreground,
                new.background,
                new.bold,
                new.italic,
                new.underline,
                new.enabled,
                new.position,
                new.created_at,
                new.updated_at
            ],
        )?;
        Ok(())
    }

    /// Fetch a rule by identifier.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn get(&self, id: &str) -> Result<Option<HighlightRule>> {
        optional(self.connection.query_row(
            "SELECT id, name, pattern, foreground, background, bold, italic, underline, \
                    enabled, position, created_at, updated_at FROM highlight_rules WHERE id = ?1",
            [id],
            map_rule,
        ))
    }

    /// List rules in evaluation order.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn list(&self) -> Result<Vec<HighlightRule>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, pattern, foreground, background, bold, italic, underline, \
                    enabled, position, created_at, updated_at \
             FROM highlight_rules ORDER BY position, id",
        )?;
        let rows = statement.query_map([], map_rule)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update. Returns `false` for an all-`Keep` patch or a missing rule.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: HighlightRulePatch) -> Result<bool> {
        let mut assignments = Vec::new();
        let mut values = Vec::new();
        push_required(&mut assignments, &mut values, "name = ?", patch.name);
        push_required(&mut assignments, &mut values, "pattern = ?", patch.pattern);
        push_patch(
            &mut assignments,
            &mut values,
            "foreground = ?",
            "foreground = NULL",
            patch.foreground,
        );
        push_patch(
            &mut assignments,
            &mut values,
            "background = ?",
            "background = NULL",
            patch.background,
        );
        push_required(&mut assignments, &mut values, "bold = ?", patch.bold);
        push_required(&mut assignments, &mut values, "italic = ?", patch.italic);
        push_required(
            &mut assignments,
            &mut values,
            "underline = ?",
            patch.underline,
        );
        push_required(&mut assignments, &mut values, "enabled = ?", patch.enabled);
        push_required(
            &mut assignments,
            &mut values,
            "position = ?",
            patch.position,
        );
        push_required(
            &mut assignments,
            &mut values,
            "updated_at = ?",
            patch.updated_at,
        );
        update_by_id(
            self.connection,
            "highlight_rules",
            &assignments,
            &mut values,
            id,
        )
    }

    /// Delete a highlight rule.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete(&self, id: &str) -> Result<bool> {
        delete_by_id(self.connection, "highlight_rules", id)
    }
}

fn map_rule(row: &Row<'_>) -> rusqlite::Result<HighlightRule> {
    Ok(HighlightRule {
        id: row.get(0)?,
        name: row.get(1)?,
        pattern: row.get(2)?,
        foreground: row.get(3)?,
        background: row.get(4)?,
        bold: row.get(5)?,
        italic: row.get(6)?,
        underline: row.get(7)?,
        enabled: row.get(8)?,
        position: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;

    #[test]
    fn highlight_rule_round_trip_and_set_clear_keep() {
        let store = test_store();
        let repository = store.highlight_rules();
        let original = HighlightRule {
            id: "rule-1".into(),
            name: "Errors".into(),
            pattern: "(?i)error|failed".into(),
            foreground: Some("#ff0000".into()),
            background: Some("#200000".into()),
            bold: true,
            italic: false,
            underline: true,
            enabled: true,
            position: 2,
            created_at: 10,
            updated_at: 11,
        };
        repository
            .create(&NewHighlightRule {
                id: original.id.clone(),
                name: original.name.clone(),
                pattern: original.pattern.clone(),
                foreground: original.foreground.clone(),
                background: original.background.clone(),
                bold: original.bold,
                italic: original.italic,
                underline: original.underline,
                enabled: original.enabled,
                position: original.position,
                created_at: original.created_at,
                updated_at: original.updated_at,
            })
            .unwrap();
        assert_eq!(repository.get("rule-1").unwrap(), Some(original.clone()));
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);
        assert!(
            !repository
                .update("rule-1", HighlightRulePatch::default())
                .unwrap()
        );
        assert_eq!(repository.get("rule-1").unwrap(), Some(original.clone()));

        repository
            .update(
                "rule-1",
                HighlightRulePatch {
                    name: RequiredPatch::Set("Warnings".into()),
                    pattern: RequiredPatch::Set("warning".into()),
                    foreground: Patch::Clear,
                    background: Patch::Clear,
                    bold: RequiredPatch::Set(false),
                    italic: RequiredPatch::Set(true),
                    underline: RequiredPatch::Set(false),
                    enabled: RequiredPatch::Set(false),
                    position: RequiredPatch::Set(3),
                    updated_at: RequiredPatch::Set(12),
                },
            )
            .unwrap();
        assert_eq!(
            repository.get("rule-1").unwrap(),
            Some(HighlightRule {
                name: "Warnings".into(),
                pattern: "warning".into(),
                foreground: None,
                background: None,
                bold: false,
                italic: true,
                underline: false,
                enabled: false,
                position: 3,
                updated_at: 12,
                ..original.clone()
            })
        );

        repository
            .update(
                "rule-1",
                HighlightRulePatch {
                    name: RequiredPatch::Keep,
                    pattern: RequiredPatch::Keep,
                    foreground: Patch::Set("yellow".into()),
                    background: Patch::Set("black".into()),
                    bold: RequiredPatch::Keep,
                    italic: RequiredPatch::Keep,
                    underline: RequiredPatch::Keep,
                    enabled: RequiredPatch::Keep,
                    position: RequiredPatch::Keep,
                    updated_at: RequiredPatch::Keep,
                },
            )
            .unwrap();
        let changed = repository.get("rule-1").unwrap().unwrap();
        assert_eq!(changed.foreground, Some("yellow".into()));
        assert_eq!(changed.background, Some("black".into()));
        assert!(repository.delete("rule-1").unwrap());
    }
}
