//! Native window chrome, action filtering, tabs, and sidebar trees.

pub mod actions;
pub mod sidebar;
pub mod tabs;
pub mod window;

pub use actions::{
    ActionSet, ActionState, ChromeAction, GO_TO_TAB_COUNT, KeyChord, MenuEntry, MenuGroup,
    TEXT_FIELD_CONTEXT, context_item, context_items, install_chrome, install_menus, menu_entry,
    menu_tree, shortcut, text_field_shortcuts,
};
pub use sidebar::{
    RowMark, Sidebar, SidebarAccessibility, SidebarEvent, SidebarRow, SidebarRowAccessibility,
    SidebarSection,
};
pub use tabs::{
    TabAccessibility, TabConnectionState, TabData, TabDrag, TabStrip, TabStripAccessibility,
    TabStripEvent,
};
pub use window::window_options;
