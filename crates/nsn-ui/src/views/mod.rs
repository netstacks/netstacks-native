//! Virtualized terminal and data-table views, and the feature views built on them.

pub mod clip_history;
pub mod enrich;
pub mod files;
pub mod find_bar;
pub mod snippets;
pub mod table;
pub mod terminal;
pub mod topology;
pub mod tunnels;

use std::sync::Arc;

use gpui::{SharedString, TextSystem};

pub use clip_history::ClipHistoryView;
pub use enrich::{CardContent, CardSection, EnrichCard, LookupContext, SectionState};
pub use files::{
    EDIT_POLL, FilesKey, FilesRequest, FilesState, FilesView, FilesViewEvent, TransferRow,
    TransferStatus, files_chord, files_key, is_text_file,
};
pub use find_bar::{FindBar, FindBarEvent, FindState};
pub use snippets::{SnippetsView, snippet_menu_items};
pub use table::{
    TableCellAccessibility, TableColumn, TableCursor, TableGridAccessibility,
    TableHeaderAccessibility, TablePage, TablePageRequest, TablePageResult, TableRow,
    TableRowAccessibility, TableSource, TableView,
};
pub use terminal::{
    GridFit, MappedChords, TERMINAL_CONTEXT, TerminalAccessibility, TerminalView,
    TerminalViewEvent, TokenTarget, default_terminal_theme,
};
pub use topology::{TopologyEvent, TopologyState, TopologyView};
pub use tunnels::TunnelsView;

pub(crate) fn resolve_font_family(
    families: &[&str],
    fallback: &str,
    text_system: &TextSystem,
) -> SharedString {
    // The pinned GPUI Linux CosmicTextSystem compares requested families with
    // font-face names directly; resolve_font does not expand fontconfig aliases.
    // Resolving "monospace" to the configured font therefore needs a later
    // text-system change. Keep the documented alias in the preference list and
    // use exact installed-name matching for now rather than claiming otherwise.
    let available = text_system.all_font_names();
    let family = select_font_family(families, &available).unwrap_or(fallback);
    SharedString::from(Arc::<str>::from(family))
}

pub(crate) fn select_font_family<'a, S: AsRef<str>>(
    families: &[&'a str],
    available: &[S],
) -> Option<&'a str> {
    families.iter().copied().find(|family| {
        available
            .iter()
            .any(|candidate| candidate.as_ref().eq_ignore_ascii_case(family))
    })
}

#[cfg(test)]
mod tests {
    use super::select_font_family;

    #[test]
    fn font_selection_uses_list_order_and_ascii_case_insensitive_matching() {
        let available = ["dejavu sans mono", "MENLO"];
        assert_eq!(
            select_font_family(&["SF Mono", "Menlo", "DejaVu Sans Mono"], &available),
            Some("Menlo")
        );
        assert_eq!(
            select_font_family(&["Missing", "DejaVu Sans Mono"], &available),
            Some("DejaVu Sans Mono")
        );
        assert_eq!(select_font_family(&["Missing"], &available), None);
        assert_eq!(select_font_family(&[], &available), None);
    }

    #[test]
    fn unexpanded_fontconfig_alias_falls_through_to_an_installed_name() {
        let available = ["DejaVu Sans Mono"];
        assert_eq!(
            select_font_family(&["monospace", "DejaVu Sans Mono"], &available),
            Some("DejaVu Sans Mono")
        );
    }
}
