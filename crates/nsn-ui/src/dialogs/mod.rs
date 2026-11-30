//! The modals of the connect flow: host keys, secret prompts and the vault.
//!
//! Each dialog is a GPUI entity that owns its [`Modal`](crate::widgets::Modal),
//! its fields and the channel that carries the answer runtime-ward. The shell
//! only opens a dialog and reacts to its [`DialogEvent`]; the focus, Enter and
//! inert-page rules are the modal's (`docs/06` §6).

mod host_key;
pub mod randomart;
mod secret;
mod vault;

use gpui::{AnyElement, Div, IntoElement, SharedString, div, prelude::*, px};

pub use host_key::HostKeyDialog;
pub use secret::SecretDialog;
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
