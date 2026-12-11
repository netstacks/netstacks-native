//! What the session forms share: state, fields, options and validation.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use std::ops::RangeInclusive;

use gpui::{App, AppContext, Context, ElementId, Entity, FocusHandle, SharedString, WeakEntity};
use nsn_core::{
    CredentialKind, CredentialProfile, Folder, JumpHost, SavedSession, SessionProtocol,
};
use nsn_term::{CliFlavour, TerminalTheme};

use super::DialogEvent;
use crate::session_settings::group_digits;
use crate::sessions_source::{SourceFailure, SourceReply};
use crate::tokens::Theme;
use crate::widgets::{Button, Checkbox, Field, Modal, PickerOption, TextField};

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

    /// How the dialog ends when the save succeeded. A dialog whose save also
    /// opens a connection (Save and Open Console) overrides this.
    fn success_outcome(&self, note: String) -> DialogEvent {
        DialogEvent::Answered { note: Some(note) }
    }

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
                    dialog.set_outcome(dialog.success_outcome(note));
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
    placeholder: impl Into<SharedString>,
    theme: Theme,
    cx: &mut Context<T>,
) -> Entity<TextField> {
    cx.new(|field_cx| TextField::new(id, label, placeholder, theme, field_cx))
}

/// Lets a widget in a form body mark its dialog as edited, so closing it asks
/// before discarding. The body is built before the dialog's modal exists, so
/// the hook is attached afterwards.
#[derive(Clone, Default)]
pub(crate) struct DirtyHook(Rc<RefCell<Option<WeakEntity<Modal>>>>);

impl DirtyHook {
    /// Point the hook at the dialog's modal.
    pub(crate) fn attach(&self, modal: &Entity<Modal>) {
        *self.0.borrow_mut() = Some(modal.downgrade());
    }

    /// The form was edited: mark the modal and draw it again.
    pub(crate) fn mark(&self, window: &mut gpui::Window, cx: &mut App) {
        let modal = self.0.borrow().as_ref().and_then(WeakEntity::upgrade);
        if let Some(modal) = modal {
            modal.update(cx, |modal, modal_cx| modal.set_dirty(true, modal_cx));
        }
        window.refresh();
    }
}

/// An ordered list of commands to send after connecting: typed into a field,
/// added with Enter, each removed with its own button.
#[derive(Clone)]
pub(crate) struct CommandList {
    id: &'static str,
    input: Entity<TextField>,
    commands: Rc<RefCell<Vec<String>>>,
    hook: DirtyHook,
}

impl CommandList {
    pub(crate) fn new<T: 'static>(
        id: &'static str,
        commands: Vec<String>,
        hook: &DirtyHook,
        theme: Theme,
        cx: &mut Context<T>,
    ) -> Self {
        Self {
            id,
            input: field(
                id,
                "Commands after connecting",
                "Type a command, then Enter to add it",
                theme,
                cx,
            ),
            commands: Rc::new(RefCell::new(commands)),
            hook: hook.clone(),
        }
    }

    /// The field new commands are typed into.
    pub(crate) fn input(&self) -> &Entity<TextField> {
        &self.input
    }

    /// The commands, in the order they are sent.
    pub(crate) fn commands(&self) -> Vec<String> {
        self.commands.borrow().clone()
    }

    /// Enter in the field: add the typed command. Returns whether there was one.
    pub(crate) fn add_typed(&self, cx: &mut App) -> bool {
        let typed = self.input.read(cx).text().trim().to_owned();
        if typed.is_empty() {
            return false;
        }
        self.commands.borrow_mut().push(typed);
        self.input.update(cx, TextField::clear);
        true
    }

    /// The commands as rows, each with the button that removes it.
    pub(crate) fn rows(&self, theme: Theme) -> Vec<Field> {
        let commands = self.commands.borrow();
        commands
            .iter()
            .enumerate()
            .map(|(index, command)| {
                let (list, hook) = (Rc::clone(&self.commands), self.hook.clone());
                Field::row(command.clone()).accessory(
                    Button::new(
                        SharedString::from(format!("{}-remove-{index}", self.id)),
                        "Remove",
                        theme,
                    )
                    .on_click(move |_event, window, cx| {
                        let mut list = list.borrow_mut();
                        if index < list.len() {
                            list.remove(index);
                        }
                        drop(list);
                        hook.mark(window, cx);
                    }),
                )
            })
            .collect()
    }
}

/// A checkbox row whose state the form reads when it submits.
#[derive(Clone)]
pub(crate) struct CheckRow {
    focus: FocusHandle,
    on: Rc<Cell<bool>>,
    id: &'static str,
    label: &'static str,
    hook: DirtyHook,
}

