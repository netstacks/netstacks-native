//! Typed repositories for each schema table.

mod clips;
mod controller_profiles;
mod credential_profiles;
mod folders;
mod highlight_rules;
mod host_keys;
mod jump_hosts;
mod recordings;
mod saved_sessions;
mod settings;
mod terminal_themes;
mod tunnels;
mod vault;
mod window_layouts;

pub use clips::{Clip, ClipPatch, ClipRepository, NewClip};
pub use controller_profiles::{
    ControllerProfile, ControllerProfilePatch, ControllerProfileRepository, NewControllerProfile,
};
pub use credential_profiles::{
    CredentialKind, CredentialProfile, CredentialProfilePatch, CredentialProfileRepository,
    NewCredentialProfile,
};
pub use folders::{Folder, FolderPatch, FolderRepository, NewFolder};
pub use highlight_rules::{
    HighlightRule, HighlightRulePatch, HighlightRuleRepository, NewHighlightRule,
};
pub use host_keys::{HostKey, HostKeyPatch, HostKeyRepository, HostKeySource, NewHostKey};
pub use jump_hosts::{JumpHost, JumpHostPatch, JumpHostRepository, NewJumpHost};
pub use recordings::{NewRecording, Recording, RecordingPatch, RecordingRepository};
pub use saved_sessions::{
    NewSavedSession, Osc52Policy, SavedSession, SavedSessionPatch, SavedSessionRepository,
    SerialFlowControl, SerialParity, SessionProtocol,
};
pub use settings::{NewSetting, Setting, SettingPatch, SettingRepository};
pub use terminal_themes::{
    NewTerminalTheme, TerminalTheme, TerminalThemePatch, TerminalThemeRepository,
};
pub use tunnels::{NewTunnel, Tunnel, TunnelDirection, TunnelPatch, TunnelRepository};
pub use vault::{
    NewVaultMeta, NewVaultRecord, VaultMeta, VaultMetaPatch, VaultMetaRepository, VaultRecord,
    VaultRecordPatch, VaultRecordRepository,
};
pub use window_layouts::{
    NewWindowLayout, WindowLayout, WindowLayoutPatch, WindowLayoutRepository,
};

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
) -> Result<bool> {
    if assignments.is_empty() {
        return Ok(false);
    }
    // `table` and every assignment fragment are fixed by repository code. Only
    // values and the caller's identifier are bound parameters.
    let sql = format!("UPDATE {table} SET {} WHERE id = ?", assignments.join(", "));
    values.push(Value::Text(id.to_owned()));
    Ok(connection.execute(&sql, params_from_iter(values.iter()))? > 0)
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
