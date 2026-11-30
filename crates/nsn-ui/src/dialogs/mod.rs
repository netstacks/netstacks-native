//! The modals of the connect flow and of the saved sessions: host keys, secret
//! prompts, the vault, Quick connect, the session, folder and profile forms and
//! the delete confirmation.
//!
//! Each dialog is a GPUI entity that owns its [`Modal`](crate::widgets::Modal),
//! its fields and the channel that carries the answer runtime-ward. The shell
//! only opens a dialog and reacts to its [`DialogEvent`]; the focus, Enter and
//! inert-page rules are the modal's (`docs/06` §6).

mod delete;
mod folder;
mod form;
mod host_key;
mod profile;
mod quick_connect;
pub mod randomart;
mod secret;
mod session;
mod unpin;
mod vault;

use gpui::{AnyElement, Div, IntoElement, SharedString, div, prelude::*, px};

pub use delete::{DeleteDialog, DeleteTarget};
pub use folder::FolderDialog;
pub use host_key::HostKeyDialog;
pub use profile::ProfileDialog;
pub use quick_connect::QuickConnectDialog;
pub use secret::SecretDialog;
pub use session::SessionDialog;
pub use unpin::UnpinDialog;
pub use vault::{VaultDialog, VaultDialogKind};

use crate::tokens::Theme;
use crate::widgets::gpui_color;

/// How a dialog ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DialogEvent {
    /// The user answered and the answer was sent or the work succeeded.
    Answered {
        /// A sentence for the status line, when the outcome needs one.
        note: Option<String>,
    },
    /// The user closed the dialog without answering.
    Cancelled,
    /// Quick connect finished: open a tab for this target.
    Connect {
        /// What to open.
        target: nsn_core::ConnectTarget,
        /// The tab's title until the device sets its own.
        title: String,
    },
    /// Saving needs the vault: the dialog stays open while the owner shows the
    /// vault modal, then calls the dialog's `resume`.
    NeedsVault(VaultDialogKind),
}

/// A muted caption above a value.
pub(crate) fn captioned(theme: Theme, caption: &str, value: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(f32::from(theme.spacing.space_1)))
        .child(
            div()
                .text_size(px(f32::from(theme.typography.caption)))
                .text_color(gpui_color(theme.colors.fg.muted))
                .child(SharedString::from(caption.to_owned())),
        )
        .child(value)
}

/// A bordered monospace block, for fingerprints and randomart.
pub(crate) fn mono_block(
    theme: Theme,
    font: &SharedString,
    border: crate::tokens::Color,
    text: impl Into<SharedString>,
) -> AnyElement {
    div()
        .p(px(f32::from(theme.spacing.space_2)))
        .rounded(px(f32::from(theme.radius.control)))
        .border_1()
        .border_color(gpui_color(border))
        .bg(gpui_color(theme.colors.bg.panel_tint))
        .font_family(font.clone())
        .child(text.into())
        .into_any_element()
}