impl CheckRow {
    pub(crate) fn new(id: &'static str, label: &'static str, on: bool, cx: &App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            on: Rc::new(Cell::new(on)),
            id,
            label,
            hook: DirtyHook::default(),
        }
    }

    /// A click on the checkbox marks the dialog edited through `hook`.
    pub(crate) fn with_hook(mut self, hook: &DirtyHook) -> Self {
        self.hook = hook.clone();
        self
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

    /// Set the switch to exactly `on`.
    pub(crate) fn set(&self, on: bool) {
        self.on.set(on);
    }

    /// The checkbox that shows and flips this row's state.
    pub(crate) fn checkbox(&self) -> Checkbox {
        let state = Rc::clone(&self.on);
        let hook = self.hook.clone();
        Checkbox::new(
            self.id,
            self.label,
            state.get(),
            &self.focus,
            move |window, cx| {
                state.set(!state.get());
                hook.mark(window, cx);
            },
        )
    }
}

/// The user name typed in a form, or none when it is blank.
pub(crate) fn parse_user(user: &str) -> Option<String> {
    let user = user.trim();
    (!user.is_empty()).then(|| user.to_owned())
}

/// Authentication choices: the default, then every profile.
pub(crate) fn auth_options(
    profiles: &[CredentialProfile],
    default_label: &str,
) -> Vec<PickerOption> {
    let mut options = vec![PickerOption::new("", default_label)];
    options.extend(profiles.iter().map(|profile| {
        PickerOption::new(
            profile.id.clone(),
            format!("{} ({})", profile.name, kind_label(profile.kind)),
        )
    }));
    options
}

/// The protocols the session dialog offers: SSH and Telnet.
pub(crate) fn protocol_options() -> Vec<PickerOption> {
    vec![
        PickerOption::new("ssh", "SSH"),
        PickerOption::new("telnet", "Telnet"),
    ]
}

/// The protocols plus Serial, once the platform reports a port or a saved
/// serial session exists (`docs/11` M2-T7).
pub(crate) fn protocol_options_with_serial() -> Vec<PickerOption> {
    let mut options = protocol_options();
    options.push(PickerOption::new("serial", "Serial"));
    options
}

/// The transports a console may use to reach a terminal server.
pub(crate) fn console_transport_options() -> Vec<PickerOption> {
    vec![
        PickerOption::new("ssh", "SSH"),
        PickerOption::new("telnet", "Telnet"),
    ]
}

/// Console login choices: none, then every profile.
pub(crate) fn console_auth_options(profiles: &[CredentialProfile]) -> Vec<PickerOption> {
    let mut options = vec![PickerOption::new("", "None (no login prompt)")];
    options.extend(profiles.iter().map(|profile| {
        PickerOption::new(
            profile.id.clone(),
            format!("{} ({})", profile.name, kind_label(profile.kind)),
        )
    }));
    options
}

/// Format a jump host as `user@host:port` (or `host:port` if its profile names no user).
pub(crate) fn jump_host_endpoint(hop: &JumpHost, profiles: &[CredentialProfile]) -> String {
    let user = hop
        .credential_profile_id
        .as_deref()
        .and_then(|id| profiles.iter().find(|profile| profile.id == id))
        .and_then(|profile| profile.username.as_deref())
        .filter(|user| !user.is_empty());
    match user {
        Some(user) => format!("{user}@{}:{}", hop.host, hop.port),
        None => format!("{}:{}", hop.host, hop.port),
    }
}

/// Human-readable name of what a profile's default jump resolves to.
pub(crate) fn profile_jump_label(
    profile: Option<&CredentialProfile>,
    jump_hosts: &[JumpHost],
    sessions: &[SavedSession],
) -> String {
    let Some(profile) = profile else {
        return "direct".to_owned();
    };
    if let Some(id) = profile.jump_host_id.as_deref() {
        return jump_hosts
            .iter()
            .find(|hop| hop.id == id)
            .map_or_else(|| "missing jump host".to_owned(), |hop| hop.name.clone());
    }
    if let Some(id) = profile.jump_session_id.as_deref() {
        return sessions
            .iter()
            .find(|session| session.id == id)
            .map_or_else(
                || "missing session".to_owned(),
                |session| format!("session: {}", session.name),
            );
    }
    "direct".to_owned()
}

