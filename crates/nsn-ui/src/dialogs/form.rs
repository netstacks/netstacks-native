//! What the session forms share: state, fields, options and validation.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{App, AppContext, Context, ElementId, Entity, FocusHandle};
use nsn_core::{CredentialKind, CredentialProfile, Folder};
use nsn_term::{CliFlavour, TerminalTheme};

use super::DialogEvent;
use crate::sessions_source::{SourceFailure, SourceReply};
use crate::tokens::Theme;
use crate::widgets::{Checkbox, Modal, PickerOption, TextField};

/// What a form's body shows besides its fields.
#[derive(Default)]
pub(crate) struct FormState {
    /// The refusal or failure the body shows.
    pub(crate) error: Option<String>,
    /// The label of the field the error is about, shown under that field; none
    /// for a refusal of the whole form, shown first in the body.
    pub(crate) error_field: Option<&'static str>,
    /// Whether the work behind the form is under way.
    pub(crate) busy: bool,
}

impl FormState {
    /// Refuse the whole form with `text`.
    pub(crate) fn refuse(&mut self, text: impl Into<String>) {
        self.error = Some(text.into());
        self.error_field = None;
    }

    /// Refuse the field labelled `label` with `text`.
    pub(crate) fn refuse_field(&mut self, label: &'static str, text: impl Into<String>) {
        self.error = Some(text.into());
        self.error_field = Some(label);
    }

    /// Drop the error. Returns whether there was one.
    pub(crate) fn clear_error(&mut self) -> bool {
        self.error_field = None;
        self.error.take().is_some()
    }

    /// The error of the whole form, when the error is not about one field.
    pub(crate) fn form_error(&self) -> Option<String> {
        self.error.clone().filter(|_| self.error_field.is_none())
    }

    /// The error shown under the field labelled `label`.
    pub(crate) fn field_error(&self, label: &str) -> Option<String> {
        self.error
            .clone()
            .filter(|_| self.error_field == Some(label))
    }
}

pub(crate) type SharedForm = Rc<RefCell<FormState>>;

/// A dialog whose confirm action saves through a [`SourceReply`].
pub(crate) trait Saving: gpui::EventEmitter<DialogEvent> + Sized + 'static {
    /// The state the body shows.
    fn form(&self) -> &SharedForm;
    /// The dialog's modal.
    fn modal_entity(&self) -> &Entity<Modal>;
    /// Remember how the dialog ends, for when its modal closes.
    fn set_outcome(&mut self, outcome: DialogEvent);
    /// Repaint the body.
    fn redraw(&self, cx: &mut Context<Self>);

    /// The save was refused or failed: stay open and say why.
    fn refused(
        &mut self,
        failure: SourceFailure,
        _window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.form().borrow_mut().refuse(failure.text);
        self.redraw(cx);
    }
}

/// Mark `dialog` busy, wait for `reply` and finish the dialog with `note` when it succeeds.
pub(crate) fn await_save<D: Saving, T: Send + 'static>(
    dialog: &mut D,
    reply: SourceReply<T>,
    note: String,
    window: &mut gpui::Window,
    cx: &mut Context<D>,
) {
    {
        let mut form = dialog.form().borrow_mut();
        form.busy = true;
        form.clear_error();
    }
    dialog
        .modal_entity()
        .update(cx, |modal, modal_cx| modal.set_busy(true, modal_cx));
    cx.spawn_in(window, async move |this, cx| {
        let outcome = reply.await;
        let _ = this.update_in(cx, |dialog, window, cx| {
            dialog.form().borrow_mut().busy = false;
            dialog
                .modal_entity()
                .update(cx, |modal, modal_cx| modal.set_busy(false, modal_cx));
            match outcome {
                Ok(Ok(_)) => {
                    dialog.set_outcome(DialogEvent::Answered { note: Some(note) });
                    dialog
                        .modal_entity()
                        .update(cx, |modal, modal_cx| modal.close(window, modal_cx));
                }
                Ok(Err(failure)) => dialog.refused(failure, window, cx),
                Err(_) => dialog.refused(
                    SourceFailure::other("The catalogue did not answer."),
                    window,
                    cx,
                ),
            }
            dialog.redraw(cx);
        });
    })
    .detach();
    dialog.redraw(cx);
}

/// A single-line field with an accessible name.
pub(crate) fn field<T: 'static>(
    id: impl Into<ElementId>,
    label: &'static str,
    placeholder: &'static str,
    theme: Theme,
    cx: &mut Context<T>,
) -> Entity<TextField> {
    cx.new(|field_cx| TextField::new(id, label, placeholder, theme, field_cx))
}

/// A checkbox row whose state the form reads when it submits.
#[derive(Clone)]
pub(crate) struct CheckRow {
    focus: FocusHandle,
    on: Rc<Cell<bool>>,
    id: &'static str,
    label: &'static str,
}

