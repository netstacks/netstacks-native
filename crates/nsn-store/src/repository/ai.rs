//! The assistant's tables (`docs/12` M3-T3): providers, conversations and their
//! messages, quick prompts, the engineer profile and the system prompt overrides.
//!
//! Nothing here is secret. API keys and custom header values are vault records,
//! and conversation text is stored only after the sanitizer has run (the caller's
//! duty; this layer stores what it is given).

use rusqlite::{Connection, Row, params};

use super::optional;
use crate::error::Result;

/// One configured model provider. The kind is the stable lower-case name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiProvider {
    /// Stable identifier; the vault record `ai.<id>` holds its key.
    pub id: String,
    /// `anthropic`, `openai`, `openrouter`, `litellm`, `custom` or `ollama`.
    pub kind: String,
    /// Display name.
    pub name: String,
    /// Base URL, or empty for a hosted kind's own address.
    pub base_url: String,
    /// Whether the provider may be used.
    pub enabled: bool,
    /// The model used when a request names none.
    pub default_model: Option<String>,
    /// The model ids the user picked from the provider's list, as a JSON array.
    pub models: String,
    /// The reply budget, where the user set one.
    pub max_tokens: Option<u32>,
    /// Names of the custom headers (custom kind), as a JSON array. The values
    /// are in the vault record `ai.<id>:headers`.
    pub header_names: String,
    /// Whether the server's certificate is verified. Only a self-hosted
    /// provider can have this off (`docs/03` §4.5).
    pub verify_tls: bool,
    /// An extra certificate authority as PEM text, or empty. Public, not a secret.
    pub ca_pem: String,
    /// Creation timestamp.
    pub created_at: i64,
    /// Last modification timestamp.
    pub updated_at: i64,
}

/// A saved conversation's header row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiConversation {
    /// Stable identifier.
    pub id: String,
    /// Display title.
    pub title: String,
    /// Creation timestamp.
    pub created_at: i64,
    /// Time of the last message.
    pub updated_at: i64,
}

/// One stored message. `content` is sanitized text; `proposals` is JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiMessage {
    /// `user` or `assistant`.
    pub role: String,
    /// Sanitized text.
    pub content: String,
    /// Command proposals as a JSON array.
    pub proposals: String,
}

/// A saved quick prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickPromptRow {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The prompt text.
    pub text: String,
}

/// Repository for the assistant's tables.
pub struct AiRepository<'connection> {
    connection: &'connection Connection,
}

impl<'connection> AiRepository<'connection> {
    pub(crate) fn new(connection: &'connection Connection) -> Self {
        Self { connection }
    }

    /// Every provider by name, ignoring case.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn providers(&self) -> Result<Vec<AiProvider>> {
        let mut statement = self.connection.prepare(
            "SELECT id, kind, name, base_url, enabled, default_model, models, max_tokens, \
             header_names, created_at, updated_at, verify_tls, ca_pem FROM ai_providers \
             ORDER BY name COLLATE NOCASE, id",
        )?;
        let rows = statement.query_map([], map_provider)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Create a provider, or replace the one with the same id and keep its
    /// creation time.
    /// # Errors
    /// Returns an error if SQLite rejects the operation, such as an unknown kind.
    pub fn put_provider(&self, provider: &AiProvider) -> Result<()> {
        self.connection.execute(
            "INSERT INTO ai_providers (id, kind, name, base_url, enabled, default_model, models, \
             max_tokens, header_names, created_at, updated_at, verify_tls, ca_pem) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
             ON CONFLICT (id) DO UPDATE SET kind = excluded.kind, name = excluded.name, \
             base_url = excluded.base_url, enabled = excluded.enabled, \
             default_model = excluded.default_model, models = excluded.models, \
             max_tokens = excluded.max_tokens, header_names = excluded.header_names, \
             updated_at = excluded.updated_at, verify_tls = excluded.verify_tls, \
             ca_pem = excluded.ca_pem",
            params![
                provider.id,
                provider.kind,
                provider.name,
                provider.base_url,
                provider.enabled,
                provider.default_model,
                provider.models,
                provider.max_tokens,
                provider.header_names,
                provider.created_at,
                provider.updated_at,
                provider.verify_tls,
                provider.ca_pem
            ],
        )?;
        Ok(())
    }

