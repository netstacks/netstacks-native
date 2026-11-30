//! Snippets: named text the user inserts at the prompt. No variables, no
//! templating, and never a secret: they are stored unencrypted.

use async_trait::async_trait;
use nsn_core::BackendError;

/// One saved snippet.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snippet {
    /// Stable identifier.
    pub id: String,
    /// Display name, searched and listed.
    pub name: String,
    /// The text inserted at the prompt. It may hold line breaks.
    pub body: String,
    /// The folder the list groups it under, if any.
    pub folder: Option<String>,
    /// The host the snippet is limited to, if any. A snippet without one is
    /// offered on every tab.
    pub host_filter: Option<String>,
}

impl Snippet {
    /// Whether the snippet is offered on a tab whose host is `host`
    /// (`None` for a tab with no host, such as a local shell).
    ///
    /// A snippet with no filter is offered everywhere; one with a filter only
    /// where the host is the same name, ignoring case.
    #[must_use]
    pub fn applies_to(&self, host: Option<&str>) -> bool {
        match (&self.host_filter, host) {
            (None, _) => true,
            (Some(filter), Some(host)) => filter.trim().eq_ignore_ascii_case(host.trim()),
            (Some(_), None) => false,
        }
    }
}

/// The fields of a snippet the user edits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SnippetDraft {
    /// Display name; must not be blank.
    pub name: String,
    /// The text to insert; must not be blank.
    pub body: String,
    /// Optional folder; blank means none.
    pub folder: Option<String>,
    /// Optional host filter; blank means none.
    pub host_filter: Option<String>,
}

/// The snippets of one backend.
///
/// Every call runs on the runtime; the UI never waits on one.
#[async_trait]
pub trait SnippetStore: Send + Sync {
    /// Every snippet, by name.
    async fn list(&self) -> Result<Vec<Snippet>, BackendError>;

    /// Store a new snippet and return it. A blank name or body, or a body over
    /// the size limit, is [`BackendError::InvalidInput`].
    async fn create(&self, draft: SnippetDraft) -> Result<Snippet, BackendError>;

    /// Replace the fields of snippet `id`. Returns whether it exists.
    async fn update(&self, id: &str, draft: SnippetDraft) -> Result<bool, BackendError>;

    /// Delete snippet `id`. Returns whether it existed.
    async fn delete(&self, id: &str) -> Result<bool, BackendError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(host_filter: Option<&str>) -> Snippet {
        Snippet {
            id: "s".into(),
            name: "n".into(),
            body: "b".into(),
            folder: None,
            host_filter: host_filter.map(str::to_owned),
        }
    }

    #[test]
    fn an_unfiltered_snippet_applies_everywhere() {
        assert!(snippet(None).applies_to(None));
        assert!(snippet(None).applies_to(Some("core-rtr")));
    }

    #[test]
    fn a_filtered_snippet_applies_only_to_its_host() {
        let filtered = snippet(Some("Core-RTR"));
        assert!(filtered.applies_to(Some("core-rtr")));
        assert!(filtered.applies_to(Some(" core-rtr ")));
        assert!(!filtered.applies_to(Some("edge-rtr")));
        assert!(!filtered.applies_to(None));
    }
}