impl CheckRow {
    pub(crate) fn new(id: &'static str, label: &'static str, on: bool, cx: &App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            on: Rc::new(Cell::new(on)),
            id,
            label,
        }
    }

    pub(crate) fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub(crate) fn is_on(&self) -> bool {
        self.on.get()
    }

    pub(crate) fn toggle(&self) {
        self.on.set(!self.on.get());
    }

    /// The checkbox that shows and flips this row's state.
    pub(crate) fn checkbox(&self) -> Checkbox {
        let state = Rc::clone(&self.on);
        Checkbox::new(
            self.id,
            self.label,
            state.get(),
            &self.focus,
            move |_window, _cx| state.set(!state.get()),
        )
    }
}

/// Why a host or port was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EndpointError {
    /// The host is empty or has characters a host name cannot have.
    Host(&'static str),
    /// The port is not a number from 1 to 65535.
    Port(&'static str),
}

impl EndpointError {
    pub(crate) const fn text(self) -> &'static str {
        match self {
            Self::Host(text) | Self::Port(text) => text,
        }
    }
}

/// The host and port a form may connect to. An empty port means 22.
pub(crate) fn parse_endpoint(host: &str, port: &str) -> Result<(String, u16), EndpointError> {
    let host = host.trim();
    if host.is_empty() {
        return Err(EndpointError::Host("Enter a host name or address."));
    }
    if host
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(EndpointError::Host(
            "A host name has no spaces. Check it for a typing slip.",
        ));
    }
    let port = port.trim();
    let number = if port.is_empty() {
        22
    } else {
        match port.parse::<u16>() {
            Ok(number) if number > 0 => number,
            _ => {
                return Err(EndpointError::Port("The port is a number from 1 to 65535."));
            }
        }
    };
    Ok((host.to_owned(), number))
}

/// The user name typed in a form, or none when it is blank.
pub(crate) fn parse_user(user: &str) -> Option<String> {
    let user = user.trim();
    (!user.is_empty()).then(|| user.to_owned())
}

/// Authentication choices: the default, then each profile that can connect.
///
/// A certificate profile is not offered: `nsn-ssh` has no certificate method yet.
pub(crate) fn auth_options(
    profiles: &[CredentialProfile],
    default_label: &str,
) -> Vec<PickerOption> {
    let mut options = vec![PickerOption::new("", default_label)];
    options.extend(
        profiles
            .iter()
            .filter(|profile| profile.kind != CredentialKind::Certificate)
            .map(|profile| {
                PickerOption::new(
                    profile.id.clone(),
                    format!("{} ({})", profile.name, kind_label(profile.kind)),
                )
            }),
    );
    options
}

/// How a profile kind reads in a list.
pub(crate) const fn kind_label(kind: CredentialKind) -> &'static str {
    match kind {
        CredentialKind::Password => "password",
        CredentialKind::Key => "key from the vault",
        CredentialKind::Agent => "SSH agent",
        CredentialKind::Certificate => "certificate",
    }
}

/// The folder path of `folder`, as `Parent / Child`.
pub(crate) fn folder_path(folders: &[Folder], folder: &Folder) -> String {
    let mut names = vec![folder.name.as_str()];
    let mut parent = folder.parent_id.as_deref();
    // A parent loop in bad data ends at the folder count.
    for _ in 0..folders.len() {
        let Some(found) = parent.and_then(|id| folders.iter().find(|candidate| candidate.id == id))
        else {
            break;
        };
        names.push(found.name.as_str());
        parent = found.parent_id.as_deref();
    }
    names.reverse();
    names.join(" / ")
}

/// Whether `candidate` is `ancestor` or lies below it.
fn is_within(folders: &[Folder], candidate: &Folder, ancestor: &str) -> bool {
    let mut current = Some(candidate);
    for _ in 0..=folders.len() {
        let Some(folder) = current else {
            return false;
        };
        if folder.id == ancestor {
            return true;
        }
        current = folder
            .parent_id
            .as_deref()
            .and_then(|id| folders.iter().find(|candidate| candidate.id == id));
    }
    false
}

/// Folder choices by path, with "No folder" first. `exclude` and everything
/// below it are left out, so a folder cannot be moved into itself.
pub(crate) fn folder_options(
    folders: &[Folder],
    exclude: Option<&str>,
    none_label: &str,
) -> Vec<PickerOption> {
    let mut paths = folders
        .iter()
        .filter(|folder| exclude.is_none_or(|id| !is_within(folders, folder, id)))
        .map(|folder| (folder_path(folders, folder), folder.id.clone()))
        .collect::<Vec<_>>();
    paths.sort();
    let mut options = vec![PickerOption::new("", none_label)];
    options.extend(
        paths
            .into_iter()
            .map(|(path, id)| PickerOption::new(id, path)),
    );
    options
}

