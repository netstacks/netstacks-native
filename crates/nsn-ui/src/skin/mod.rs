//! Native window chrome, action filtering, tabs, and sidebar trees.

pub mod actions;
pub mod sidebar;
pub mod tabs;
pub mod window;

pub use actions::{
    ActionSet, ChromeAction, KeyChord, MenuEntry, MenuGroup, install_chrome, install_menus,
    menu_tree, shortcut,
};
pub use sidebar::{
    RowMark, Sidebar, SidebarAccessibility, SidebarEvent, SidebarRow, SidebarRowAccessibility,
    SidebarSection,
};
pub use tabs::{
    TabAccessibility, TabConnectionState, TabData, TabStrip, TabStripAccessibility, TabStripEvent,
};
pub use window::window_options;
