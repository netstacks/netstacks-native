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
    /// Whether the pattern is a regex rather than literal text.
    pub is_regex: bool,
    /// Whether letters match only in the case written.
    pub case_sensitive: bool,
    /// Whether a match must start and end at a word boundary.
    pub whole_word: bool,
    /// The group the list shows the rule under.
    pub category: String,
    /// Where rules overlap, the lower number wins.
    pub priority: i64,
    /// The saved session the rule is limited to; none means every tab.
    pub session_id: Option<String>,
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
    /// Regex or literal text.
    pub is_regex: bool,
    /// Case-sensitive matching.
    pub case_sensitive: bool,
    /// Whole-word matching.
    pub whole_word: bool,
    /// The list group.
    pub category: String,
    /// Overlap rank; lower wins.
    pub priority: i64,
    /// The saved session the rule is limited to, or none.
    pub session_id: Option<String>,
    /// Enabled state.
    pub enabled: bool,
    /// Evaluation/display position.
    pub position: i64,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// Mutable highlight-rule fields. An all-`Keep` patch performs no write.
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
    /// Replace or retain regex.
    pub is_regex: RequiredPatch<bool>,
    /// Replace or retain case sensitivity.
    pub case_sensitive: RequiredPatch<bool>,
    /// Replace or retain whole-word matching.
    pub whole_word: RequiredPatch<bool>,
    /// Replace or retain the category.
    pub category: RequiredPatch<String>,
    /// Replace or retain the priority.
    pub priority: RequiredPatch<i64>,
    /// Set, clear, or retain the session the rule is limited to.
    pub session_id: Patch<String>,
    /// Replace or retain enabled.
    pub enabled: RequiredPatch<bool>,
    /// Replace or retain the position.
    pub position: RequiredPatch<i64>,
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
              is_regex, case_sensitive, whole_word, category, priority, session_id, \
              enabled, position, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
            params![
                new.id,
                new.name,
                new.pattern,
                new.foreground,
                new.background,
                new.bold,
                new.italic,
                new.underline,
                new.is_regex,
                new.case_sensitive,
                new.whole_word,
                new.category,
                new.priority,
                new.session_id,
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
                    is_regex, case_sensitive, whole_word, category, priority, session_id, \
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
                    is_regex, case_sensitive, whole_word, category, priority, session_id, \
                    enabled, position, created_at, updated_at \
             FROM highlight_rules ORDER BY position, id",
        )?;
        let rows = statement.query_map([], map_rule)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Apply a typed update and return whether the rule exists.
    /// Any assignment also writes `updated_at`; an all-`Keep` patch performs no write.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn update(&self, id: &str, patch: HighlightRulePatch, updated_at: i64) -> Result<bool> {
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
        push_required(
            &mut assignments,
            &mut values,
            "is_regex = ?",
            patch.is_regex,
        );
        push_required(
            &mut assignments,
            &mut values,
            "case_sensitive = ?",
            patch.case_sensitive,
        );
        push_required(
            &mut assignments,
            &mut values,
            "whole_word = ?",
            patch.whole_word,
        );
        push_required(
            &mut assignments,
            &mut values,
            "category = ?",
            patch.category,
        );
        push_required(
            &mut assignments,
            &mut values,
            "priority = ?",
            patch.priority,
        );
        push_patch(
            &mut assignments,
            &mut values,
            "session_id = ?",
            "session_id = NULL",
            patch.session_id,
        );
        push_required(&mut assignments, &mut values, "enabled = ?", patch.enabled);
        push_required(
            &mut assignments,
            &mut values,
            "position = ?",
            patch.position,
        );
        update_by_id(
            self.connection,
            "highlight_rules",
            &assignments,
            &mut values,
            id,
            Some(updated_at),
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
        is_regex: row.get(8)?,
        case_sensitive: row.get(9)?,
        whole_word: row.get(10)?,
        category: row.get(11)?,
        priority: row.get(12)?,
        session_id: row.get(13)?,
        enabled: row.get(14)?,
        position: row.get(15)?,
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;

    // One rule walked through every field reads best as one test.
    #[allow(clippy::too_many_lines)]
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
            is_regex: true,
            case_sensitive: false,
            whole_word: true,
            category: "Security".into(),
            priority: 5,
            session_id: None,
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
                is_regex: original.is_regex,
                case_sensitive: original.case_sensitive,
                whole_word: original.whole_word,
                category: original.category.clone(),
                priority: original.priority,
                session_id: original.session_id.clone(),
                enabled: original.enabled,
                position: original.position,
                created_at: original.created_at,
                updated_at: original.updated_at,
            })
            .unwrap();
        assert_eq!(repository.get("rule-1").unwrap(), Some(original.clone()));
        assert_eq!(repository.list().unwrap(), vec![original.clone()]);
        assert!(
            repository
                .update("rule-1", HighlightRulePatch::default(), 99)
                .unwrap()
        );
        assert!(
            !repository
                .update("missing", HighlightRulePatch::default(), 99)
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
                    is_regex: RequiredPatch::Set(false),
                    case_sensitive: RequiredPatch::Set(true),
                    whole_word: RequiredPatch::Set(false),
                    category: RequiredPatch::Set("Status".into()),
                    priority: RequiredPatch::Set(9),
                    session_id: Patch::Keep,
                    enabled: RequiredPatch::Set(false),
                    position: RequiredPatch::Set(3),
                },
                12,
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
                is_regex: false,
                case_sensitive: true,
                whole_word: false,
                category: "Status".into(),
                priority: 9,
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
                    is_regex: RequiredPatch::Keep,
                    case_sensitive: RequiredPatch::Keep,
                    whole_word: RequiredPatch::Keep,
                    category: RequiredPatch::Keep,
                    priority: RequiredPatch::Keep,
                    session_id: Patch::Keep,
                    enabled: RequiredPatch::Keep,
                    position: RequiredPatch::Keep,
                },
                13,
            )
            .unwrap();
        let changed = repository.get("rule-1").unwrap().unwrap();
        assert_eq!(changed.foreground, Some("yellow".into()));
        assert_eq!(changed.background, Some("black".into()));
        assert_eq!(changed.updated_at, 13);
        assert!(repository.delete("rule-1").unwrap());
    }
}