/// Terminal theme choices: the default, then the built-in themes.
pub(crate) fn theme_options() -> Vec<PickerOption> {
    let mut options = vec![PickerOption::new("", "Default")];
    options.extend(
        TerminalTheme::builtins()
            .into_iter()
            .map(|theme| PickerOption::new(theme.id, theme.name)),
    );
    options
}

/// The CLI flavours a session can declare. Auto, which is none, comes first.
pub(crate) fn flavour_options() -> Vec<PickerOption> {
    CliFlavour::ALL
        .into_iter()
        .map(|flavour| {
            let value = if flavour == CliFlavour::Auto {
                ""
            } else {
                flavour.id()
            };
            PickerOption::new(value, flavour.label())
        })
        .collect()
}

/// A keepalive interval typed in a form: empty means none.
pub(crate) fn parse_keepalive(text: &str) -> Result<Option<u32>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<u32>() {
        Ok(seconds @ 1..=86_400) => Ok(Some(seconds)),
        _ => Err("The keepalive is a number of seconds from 1 to 86400, or empty for none."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: &str, name: &str, parent: Option<&str>) -> Folder {
        Folder {
            id: id.into(),
            name: name.into(),
            parent_id: parent.map(Into::into),
            position: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn endpoints_are_trimmed_and_the_port_defaults_to_22() {
        assert_eq!(
            parse_endpoint(" core-rtr-01 ", ""),
            Ok(("core-rtr-01".to_owned(), 22))
        );
        assert_eq!(
            parse_endpoint("10.0.0.1", "2222"),
            Ok(("10.0.0.1".to_owned(), 2222))
        );
        assert!(matches!(
            parse_endpoint("  ", "22"),
            Err(EndpointError::Host(_))
        ));
        assert!(matches!(
            parse_endpoint("a b", "22"),
            Err(EndpointError::Host(_))
        ));
        for port in ["0", "65536", "-1", "ssh", "22x"] {
            assert!(
                matches!(parse_endpoint("h", port), Err(EndpointError::Port(_))),
                "{port}"
            );
        }
        assert_eq!(parse_endpoint("h", "65535"), Ok(("h".to_owned(), 65535)));
    }

    #[test]
    fn keepalive_is_empty_or_a_sane_number_of_seconds() {
        assert_eq!(parse_keepalive(""), Ok(None));
        assert_eq!(parse_keepalive(" 30 "), Ok(Some(30)));
        for bad in ["0", "86401", "-5", "soon"] {
            assert!(parse_keepalive(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn folder_options_show_paths_and_leave_out_the_edited_subtree() {
        let folders = vec![
            folder("a", "Prod", None),
            folder("b", "Edge", Some("a")),
            folder("c", "Lab", None),
            folder("d", "Deep", Some("b")),
        ];
        let all = folder_options(&folders, None, "No folder");
        let labels = all.iter().map(|o| o.label.as_str()).collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                "No folder",
                "Lab",
                "Prod",
                "Prod / Edge",
                "Prod / Edge / Deep"
            ]
        );
        let without = folder_options(&folders, Some("b"), "Top level");
        let labels = without.iter().map(|o| o.label.as_str()).collect::<Vec<_>>();
        assert_eq!(labels, ["Top level", "Lab", "Prod"]);
    }

    #[test]
    fn a_parent_loop_in_the_data_does_not_hang() {
        let folders = vec![folder("a", "A", Some("b")), folder("b", "B", Some("a"))];
        let options = folder_options(&folders, Some("a"), "None");
        assert_eq!(options.len(), 1);
        assert_ne!(folder_path(&folders, &folders[0]), "");
    }

    #[test]
    fn auth_options_start_with_the_default_and_skip_certificates() {
        let profile = |id: &str, kind| CredentialProfile {
            id: id.into(),
            name: id.into(),
            kind,
            username: None,
            vault_record_id: None,
            snmp_version: None,
            snmp_community_record_id: None,
            auto_commands: None,
            jump_host_id: None,
            created_at: 0,
            updated_at: 0,
        };
        let options = auth_options(
            &[
                profile("k", CredentialKind::Key),
                profile("c", CredentialKind::Certificate),
                profile("a", CredentialKind::Agent),
            ],
            "Ask",
        );
        let values = options.iter().map(|o| o.value.as_str()).collect::<Vec<_>>();
        assert_eq!(values, ["", "k", "a"]);
        assert_eq!(options[1].label, "k (key from the vault)");
    }

    #[test]
    fn users_are_trimmed_and_blank_means_none() {
        assert_eq!(parse_user("  admin "), Some("admin".to_owned()));
        assert_eq!(parse_user("   "), None);
    }
}
