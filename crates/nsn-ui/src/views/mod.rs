//! Virtualized terminal and data-table views.

pub mod table;
pub mod terminal;

pub use table::{
    TableCellAccessibility, TableColumn, TableCursor, TableGridAccessibility,
    TableHeaderAccessibility, TablePage, TablePageRequest, TablePageResult, TableRow,
    TableRowAccessibility, TableSource, TableView,
};
pub use terminal::{TerminalAccessibility, TerminalView};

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
}
