//! Mapped keys in the window (`docs/11` M2-T13): the chords the terminal
//! listens for, and what a chord does.
//!
//! A mapped chord types its command and Enter into the focused tab and no
//! other: multi-send does not carry it. A command in the clear goes through
//! the command warning first, as a typed line does, then is written like typed
//! input. A secret command is only named, by [`TabCommand::MappedKey`]; the
//! runtime reads it from the vault, so it never reaches this module. A locked
//! vault cannot be read, so the status line says so and offers Unlock.

use std::rc::Rc;

use gpui::{AppContext, Context, IntoElement, SharedString, Window};
use nsn_core::MappedKey;
use nsn_term::safety::Analysis;

use super::{ActiveDialog, DialogEvent, DialogKind, ShellView, TabCommand};
use crate::dialogs::CommandWarningDialog;
use crate::mapped_keys_source::MappedKeysSource;
use crate::skin::{ChromeAction, mapped_chord_from_text};
use crate::views::MappedChords;
use crate::widgets::{Button, ButtonVariant, IconName};

/// The mapped keys a window knows, and where they are read from.
pub(super) struct MappedKeyState {
    source: Rc<dyn MappedKeysSource>,
    keys: Vec<MappedKey>,
}

/// The Enter a mapped command ends with, as the terminal view encodes it.
const ENTER: u8 = b'\r';

impl ShellView {
    /// Give the window mapped keys: they are read now and again whenever the
    /// settings window changes them.
    ///
    /// Call it once, right after [`ShellView::new`], only when the backend
    /// keeps mapped keys.
    pub fn set_mapped_keys_source(
        &mut self,
        source: Rc<dyn MappedKeysSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mapped = Some(MappedKeyState {
            source,
            keys: Vec::new(),
        });
        self.refresh_actions(window, cx);
        self.reload_mapped_keys(window, cx);
    }

    /// Read the mapped keys again and give the terminals their chords.
    pub(super) fn reload_mapped_keys(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(state) = &self.mapped else {
            return;
        };
        let reply = state.source.list();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(keys)) = reply.await else {
                return;
            };
            let _ = this.update(cx, |shell, cx| {
                if let Some(state) = shell.mapped.as_mut() {
                    state.keys = keys;
                }
                shell.publish_chords(cx);
            });
        })
        .detach();
    }

    /// Hand the chords to every terminal of the application.
    fn publish_chords(&self, cx: &mut Context<Self>) {
        let chords = self.mapped.as_ref().map_or_else(Vec::new, |state| {
            state
                .keys
                .iter()
                .map(|key| (key.chord.clone(), key.id.clone()))
                .collect()
        });
        cx.set_global(MappedChords::new(chords));
    }

    /// The mapped keys as last read, for tests and tools.
    #[must_use]
    pub fn mapped_keys(&self) -> &[MappedKey] {
        self.mapped.as_ref().map_or(&[], |state| &state.keys)
    }

    /// The status line's message about a mapped key that needs the vault.
    #[must_use]
    pub fn mapped_key_hint(&self) -> Option<&str> {
        self.mapped_hint.as_deref()
    }

    /// A mapped chord was pressed in `tab`.
    pub(super) fn fire_mapped_key(
        &mut self,
        tab: u64,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self
            .mapped
            .as_ref()
            .and_then(|state| state.keys.iter().find(|key| key.id == id))
            .cloned()
        else {
            return;
        };
        self.mapped_hint = None;
        match key.command.clone() {
            Some(command) => self.fire_plain_mapped_key(tab, &command, window, cx),
            None => self.fire_secret_mapped_key(tab, &key, cx),
        }
        cx.notify();
    }

    /// Name a secret command to the runtime, or say the vault must be unlocked.
    fn fire_secret_mapped_key(&mut self, tab: u64, key: &MappedKey, cx: &mut Context<Self>) {
        if self.vault_info().is_some_and(|info| !info.state.unlocked) {
            let chord = mapped_chord_from_text(&key.chord, self.skin)
                .map_or_else(|| key.chord.clone(), |chord| chord.display.to_owned());
            self.mapped_hint = Some(SharedString::from(format!(
                "Unlock the vault to use {chord}"
            )));
            return;
        }
        if let Some(pane) = self.tabs.iter().find(|pane| pane.id == tab) {
            let _ = pane.input.send(TabCommand::MappedKey(key.id.clone()));
        }
        cx.notify();
    }

    /// Type a command in the clear, after the command warning when it flags it.
    fn fire_plain_mapped_key(
        &mut self,
        tab: u64,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.mapped_warning(tab, command) {
            Some(analysis) => self.open_mapped_warning(tab, command, &analysis, window, cx),
            None => self.type_mapped(tab, command, cx),
        }
    }

    /// What the command warning finds in `command`, the worst line of it, when
    /// the warning is on and flags one.
    fn mapped_warning(&self, tab: u64, command: &str) -> Option<Analysis> {
        if !self.command_safety_on() {
            return None;
        }
        let check = self.analyser(tab);
        let mut worst: Option<Analysis> = None;
        for found in command.lines().map(&check) {
            if found.flagged() && worst.as_ref().is_none_or(|held| found.level > held.level) {
                worst = Some(found);
            }
        }
        worst
    }

    /// Write `command` and Enter to `tab` alone, as typed input is written.
    fn type_mapped(&mut self, tab: u64, command: &str, cx: &mut Context<Self>) {
        let mut bytes = command.as_bytes().to_vec();
        bytes.push(ENTER);
        self.echo_locally(tab, &bytes, cx);
        self.write_tab(tab, bytes);
    }

    fn open_mapped_warning(
        &mut self,
        tab: u64,
        command: &str,
        analysis: &Analysis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() {
            // Another modal owns the keyboard; the safe answer is to send nothing.
            return;
        }
        let theme = self.theme;
        let opener = self.opener_for(tab, cx);
        let dialog =
            cx.new(|dialog_cx| CommandWarningDialog::new(analysis, theme, window, dialog_cx));
        let subscription = Self::subscribe_dialog(&dialog, window, cx);
        dialog.update(cx, |dialog, dialog_cx| {
            dialog.open(&opener, window, dialog_cx);
        });
        self.dialog = Some(ActiveDialog {
            tab: Some(tab),
            kind: DialogKind::MappedKeyWarning(dialog, command.to_owned()),
            from_sidebar: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// The command warning over a mapped command ended: **Proceed Anyway**
    /// types it; Cancel sends nothing; a safer command chosen from the
    /// alternatives is typed without Enter, for the user to look over.
    pub(super) fn on_mapped_warning_answer(
        &mut self,
        tab: Option<u64>,
        command: &str,
        event: &DialogEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = tab else {
            return;
        };
        match event {
            DialogEvent::Answered { .. } => self.type_mapped(tab, command, cx),
            DialogEvent::Alternative(instead) => {
                self.write_tab(tab, instead.as_bytes().to_vec());
            }
            _ => {}
        }
    }

    /// The status line's **Unlock** button, shown while a mapped key waits for
    /// the vault.
    pub(super) fn status_unlock_button(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        self.mapped_hint.as_ref()?;
        Some(
            Button::icon_label("status-unlock", IconName::Unlock, "Unlock", self.theme)
                .variant(ButtonVariant::Quiet)
                .height(gpui::px(f32::from(
                    self.theme.size.button.saturating_sub(8),
                )))
                .on_click(cx.listener(|this, _event, window, cx| {
                    this.perform(ChromeAction::UnlockVault, window, cx);
                }))
                .into_any_element(),
        )
    }
}
