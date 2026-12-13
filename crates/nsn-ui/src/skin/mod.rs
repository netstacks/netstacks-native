//! Native window chrome, action filtering, tabs, and sidebar trees.

pub mod actions;
pub mod sidebar;
pub mod tabs;
pub mod window;

pub(crate) use actions::menu_plan;
pub use actions::{
    ActionSet, ActionState, ChromeAction, GO_TO_TAB_COUNT, KeyChord, MenuEntry, MenuGroup,
    SIDEBAR_CONTEXT, TEXT_FIELD_CONTEXT, UserShortcuts, chord_text, context_item, context_items,
    install_chrome, install_menus, mapped_chord, mapped_chord_from_text, menu_entry, menu_tree,
    native_menu_bar, rebind_chrome, recorded_chord, shortcut, text_field_shortcuts, user_chord,
};
pub use sidebar::{
    DropTarget, RowButton, RowKind, RowMark, SectionTool, Sidebar, SidebarAccessibility,
    SidebarDrag, SidebarEvent, SidebarRow, SidebarRowAccessibility, SidebarSection,
};
pub use tabs::{
    NewTabButton, TabAccessibility, TabConnectionState, TabData, TabDrag, TabStrip,
    TabStripAccessibility, TabStripEvent,
};
pub use window::{window_background, window_options};
