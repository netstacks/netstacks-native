//! What the status line shows and the menu it has (`docs/11` M2-T14): the
//! General settings turn the bar, the connection state, the active session,
//! the Settings button and the shortcut hints on and off, and a right-click on
//! the line offers Customize Status Bar….

use gpui::{AnyElement, App, Context, IntoElement, Pixels, Point, SharedString, Window, px};

use super::{EditTarget, ShellView};
use crate::settings::keys as setting_keys;
use crate::skin::{ChromeAction, context_items};
use crate::widgets::{
    Button, ButtonVariant, ContextMenuItem, IconName, MenuPlacement, TextRole, text,
};

/// The commands whose shortcuts the status line can show, in order.
const HINTED: [ChromeAction; 4] = [
    ChromeAction::CommandPalette,
    ChromeAction::QuickConnect,
    ChromeAction::Find,
    ChromeAction::NewTab,
];

/// The status line's context menu.
const STATUS_MENU: [ChromeAction; 1] = [ChromeAction::CustomizeStatusBar];

impl ShellView {
    /// What the status line's vault button says, when the window keeps a
    /// vault: the vault's state and, while it is open, when the idle lock
    /// takes it ("Locks in 14 min").
    #[must_use]
    pub fn vault_status(&self, cx: &App) -> Option<(&'static str, Option<String>)> {
        let info = self.vault_info()?;
        let state = if !info.state.exists {
            "No vault yet"
        } else if info.state.unlocked {
            "Vault unlocked"
        } else {
            "Vault locked"
        };
        let locks = info
            .state
            .unlocked
            .then(|| crate::idle::minutes_left(self.current.idle_lock_minutes(), cx))
            .flatten()
            .map(|minutes| format!("Locks in {minutes} min"));
        Some((state, locks))
    }

    /// The vault's padlock in the status line: closed while the vault is
    /// locked or missing, open while it is unlocked. Its tooltip says the
    /// state ([`Self::vault_status`]) and a click does the obvious next thing:
    /// lock, unlock or create.
    pub(super) fn status_vault_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (state, locks) = self.vault_status(cx)?;
        let info = self.vault_info()?;
        let (icon, action, verb) = if !info.state.exists {
            (IconName::Lock, ChromeAction::CreateVault, "create one")
        } else if info.state.unlocked {
            (IconName::Unlock, ChromeAction::LockVault, "click to lock")
        } else {
            (IconName::Lock, ChromeAction::UnlockVault, "click to unlock")
        };
        let name = match locks {
            Some(locks) => format!("{state} \u{b7} {locks} \u{b7} {verb}"),
            None => format!("{state} \u{b7} {verb}"),
        };
        Some(
            Button::icon("status-vault", icon, name, self.theme)
                .variant(ButtonVariant::Quiet)
                .height(px(f32::from(self.theme.size.button.saturating_sub(8))))
                .on_click(cx.listener(move |this, _event, window, cx| {
                    this.perform(action, window, cx);
                }))
                .into_any_element(),
        )
    }

    /// Whether the status line (the bar, or the macOS capsule) is shown.
    #[must_use]
    pub fn status_line_shown(&self) -> bool {
        self.current.flag(setting_keys::STATUS_BAR)
    }

    /// The name of the active session, when the status line shows it.
    pub(super) fn status_session_name(&self, cx: &App) -> Option<SharedString> {
        self.current
            .flag(setting_keys::STATUS_SESSION)
            .then(|| {
                self.tab_strip
                    .read(cx)
                    .active_tab()
                    .map(|tab| tab.title.clone())
            })
            .flatten()
    }

    /// Whether the status line shows the connection state.
    pub(super) fn status_shows_connection(&self) -> bool {
        self.current.flag(setting_keys::STATUS_CONNECTION)
    }

    /// The shortcut hints: each command that has a chord, with its label.
    pub(super) fn status_hints(&self) -> Option<AnyElement> {
        if !self.current.flag(setting_keys::STATUS_SHORTCUTS) {
            return None;
        }
        let hints = HINTED
            .into_iter()
            .filter(|action| self.actions.contains(*action))
            .filter_map(|action| {
                self.menu_state
                    .chord(action, self.skin)
                    .map(|chord| format!("{} {}", chord.display, action.label()))
            })
            .collect::<Vec<_>>();
        (!hints.is_empty())
            .then(|| text(TextRole::Caption, self.theme, hints.join("   ")).into_any_element())
    }

    /// The status line's button for the Settings window.
    pub(super) fn status_settings_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.actions.contains(ChromeAction::Settings)
            && self.current.flag(setting_keys::STATUS_SETTINGS_BUTTON))
        .then(|| {
            Button::icon(
                "status-settings",
                IconName::Settings,
                "Settings",
                self.theme,
            )
            .variant(ButtonVariant::Quiet)
            .height(px(f32::from(self.theme.size.button.saturating_sub(8))))
            .on_click(cx.listener(|this, _event, window, cx| {
                this.perform(ChromeAction::Settings, window, cx);
            }))
            .into_any_element()
        })
    }

    /// Open the status line's menu at `position`.
    pub(super) fn open_status_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.prevent_default();
        let state = self.action_state(EditTarget::Nothing, window, cx);
        let items: Vec<ContextMenuItem> = context_items(&[&STATUS_MENU], &state, self.skin);
        if items.is_empty() {
            return;
        }
        self.context_target = Some(EditTarget::Nothing);
        self.context_menu.update(cx, |menu, cx| {
            menu.open(
                "Status line",
                items,
                MenuPlacement::Pointer(position),
                window,
                cx,
            );
        });
        self.refresh_actions(window, cx);
    }
}
