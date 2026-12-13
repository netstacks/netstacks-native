//! Typed repositories for each schema table.

mod ai;
mod app_state;
mod arrange;
mod clips;
mod controller_profiles;
mod credential_profiles;
mod folders;
mod highlight_rules;
mod host_keys;
mod jump_hosts;
mod mapped_keys;
mod paste_presets;
mod recordings;
mod saved_sessions;
mod settings;
mod snippets;
mod terminal_themes;
mod tunnels;
mod vault;
mod window_layouts;

pub use ai::{AiConversation, AiMessage, AiProvider, AiRepository, QuickPromptRow};
pub use app_state::AppStateRepository;
pub use clips::{Clip, ClipPatch, ClipRepository, NewClip};
pub use controller_profiles::{
    ControllerProfile, ControllerProfilePatch, ControllerProfileRepository, NewControllerProfile,
};
pub use credential_profiles::{
    CredentialProfilePatch, CredentialProfileRepository, NewCredentialProfile,
};
pub use folders::FolderRepository;
pub use highlight_rules::{
    HighlightRule, HighlightRulePatch, HighlightRuleRepository, NewHighlightRule,
};
pub use host_keys::{HostKeyPatch, HostKeyRepository, NewHostKey};
pub use jump_hosts::JumpHostRepository;
pub use mapped_keys::{MappedKey, MappedKeyPatch, MappedKeyRepository, NewMappedKey};
pub use nsn_core::{
    CredentialKind, CredentialProfile, Folder, FolderPatch, HostKeyRecord as HostKey,
    HostKeySource, JumpHost, JumpHostPatch, NewFolder, NewJumpHost, NewSavedSession, NewTunnel,
    Osc52Policy, Placement, ProfileSettings, Recording, SavedSession, SavedSessionPatch,
    SerialFlowControl, SerialParity, SessionProtocol, TreeNode, Tunnel, TunnelDirection,
    TunnelPatch,
};
pub use paste_presets::PastePresetRepository;
pub use recordings::{NewRecording, RecordingPatch, RecordingRepository};
pub use saved_sessions::SavedSessionRepository;
pub use settings::{NewSetting, Setting, SettingPatch, SettingRepository};
pub use snippets::{NewSnippet, Snippet, SnippetPatch, SnippetRepository};
pub use terminal_themes::{
    NewTerminalTheme, TerminalTheme, TerminalThemePatch, TerminalThemeRepository,
};
pub use tunnels::TunnelRepository;
pub use vault::{
    NewVaultMeta, NewVaultRecord, VaultMeta, VaultMetaPatch, VaultMetaRepository, VaultRecord,
    VaultRecordPatch, VaultRecordRepository,
};
pub use window_layouts::{
    NewWindowLayout, WindowLayout, WindowLayoutPatch, WindowLayoutRepository,
};

pub(crate) use arrange::arrange as arrange_placements;

use rusqlite::types::{Type, Value};
use rusqlite::{Connection, OptionalExtension, Row, params_from_iter};

use crate::error::Result;
use crate::{Patch, RequiredPatch};

fn push_patch<T: Into<Value>>(
    assignments: &mut Vec<&'static str>,
    values: &mut Vec<Value>,
    set_fragment: &'static str,
    clear_fragment: &'static str,
    patch: Patch<T>,
) {
    match patch {
        Patch::Set(value) => {
            assignments.push(set_fragment);
            values.push(value.into());
        }
        Patch::Clear => assignments.push(clear_fragment),
        Patch::Keep => {}
    }
}

fn push_required<T: Into<Value>>(
    assignments: &mut Vec<&'static str>,
    values: &mut Vec<Value>,
    set_fragment: &'static str,
    patch: RequiredPatch<T>,
) {
    match patch {
        RequiredPatch::Set(value) => {
            assignments.push(set_fragment);
            values.push(value.into());
        }
        RequiredPatch::Keep => {}
    }
}

fn update_by_id(
    connection: &Connection,
    table: &'static str,
    assignments: &[&'static str],
    values: &mut Vec<Value>,
    id: &str,
    updated_at: Option<i64>,
) -> Result<bool> {
    update_by_key(connection, table, "id", assignments, values, id, updated_at)
}

fn update_by_key(
    connection: &Connection,
    table: &'static str,
    key_column: &'static str,
    assignments: &[&'static str],
    values: &mut Vec<Value>,
    key: &str,
    updated_at: Option<i64>,
) -> Result<bool> {
    if assignments.is_empty() {
        return row_exists(connection, table, key_column, key);
    }
    let timestamp_assignment = if updated_at.is_some() {
        ", updated_at = ?"
    } else {
        ""
    };
    // `table`, `key_column`, and every assignment fragment are fixed by
    // repository code. Only values and the caller's key are bound parameters.
    let sql = format!(
        "UPDATE {table} SET {}{timestamp_assignment} WHERE {key_column} = ?",
        assignments.join(", ")
    );
    if let Some(updated_at) = updated_at {
        values.push(Value::Integer(updated_at));
    }
    values.push(Value::Text(key.to_owned()));
    Ok(connection.execute(&sql, params_from_iter(values.iter()))? > 0)
}

fn row_exists(
    connection: &Connection,
    table: &'static str,
    key_column: &'static str,
    key: &str,
) -> Result<bool> {
    let sql = format!("SELECT 1 FROM {table} WHERE {key_column} = ?1");
    Ok(optional(connection.query_row(&sql, [key], |_| Ok(())))?.is_some())
}

fn delete_by_id(connection: &Connection, table: &'static str, id: &str) -> Result<bool> {
    let sql = format!("DELETE FROM {table} WHERE id = ?1");
    Ok(connection.execute(&sql, [id])? > 0)
}

fn optional<T>(result: std::result::Result<T, rusqlite::Error>) -> Result<Option<T>> {
    Ok(result.optional()?)
}

fn text_enum<T>(
    row: &Row<'_>,
    index: usize,
    field: &'static str,
    parse: fn(&str) -> Option<T>,
) -> rusqlite::Result<T> {
    let value: String = row.get(index)?;
    parse(&value).ok_or_else(|| invalid_text_enum(index, field, &value))
}

fn optional_text_enum<T>(
    row: &Row<'_>,
    index: usize,
    field: &'static str,
    parse: fn(&str) -> Option<T>,
) -> rusqlite::Result<Option<T>> {
    let value: Option<String> = row.get(index)?;
    value
        .map(|value| parse(&value).ok_or_else(|| invalid_text_enum(index, field, &value)))
        .transpose()
}

fn invalid_text_enum(index: usize, field: &'static str, value: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        index,
        Type::Text,
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("unknown {field} {value}"),
        )
        .into(),
    )
}

#[cfg(test)]
pub(crate) fn test_store() -> crate::Store {
    crate::Store::open_in_memory().unwrap()
}

#[cfg(test)]
pub(crate) fn create_test_session(store: &crate::Store, id: &str) {
    store
        .connection
        .execute(
            "INSERT INTO saved_sessions \
             (id, name, position, protocol, scrollback_lines, auto_reconnect, created_at, updated_at) \
             VALUES (?1, ?1, 0, 'ssh', 1000, 0, 1, 1)",
            [id],
        )
        .unwrap();
}