    /// Delete a provider, returning whether it existed.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete_provider(&self, id: &str) -> Result<bool> {
        Ok(self
            .connection
            .execute("DELETE FROM ai_providers WHERE id = ?1", [id])?
            > 0)
    }

    /// Every conversation header, most recently active first.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn conversations(&self) -> Result<Vec<AiConversation>> {
        let mut statement = self.connection.prepare(
            "SELECT id, title, created_at, updated_at FROM ai_conversations \
             ORDER BY updated_at DESC, id",
        )?;
        let rows = statement.query_map([], map_conversation)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// One conversation header.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn conversation(&self, id: &str) -> Result<Option<AiConversation>> {
        optional(self.connection.query_row(
            "SELECT id, title, created_at, updated_at FROM ai_conversations WHERE id = ?1",
            [id],
            map_conversation,
        ))
    }

    /// Create a conversation header, or retitle an existing one.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn put_conversation(&self, id: &str, title: &str, now: i64) -> Result<()> {
        self.connection.execute(
            "INSERT INTO ai_conversations (id, title, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?3) \
             ON CONFLICT (id) DO UPDATE SET title = excluded.title, \
             updated_at = excluded.updated_at",
            params![id, title, now],
        )?;
        Ok(())
    }

    /// Delete a conversation and its messages, returning whether it existed.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete_conversation(&self, id: &str) -> Result<bool> {
        Ok(self
            .connection
            .execute("DELETE FROM ai_conversations WHERE id = ?1", [id])?
            > 0)
    }

    /// A conversation's messages, oldest first. With `last`, only that many of
    /// the newest (still oldest first).
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn messages(&self, conversation_id: &str, last: Option<usize>) -> Result<Vec<AiMessage>> {
        let limit = last.map_or(-1, |n| i64::try_from(n).unwrap_or(i64::MAX));
        let mut statement = self.connection.prepare(
            "SELECT role, content, proposals FROM (SELECT seq, role, content, proposals \
             FROM ai_messages WHERE conversation_id = ?1 ORDER BY seq DESC LIMIT ?2) ORDER BY seq",
        )?;
        let rows = statement.query_map(params![conversation_id, limit], |row| {
            Ok(AiMessage {
                role: row.get(0)?,
                content: row.get(1)?,
                proposals: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Append messages to a conversation and move its activity time.
    /// # Errors
    /// Returns an error if SQLite rejects the operation, such as an unknown
    /// conversation.
    pub fn append_messages(
        &self,
        conversation_id: &str,
        messages: &[AiMessage],
        now: i64,
    ) -> Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        for message in messages {
            transaction.execute(
                "INSERT INTO ai_messages (conversation_id, role, content, proposals, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    conversation_id,
                    message.role,
                    message.content,
                    message.proposals,
                    now
                ],
            )?;
        }
        transaction.execute(
            "UPDATE ai_conversations SET updated_at = ?2 WHERE id = ?1",
            params![conversation_id, now],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Replace a conversation: its title and every message, in one transaction.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn replace_conversation(
        &self,
        id: &str,
        title: &str,
        messages: &[AiMessage],
        now: i64,
    ) -> Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute("DELETE FROM ai_messages WHERE conversation_id = ?1", [id])?;
        transaction.execute(
            "INSERT INTO ai_conversations (id, title, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?3) \
             ON CONFLICT (id) DO UPDATE SET title = excluded.title, \
             updated_at = excluded.updated_at",
            params![id, title, now],
        )?;
        for message in messages {
            transaction.execute(
                "INSERT INTO ai_messages (conversation_id, role, content, proposals, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, message.role, message.content, message.proposals, now],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Every quick prompt by name, ignoring case.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn quick_prompts(&self) -> Result<Vec<QuickPromptRow>> {
        let mut statement = self
            .connection
            .prepare("SELECT id, name, text FROM quick_prompts ORDER BY name COLLATE NOCASE, id")?;
        let rows = statement.query_map([], |row| {
            Ok(QuickPromptRow {
                id: row.get(0)?,
                name: row.get(1)?,
                text: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Create a quick prompt or replace the one with the same id.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn put_quick_prompt(&self, prompt: &QuickPromptRow, now: i64) -> Result<()> {
        self.connection.execute(
            "INSERT INTO quick_prompts (id, name, text, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?4) \
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, text = excluded.text, \
             updated_at = excluded.updated_at",
            params![prompt.id, prompt.name, prompt.text, now],
        )?;
        Ok(())
    }

    /// Delete a quick prompt, returning whether it existed.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete_quick_prompt(&self, id: &str) -> Result<bool> {
        Ok(self
            .connection
            .execute("DELETE FROM quick_prompts WHERE id = ?1", [id])?
            > 0)
    }

    /// The engineer profile text, when one is saved.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn profile(&self) -> Result<Option<String>> {
        optional(
            self.connection
                .query_row("SELECT text FROM ai_profile WHERE id = 1", [], |row| {
                    row.get(0)
                }),
        )
    }

    /// Save the engineer profile text, replacing the old one.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn put_profile(&self, text: &str, now: i64) -> Result<()> {
        self.connection.execute(
            "INSERT INTO ai_profile (id, text, updated_at) VALUES (1, ?1, ?2) \
             ON CONFLICT (id) DO UPDATE SET text = excluded.text, \
             updated_at = excluded.updated_at",
            params![text, now],
        )?;
        Ok(())
    }

    /// A system prompt override by key, when one is saved.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn prompt(&self, key: &str) -> Result<Option<String>> {
        optional(self.connection.query_row(
            "SELECT text FROM ai_prompts WHERE key = ?1",
            [key],
            |row| row.get(0),
        ))
    }

    /// Save a system prompt override, replacing the old one.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn put_prompt(&self, key: &str, text: &str, now: i64) -> Result<()> {
        self.connection.execute(
            "INSERT INTO ai_prompts (key, text, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT (key) DO UPDATE SET text = excluded.text, \
             updated_at = excluded.updated_at",
            params![key, text, now],
        )?;
        Ok(())
    }

    /// Remove a system prompt override, returning whether there was one.
    /// # Errors
    /// Returns an error if SQLite rejects the operation.
    pub fn delete_prompt(&self, key: &str) -> Result<bool> {
        Ok(self
            .connection
            .execute("DELETE FROM ai_prompts WHERE key = ?1", [key])?
            > 0)
    }
}

fn map_provider(row: &Row<'_>) -> rusqlite::Result<AiProvider> {
    Ok(AiProvider {
        id: row.get(0)?,
        kind: row.get(1)?,
        name: row.get(2)?,
        base_url: row.get(3)?,
        enabled: row.get(4)?,
        default_model: row.get(5)?,
        models: row.get(6)?,
        max_tokens: row.get(7)?,
        header_names: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
        verify_tls: row.get(11)?,
        ca_pem: row.get(12)?,
    })
}

fn map_conversation(row: &Row<'_>) -> rusqlite::Result<AiConversation> {
    Ok(AiConversation {
        id: row.get(0)?,
        title: row.get(1)?,
        created_at: row.get(2)?,
        updated_at: row.get(3)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::test_store;

    fn provider(id: &str, name: &str) -> AiProvider {
        AiProvider {
            id: id.to_owned(),
            kind: "ollama".to_owned(),
            name: name.to_owned(),
            base_url: "http://localhost:11434".to_owned(),
            enabled: true,
            default_model: Some("llama3".to_owned()),
            models: "[\"llama3\"]".to_owned(),
            max_tokens: Some(2048),
            header_names: "[]".to_owned(),
            created_at: 1,
            updated_at: 1,
            verify_tls: true,
            ca_pem: String::new(),
        }
    }

    fn message(role: &str, content: &str) -> AiMessage {
        AiMessage {
            role: role.to_owned(),
            content: content.to_owned(),
            proposals: "[]".to_owned(),
        }
    }

    #[test]
    fn providers_round_trip_replace_and_refuse_an_unknown_kind() {
        let store = test_store();
        let ai = store.ai();
        ai.put_provider(&provider("p2", "beta")).unwrap();
        ai.put_provider(&provider("p1", "Alpha")).unwrap();
        let mut changed = provider("p1", "Alpha 2");
        changed.created_at = 99;
        changed.enabled = false;
        ai.put_provider(&changed).unwrap();
        let listed = ai.providers().unwrap();
        assert_eq!(
            listed.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["Alpha 2", "beta"]
        );
        assert_eq!(listed[0].created_at, 1, "creation time is kept");
        assert!(!listed[0].enabled);
        assert!(listed[0].verify_tls, "verification is on unless turned off");
        let mut unknown = provider("p3", "x");
        unknown.kind = "gemini".to_owned();
        assert!(ai.put_provider(&unknown).is_err());
        assert!(ai.delete_provider("p1").unwrap());
        assert!(!ai.delete_provider("p1").unwrap());
    }

    #[test]
    fn the_certificate_policy_round_trips() {
        let store = test_store();
        let mut row = provider("p1", "Alpha");
        row.verify_tls = false;
        row.ca_pem = "-----BEGIN CERTIFICATE-----".to_owned();
        store.ai().put_provider(&row).unwrap();
        let read = store.ai().providers().unwrap();
        assert!(!read[0].verify_tls);
        assert_eq!(read[0].ca_pem, row.ca_pem);
    }

    #[test]
    fn messages_keep_order_window_and_cascade_on_delete() {
        let store = test_store();
        let ai = store.ai();
        ai.put_conversation("c1", "First", 10).unwrap();
        ai.put_conversation("c2", "Second", 20).unwrap();
        ai.append_messages(
            "c1",
            &[
                message("user", "a"),
                message("assistant", "b"),
                message("user", "c"),
            ],
            30,
        )
        .unwrap();
        let all = ai.messages("c1", None).unwrap();
        assert_eq!(
            all.iter().map(|m| m.content.as_str()).collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        let last = ai.messages("c1", Some(2)).unwrap();
        assert_eq!(
            last.iter().map(|m| m.content.as_str()).collect::<Vec<_>>(),
            ["b", "c"]
        );
        assert_eq!(
            ai.conversations().unwrap()[0].id,
            "c1",
            "the newest activity is first"
        );
        assert!(
            ai.append_messages("missing", &[message("user", "x")], 1)
                .is_err()
        );
        ai.replace_conversation("c1", "Renamed", &[message("user", "z")], 40)
            .unwrap();
        assert_eq!(ai.messages("c1", None).unwrap().len(), 1);
        assert_eq!(ai.conversation("c1").unwrap().unwrap().title, "Renamed");
        assert_eq!(ai.conversation("c1").unwrap().unwrap().created_at, 10);
        assert!(ai.delete_conversation("c1").unwrap());
        assert_eq!(ai.messages("c1", None).unwrap().len(), 0);
        assert!(!ai.delete_conversation("c1").unwrap());
    }

    #[test]
    fn quick_prompts_profile_and_prompts_replace_and_delete() {
        let store = test_store();
        let ai = store.ai();
        let prompt = |name: &str, text: &str| QuickPromptRow {
            id: "q1".to_owned(),
            name: name.to_owned(),
            text: text.to_owned(),
        };
        ai.put_quick_prompt(&prompt("Explain", "Explain this"), 1)
            .unwrap();
        ai.put_quick_prompt(&prompt("Explain 2", "Explain more"), 2)
            .unwrap();
        assert_eq!(
            ai.quick_prompts().unwrap(),
            vec![prompt("Explain 2", "Explain more")]
        );
        assert!(ai.delete_quick_prompt("q1").unwrap());
        assert!(!ai.delete_quick_prompt("q1").unwrap());

        assert_eq!(ai.profile().unwrap(), None);
        ai.put_profile("CCNP", 1).unwrap();
        ai.put_profile("CCIE", 2).unwrap();
        assert_eq!(ai.profile().unwrap().as_deref(), Some("CCIE"));

        assert_eq!(ai.prompt("system").unwrap(), None);
        ai.put_prompt("system", "Be brief.", 1).unwrap();
        assert_eq!(ai.prompt("system").unwrap().as_deref(), Some("Be brief."));
        assert!(ai.delete_prompt("system").unwrap());
        assert!(!ai.delete_prompt("system").unwrap());
    }
}