/// Picker options for a session's Jump selector:
/// - `""` -> Inherit from profile (`<resolved>`)
/// - `"direct"` -> None (direct)
/// - `"session:<id>"` -> saved SSH sessions (excluding `exclude_session_id`)
/// - `"host:<id>"` -> jump hosts formatted as `name (user@host:port)`
pub(crate) fn session_jump_options(
    profile: Option<&CredentialProfile>,
    jump_hosts: &[JumpHost],
    sessions: &[SavedSession],
    profiles: &[CredentialProfile],
    exclude_session_id: Option<&str>,
) -> Vec<PickerOption> {
    let resolved = profile_jump_label(profile, jump_hosts, sessions);
    let mut options = vec![
        PickerOption::new("", format!("Inherit from profile ({resolved})")),
        PickerOption::new("direct", "None (direct)"),
    ];
    append_jump_choices(
        &mut options,
        jump_hosts,
        sessions,
        profiles,
        exclude_session_id,
    );
    options
}

/// Picker options for a credential profile's Default jump selector:
/// - `""` -> None (direct)
/// - `"session:<id>"` -> saved SSH sessions
/// - `"host:<id>"` -> jump hosts formatted as `name (user@host:port)`
pub(crate) fn profile_jump_options(
    jump_hosts: &[JumpHost],
    sessions: &[SavedSession],
    profiles: &[CredentialProfile],
) -> Vec<PickerOption> {
    let mut options = vec![PickerOption::new("", "None (direct)")];
    append_jump_choices(&mut options, jump_hosts, sessions, profiles, None);
    options
}

fn append_jump_choices(
    options: &mut Vec<PickerOption>,
    jump_hosts: &[JumpHost],
    sessions: &[SavedSession],
    profiles: &[CredentialProfile],
    exclude_session_id: Option<&str>,
) {
    for session in sessions {
        if session.protocol != SessionProtocol::Ssh {
            continue;
        }
        if exclude_session_id.is_some_and(|id| id == session.id) {
            continue;
        }
        let host = session.host.as_deref().unwrap_or("");
        if host.is_empty() {
            continue;
        }
        options.push(PickerOption::new(
            format!("session:{}", session.id),
            format!("Session: {} ({host})", session.name),
        ));
    }
    for hop in jump_hosts {
        let endpoint = jump_host_endpoint(hop, profiles);
        options.push(PickerOption::new(
            format!("host:{}", hop.id),
            format!("{} ({endpoint})", hop.name),
        ));
    }
}

/// Encode a saved session's jump fields into the picker's value string.
pub(crate) fn encode_session_jump(
    jump_host_id: Option<&str>,
    jump_session_id: Option<&str>,
    jump_direct: bool,
) -> String {
    if jump_direct {
        "direct".to_owned()
    } else if let Some(id) = jump_host_id {
        format!("host:{id}")
    } else if let Some(id) = jump_session_id {
        format!("session:{id}")
    } else {
        String::new()
    }
}

/// Decode a session jump picker value into `(jump_host_id, jump_session_id, jump_direct)`.
pub(crate) fn decode_session_jump(value: &str) -> (Option<String>, Option<String>, bool) {
    if value == "direct" {
        (None, None, true)
    } else if let Some(id) = value.strip_prefix("host:") {
        (Some(id.to_owned()), None, false)
    } else if let Some(id) = value.strip_prefix("session:") {
        (None, Some(id.to_owned()), false)
    } else {
        (None, None, false)
    }
}

/// Encode a profile's jump fields into the picker's value string.
pub(crate) fn encode_profile_jump(
    jump_host_id: Option<&str>,
    jump_session_id: Option<&str>,
) -> String {
    if let Some(id) = jump_host_id {
        format!("host:{id}")
    } else if let Some(id) = jump_session_id {
        format!("session:{id}")
    } else {
        String::new()
    }
}

/// Decode a profile jump picker value into `(jump_host_id, jump_session_id)`.
pub(crate) fn decode_profile_jump(value: &str) -> (Option<String>, Option<String>) {
    if let Some(id) = value.strip_prefix("host:") {
        (Some(id.to_owned()), None)
    } else if let Some(id) = value.strip_prefix("session:") {
        (None, Some(id.to_owned()))
    } else {
        (None, None)
    }
}

/// Through-jump-host options for the Jump Host dialog, excluding `exclude` and any
/// jump host whose chain already passes through `exclude`.
pub(crate) fn through_jump_options(
    jump_hosts: &[JumpHost],
    profiles: &[CredentialProfile],
    exclude: Option<&str>,
) -> Vec<PickerOption> {
    let mut options = vec![PickerOption::new("", "None (direct)")];
    for hop in jump_hosts {
        if let Some(excluded) = exclude
            && jump_chains_through(jump_hosts, hop, excluded)
        {
            continue;
        }
        let endpoint = jump_host_endpoint(hop, profiles);
        options.push(PickerOption::new(
            hop.id.clone(),
            format!("{} ({endpoint})", hop.name),
        ));
    }
    options
}

fn jump_chains_through(jump_hosts: &[JumpHost], candidate: &JumpHost, target_id: &str) -> bool {
    let mut current = Some(candidate);
    for _ in 0..=jump_hosts.len() {
        let Some(hop) = current else {
            return false;
        };
        if hop.id == target_id {
            return true;
        }
        current = hop
            .parent_jump_host_id
            .as_deref()
            .and_then(|id| jump_hosts.iter().find(|other| other.id == id));
    }
    false
}

/// Whether a local SSH agent appears reachable on this machine (used to gate
/// the "Forward SSH agent" switch per `docs/11` M2-T5).
#[cfg(unix)]
pub(crate) fn ssh_agent_reachable() -> bool {
    std::env::var_os("SSH_AUTH_SOCK")
        .filter(|value| !value.is_empty())
        .is_some_and(|path| std::path::Path::new(&path).exists())
}

/// Whether a local SSH agent appears reachable on Windows.
#[cfg(windows)]
pub(crate) fn ssh_agent_reachable() -> bool {
    std::env::var_os("SSH_AUTH_SOCK").is_some_and(|value| !value.is_empty())
        || std::path::Path::new(r"\\.\pipe\openssh-ssh-agent").exists()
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

/// A whole number in `range` typed in a form, or none when the field is empty
/// and the value is inherited. `what` names the value in the refusal.
pub(crate) fn parse_inherited(
    text: &str,
    range: &RangeInclusive<i64>,
    what: &str,
) -> Result<Option<i64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<i64>() {
        Ok(number) if range.contains(&number) => Ok(Some(number)),
        _ => Err(format!(
            "{what} is a whole number from {} to {}, or empty to use the default.",
            group_digits(*range.start()),
            group_digits(*range.end())
        )),
    }
}

/// A number typed in a form; the field must not be empty.
pub(crate) fn parse_defined(
    text: &str,
    range: &RangeInclusive<i64>,
    what: &str,
) -> Result<i64, &'static str> {
    let text = text.trim();
    let Ok(number) = text.parse::<i64>() else {
        return Err("Enter a whole number.");
    };
    if range.contains(&number) {
        Ok(number)
    } else {
        let _ = what;
        Err("The value is out of range.")
    }
}

/// A port typed in a form, or none when the field is empty.
pub(crate) fn parse_port(port: &str) -> Result<Option<u16>, &'static str> {
    let port = port.trim();
    if port.is_empty() {
        return Ok(None);
    }
    match port.parse::<u16>() {
        Ok(number) if number > 0 => Ok(Some(number)),
        _ => Err("The port is a number from 1 to 65535."),
    }
}

/// A host that may be left blank: empty is `None`, otherwise it must be a host.
pub(crate) fn parse_optional_host(host: &str) -> Result<Option<String>, &'static str> {
    let host = host.trim();
    if host.is_empty() {
        return Ok(None);
    }
    parse_host(host).map(Some)
}

/// The host typed in a form.
pub(crate) fn parse_host(host: &str) -> Result<String, &'static str> {
    let host = host.trim();
    if host.is_empty() {
        return Err("Enter a host name or address.");
    }
    if host
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err("A host name has no spaces. Check it for a typing slip.");
    }
    Ok(host.to_owned())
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
    fn auth_options_start_with_the_default_and_include_certificates() {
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
            jump_session_id: None,
            certificate_public_key: None,
            settings: nsn_core::ProfileSettings::default(),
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
        assert_eq!(values, ["", "k", "c", "a"]);
        assert_eq!(options[1].label, "k (key from the vault)");
        assert_eq!(options[2].label, "c (certificate)");
    }

    #[test]
    fn an_empty_number_inherits_and_a_typed_one_must_be_in_range() {
        let range = 100..=100_000;
        assert_eq!(parse_inherited("", &range, "Scrollback"), Ok(None));
        assert_eq!(
            parse_inherited(" 100 ", &range, "Scrollback"),
            Ok(Some(100))
        );
        assert_eq!(
            parse_inherited("100000", &range, "Scrollback"),
            Ok(Some(100_000))
        );
        for bad in ["99", "100001", "-1", "many", "1e3"] {
            let error = parse_inherited(bad, &range, "Scrollback").unwrap_err();
            assert_eq!(
                error,
                "Scrollback is a whole number from 100 to 100 000, or empty to use the default."
            );
        }
    }

    #[test]
    fn an_empty_port_is_none_and_a_typed_one_is_1_to_65535() {
        assert_eq!(parse_port(""), Ok(None));
        assert_eq!(parse_port(" 2222 "), Ok(Some(2222)));
        for bad in ["0", "65536", "ssh"] {
            assert!(parse_port(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn users_are_trimmed_and_blank_means_none() {
        assert_eq!(parse_user("  admin "), Some("admin".to_owned()));
        assert_eq!(parse_user("   "), None);
    }
}
