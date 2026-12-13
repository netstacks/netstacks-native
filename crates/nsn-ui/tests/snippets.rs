//! Snippets: the popover lists, searches, filters by host and inserts through
//! the paste path without ever sending Return; the shared dialog creates,
//! edits and deletes; the terminal menu has a Snippets submenu. Fakes only: no
//! threads, PTYs or sockets, so GPUI's scheduler stays deterministic.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};

use gpui::{
    FocusHandle, KeyUpEvent, Keystroke, Modifiers, MouseButton, Role, TestAppContext,
    VisualTestContext,
};
use nsn_backend::{Snippet, SnippetDraft};
use nsn_core::{BackendIdentity, ConnectTarget};
use nsn_ui::sessions_source::{SourceFailure, SourceReply};
use nsn_ui::shell::{ShellView, TabCommand, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, ChromeAction, install_chrome, menu_tree, shortcut};
use nsn_ui::snippets_source::SnippetsSource;
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::views::SnippetsView;
use nsn_ui::widgets::Popover;
use tokio::sync::oneshot;

struct FakeTab {
    commands: Receiver<TabCommand>,
}

#[derive(Default)]
struct FakeTabs {
    tabs: RefCell<Vec<FakeTab>>,
}

impl TabSource for FakeTabs {
    fn open(
        &self,
        _request: TabRequest,
        _events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let (input, commands) = mpsc::channel();
        self.tabs.borrow_mut().push(FakeTab { commands });
        Ok(input)
    }
}

/// Snippets held in memory that answer every call before returning.
#[derive(Default)]
struct FakeSnippets {
    snippets: RefCell<Vec<Snippet>>,
    next: RefCell<u32>,
    failing: RefCell<bool>,
}

fn answered<T>(value: Result<T, SourceFailure>) -> SourceReply<T> {
    let (reply, receiver) = oneshot::channel();
    assert!(reply.send(value).is_ok());
    receiver
}

impl SnippetsSource for FakeSnippets {
    fn list(&self) -> SourceReply<Vec<Snippet>> {
        if *self.failing.borrow() {
            return answered(Err(SourceFailure::other("Snippets: the store is busy")));
        }
        let mut all = self.snippets.borrow().clone();
        all.sort_by_key(|snippet| snippet.name.to_lowercase());
        answered(Ok(all))
    }

    fn save(&self, id: Option<&str>, draft: SnippetDraft) -> SourceReply<()> {
        let mut all = self.snippets.borrow_mut();
        let fresh = |id: String| Snippet {
            id,
            name: draft.name.clone(),
            body: draft.body.clone(),
            folder: draft.folder.clone().filter(|text| !text.trim().is_empty()),
            host_filter: draft
                .host_filter
                .clone()
                .filter(|text| !text.trim().is_empty()),
        };
        if let Some(id) = id {
            if let Some(slot) = all.iter_mut().find(|snippet| snippet.id == id) {
                *slot = fresh(id.to_owned());
            }
        } else {
            *self.next.borrow_mut() += 1;
            let id = format!("new-{}", self.next.borrow());
            all.push(fresh(id));
        }
        answered(Ok(()))
    }

    fn delete(&self, id: &str) -> SourceReply<()> {
        self.snippets
            .borrow_mut()
            .retain(|snippet| snippet.id != id);
        answered(Ok(()))
    }
}

fn snippet(id: &str, name: &str, body: &str) -> Snippet {
    Snippet {
        id: id.to_owned(),
        name: name.to_owned(),
        body: body.to_owned(),
        folder: None,
        host_filter: None,
    }
}

fn in_folder(mut snippet: Snippet, folder: &str) -> Snippet {
    snippet.folder = Some(folder.to_owned());
    snippet
}

fn on_host(mut snippet: Snippet, host: &str) -> Snippet {
    snippet.host_filter = Some(host.to_owned());
    snippet
}

fn theme(skin: Skin) -> Theme {
    tokens(skin, Theme::dark())
}

fn flush(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, app| {
            window.simulate_next_frame(app);
            window.draw(app).clear(app);
        });
    }
    cx.run_until_parked();
}

fn press(key: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).expect("keystroke"),
    });
    flush(cx);
}

fn type_search(text: &str, cx: &mut VisualTestContext) {
    cx.simulate_input(text);
    flush(cx);
}

fn focused_is(handle: &FocusHandle, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| handle.is_focused(window))
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds(selector).expect(selector);
    cx.simulate_mouse_down(bounds.center(), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(bounds.center(), MouseButton::Left, Modifiers::none());
    flush(cx);
}

struct Harness {
    shell: gpui::Entity<ShellView>,
    tabs: Rc<FakeTabs>,
    snippets: Rc<FakeSnippets>,
}

fn harness(
    skin: Skin,
    stored: Vec<Snippet>,
    cx: &mut TestAppContext,
) -> (Harness, &mut VisualTestContext) {
    let tabs = Rc::new(FakeTabs::default());
    let snippets = Rc::new(FakeSnippets {
        snippets: RefCell::new(stored),
        ..FakeSnippets::default()
    });
    let (shell_tabs, shell_snippets) = (tabs.clone(), snippets.clone());
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = ShellView::new(
            skin,
            theme(skin),
            ActionSet::local_shell(skin, false).with_snippets(),
            shell_tabs,
            None,
            window,
            cx,
        );
        shell.set_snippets_source(shell_snippets, window, cx);
        shell
    });
    flush(cx);
    (
        Harness {
            shell,
            tabs,
            snippets,
        },
        cx,
    )
}

impl Harness {
    fn view(&self, cx: &mut VisualTestContext) -> gpui::Entity<SnippetsView> {
        self.shell
            .read_with(cx, |shell, _| shell.snippets_view())
            .expect("the window has snippets")
    }

    fn popover(&self, cx: &mut VisualTestContext) -> gpui::Entity<Popover> {
        let view = self.view(cx);
        view.read_with(cx, |view, _| view.popover())
    }

    fn open(&self, cx: &mut VisualTestContext) {
        self.shell.update_in(cx, |shell, window, cx| {
            shell.perform(ChromeAction::Snippets, window, cx);
        });
        flush(cx);
    }

    fn is_open(&self, cx: &mut VisualTestContext) -> bool {
        let popover = self.popover(cx);
        popover.read_with(cx, |popover, _| popover.is_open())
    }

    /// The names of the rows the list shows now.
    fn rows(&self, cx: &mut VisualTestContext) -> Vec<String> {
        let popover = self.popover(cx);
        popover.read_with(cx, |popover, _| {
            popover
                .items()
                .iter()
                .map(|item| item.label().to_string())
                .collect()
        })
    }

    fn written(&self) -> Vec<Vec<u8>> {
        self.tabs.tabs.borrow()[0]
            .commands
            .try_iter()
            .filter_map(|command| match command {
                TabCommand::Write(bytes) => Some(bytes),
                TabCommand::Resize(_)
                | TabCommand::Signal(_)
                | TabCommand::Break
                | TabCommand::MappedKey(_) => None,
            })
            .collect()
    }

    fn open_ssh_tab(&self, host: &str, cx: &mut VisualTestContext) {
        self.shell.update_in(cx, |shell, window, cx| {
            shell.open_target(
                ConnectTarget::Ssh {
                    backend: BackendIdentity::Local,
                    host: host.to_owned(),
                    port: 22,
                    user: None,
                    credential: None,
                },
                host,
                window,
                cx,
            );
        });
        flush(cx);
    }
}

fn library() -> Vec<Snippet> {
    vec![
        snippet("v", "Version", "show version"),
        snippet("c", "Clock", "show clock"),
    ]
}

#[gpui::test]
fn the_action_opens_the_popover_on_its_search_field_and_toggles(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, library(), cx);
    assert!(!h.is_open(cx), "closed until asked");
    h.open(cx);
    assert!(h.is_open(cx));
    assert_eq!(h.rows(cx), ["Clock", "Version"]);
    let search = h
        .view(cx)
        .read_with(cx, |view, _| view.search_field())
        .read_with(cx, gpui::Focusable::focus_handle);
    assert!(focused_is(&search, cx), "typing searches at once");
    h.open(cx);
    assert!(!h.is_open(cx), "a second press closes it");
}

#[gpui::test]
fn the_header_button_and_the_chord_open_it_too(cx: &mut TestAppContext) {
    let skin = Skin::Gnome;
    let (h, cx) = harness(skin, library(), cx);
    let anchor = h
        .popover(cx)
        .read_with(cx, |popover, _| popover.anchor_focus_handle());
    cx.update(|window, app| window.focus(&anchor, app));
    press("enter", cx);
    assert!(h.is_open(cx), "the header button opens it");
    assert_eq!(h.rows(cx), ["Clock", "Version"], "fetched when it opens");
    press("escape", cx);
    assert!(!h.is_open(cx));

    cx.update(|_, app| {
        install_chrome(
            app,
            skin,
            &ActionSet::local_shell(skin, false).with_snippets(),
        )
        .expect("chrome");
    });
    cx.simulate_keystrokes("ctrl-shift-s");
    flush(cx);
    assert!(h.is_open(cx), "the chord opens it from the terminal");
}

#[gpui::test]
fn the_popover_and_its_controls_have_accessible_names(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, library(), cx);
    let anchor = h
        .popover(cx)
        .read_with(cx, |popover, _| popover.accessibility());
    assert_eq!(anchor.label.as_str(), "Snippets");
    assert_eq!(anchor.role, Role::ListBox);
    h.open(cx);
    assert!(cx.debug_bounds("button: New snippet\u{2026}").is_some());
    assert!(cx.debug_bounds("text-field: Search snippets").is_some());
    let popover = h.popover(cx);
    popover.read_with(cx, |popover, _| {
        assert_eq!(popover.items()[0].label(), "Clock");
        assert_eq!(popover.accessibility().label.as_str(), "Snippets");
    });
}

#[gpui::test]
fn search_matches_names_and_text_ignoring_case(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::Gnome,
        vec![
            snippet("a", "Interfaces", "show ip interface brief"),
            snippet("b", "Clock", "show clock"),
            snippet("c", "BGP summary", "show bgp summary"),
        ],
        cx,
    );
    h.open(cx);
    assert_eq!(h.rows(cx), ["BGP summary", "Clock", "Interfaces"]);
    type_search("CLOCK", cx);
    assert_eq!(h.rows(cx), ["Clock"], "by name");
    assert!(h.is_open(cx), "typing keeps the popover open");
    let search = h
        .view(cx)
        .read_with(cx, |view, _| view.search_field())
        .read_with(cx, gpui::Focusable::focus_handle);
    assert!(focused_is(&search, cx), "and the field keeps the keyboard");
    for _ in 0..5 {
        press("backspace", cx);
    }
    type_search("summary", cx);
    assert_eq!(h.rows(cx), ["BGP summary"], "by text");
    for _ in 0..7 {
        press("backspace", cx);
    }
    type_search("zzz", cx);
    assert_eq!(h.rows(cx).len(), 0);
    assert!(
        h.is_open(cx),
        "no match shows a notice, not a closed popover"
    );
}

#[gpui::test]
fn snippets_are_grouped_by_folder_when_any_has_one(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::Gnome,
        vec![
            in_folder(snippet("a", "Version", "show version"), "Cisco"),
            snippet("b", "Clock", "show clock"),
            in_folder(snippet("c", "Arista ver", "show ver"), "Arista"),
        ],
        cx,
    );
    h.open(cx);
    assert_eq!(h.rows(cx), ["Clock", "Arista ver", "Version"]);
    assert!(cx.debug_bounds("snippets-notice").is_none());
}

#[gpui::test]
fn the_list_follows_the_host_of_the_active_tab(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::Gnome,
        vec![
            snippet("a", "Anywhere", "show clock"),
            on_host(snippet("b", "Core only", "show bgp"), "core-rtr"),
            on_host(snippet("c", "Edge only", "show nat"), "edge-rtr"),
        ],
        cx,
    );
    // The first tab is a local shell: no host, so only unfiltered snippets.
    h.open(cx);
    assert_eq!(h.rows(cx), ["Anywhere"]);
    press("escape", cx);

    h.open_ssh_tab("Core-RTR", cx);
    h.open(cx);
    assert_eq!(h.rows(cx), ["Anywhere", "Core only"]);
    press("escape", cx);

    h.open_ssh_tab("edge-rtr", cx);
    h.open(cx);
    assert_eq!(h.rows(cx), ["Anywhere", "Edge only"]);
}

#[gpui::test]
fn enter_in_the_search_inserts_the_first_match_and_never_sends_return(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, library(), cx);
    h.open(cx);
    type_search("ver", cx);
    press("enter", cx);
    assert!(!h.is_open(cx), "inserting closes the popover");
    assert_eq!(h.written(), vec![b"show version".to_vec()]);
    let terminal = h
        .shell
        .read_with(cx, ShellView::active_terminal)
        .expect("terminal");
    let focus = terminal.read_with(cx, |terminal, cx| {
        gpui::Focusable::focus_handle(terminal, cx)
    });
    assert!(focused_is(&focus, cx), "focus returns to the terminal");
}

#[gpui::test]
fn tab_steps_from_the_search_to_the_rows_and_enter_inserts_the_row(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::MacOs, library(), cx);
    h.open(cx);
    press("tab", cx);
    let popover = h.popover(cx);
    let focused = |cx: &mut VisualTestContext| {
        cx.update(|window, app| popover.read(app).focused_item(window))
    };
    assert_eq!(
        focused(cx),
        Some(0),
        "Tab leaves the field for the first row"
    );
    press("down", cx);
    assert_eq!(focused(cx), Some(1));
    press("up", cx);
    assert_eq!(focused(cx), Some(0));
    press("down", cx);
    press("enter", cx);
    assert_eq!(h.written(), vec![b"show version".to_vec()]);
}

#[gpui::test]
fn a_click_inserts_and_trailing_line_breaks_never_run_the_command(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::Windows11,
        vec![snippet("a", "Run it", "show clock\r\n\n")],
        cx,
    );
    h.open(cx);
    let row = h
        .popover(cx)
        .read_with(cx, |popover, _| popover.items()[0].label().to_string());
    assert_eq!(row, "Run it");
    press("tab", cx);
    press("enter", cx);
    assert_eq!(
        h.written(),
        vec![b"show clock".to_vec()],
        "no Return, no line feed"
    );
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.paste_review())
            .is_none()
    );
}

#[gpui::test]
fn a_multi_line_snippet_opens_paste_review_and_sends_nothing_until_confirmed(
    cx: &mut TestAppContext,
) {
    let (h, cx) = harness(
        Skin::MacOs,
        vec![snippet("a", "Configure", "conf t  \nhostname lab\n")],
        cx,
    );
    h.open(cx);
    press("tab", cx);
    press("enter", cx);
    assert!(!h.is_open(cx));
    assert!(h.written().is_empty(), "nothing is sent before the review");
    let review = h
        .shell
        .read_with(cx, |shell, _| shell.paste_review())
        .expect("the review is open");
    assert_eq!(review.text, "conf t  \nhostname lab");
    assert_eq!(
        review.cleaned(),
        review.text,
        "no presets: the text goes as copied"
    );
    let modal = h.shell.read_with(cx, |shell, _| shell.paste_modal());
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
}

#[gpui::test]
fn an_empty_or_failing_store_opens_with_a_notice_and_no_rows(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Windows11, Vec::new(), cx);
    h.open(cx);
    assert!(h.is_open(cx));
    assert_eq!(h.rows(cx).len(), 0);
    press("escape", cx);

    *h.snippets.failing.borrow_mut() = true;
    h.open(cx);
    assert!(h.is_open(cx), "an error is shown, not swallowed");
    assert_eq!(h.rows(cx).len(), 0);
}

#[gpui::test]
fn new_creates_through_the_dialog_that_warns_about_secrets(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, library(), cx);
    h.open(cx);
    click("button: New snippet\u{2026}", cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.snippet_dialog())
        .expect("the New snippet dialog");
    assert!(!h.is_open(cx), "the popover gives way to the modal");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    let accessibility = modal.read_with(cx, |modal, _| modal.accessibility());
    assert_eq!(accessibility.label.as_str(), "New snippet");
    assert!(
        cx.debug_bounds("text-field: Name").is_some()
            && cx.debug_bounds("text-area: Text").is_some()
            && cx.debug_bounds("text-field: Folder (optional)").is_some()
            && cx
                .debug_bounds("text-field: Only on host (optional)")
                .is_some()
    );
    let name_field = dialog
        .read_with(cx, |dialog, _| dialog.name_field())
        .expect("name");
    assert!(
        focused_is(&name_field.read_with(cx, gpui::Focusable::focus_handle), cx),
        "opens on the first field"
    );
    assert!(
        cx.debug_bounds("modal-body").is_some() && modal.read_with(cx, |modal, _| modal.is_open())
    );

    // A blank name is refused in place.
    dialog.update_in(cx, nsn_ui::dialogs::SnippetDialog::submit);
    flush(cx);
    assert!(dialog.read_with(cx, |dialog, _| dialog.error()).is_some());
    assert_eq!(h.snippets.snippets.borrow().len(), 2);

    let set = |field: Option<gpui::Entity<nsn_ui::widgets::TextField>>,
               text: &str,
               cx: &mut VisualTestContext| {
        field
            .expect("a field")
            .update(cx, |field, cx| field.set_text(text, cx));
    };
    set(
        dialog.read_with(cx, |d, _| d.name_field()),
        "Interfaces",
        cx,
    );
    dialog
        .read_with(cx, |d, _| d.text_field())
        .expect("the text area")
        .update(cx, |area, cx| area.set_text("show ip interface brief", cx));
    set(dialog.read_with(cx, |d, _| d.folder_field()), "Cisco", cx);
    set(dialog.read_with(cx, |d, _| d.host_field()), "core-rtr", cx);
    dialog.update_in(cx, nsn_ui::dialogs::SnippetDialog::submit);
    flush(cx);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.snippet_dialog().is_none()),
        "saving closes the dialog"
    );
    let stored = h.snippets.snippets.borrow().clone();
    let new = stored
        .iter()
        .find(|s| s.name == "Interfaces")
        .expect("saved");
    assert_eq!(new.body, "show ip interface brief");
    assert_eq!(new.folder.as_deref(), Some("Cisco"));
    assert_eq!(new.host_filter.as_deref(), Some("core-rtr"));
    // The list comes back without the host-limited snippet (the tab is local).
    assert!(h.is_open(cx), "the popover returns with the stored list");
    assert_eq!(h.rows(cx), ["Clock", "Version"]);
}

#[gpui::test]
fn e_edits_the_focused_snippet_in_a_text_area_that_keeps_its_line_breaks(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::Gnome,
        vec![snippet("a", "Configure", "conf t\nhostname lab")],
        cx,
    );
    h.open(cx);
    press("tab", cx);
    press("e", cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.snippet_dialog())
        .expect("the Edit snippet dialog");
    let modal = dialog.read_with(cx, |dialog, _| dialog.modal());
    assert_eq!(
        modal
            .read_with(cx, |modal, _| modal.accessibility())
            .label
            .as_str(),
        "Edit snippet"
    );
    let field = |pick: fn(
        &nsn_ui::dialogs::SnippetDialog,
    ) -> Option<gpui::Entity<nsn_ui::widgets::TextField>>,
                 cx: &mut VisualTestContext| {
        dialog
            .read_with(cx, |dialog, _| pick(dialog))
            .expect("field")
    };
    let name = field(nsn_ui::dialogs::SnippetDialog::name_field, cx);
    assert_eq!(name.read_with(cx, |f, _| f.text().to_owned()), "Configure");
    let text = dialog
        .read_with(cx, |dialog, _| dialog.text_field())
        .expect("the text area");
    assert_eq!(
        text.read_with(cx, |f, _| f.text().to_owned()),
        "conf t\nhostname lab",
        "the text area shows every line"
    );
    name.update(cx, |f, cx| f.set_text("Configure lab", cx));
    dialog.update_in(cx, nsn_ui::dialogs::SnippetDialog::submit);
    flush(cx);
    let stored = h.snippets.snippets.borrow()[0].clone();
    assert_eq!(stored.name, "Configure lab");
    assert_eq!(stored.body, "conf t\nhostname lab", "line breaks survive");

    // Changing the text replaces them.
    press("tab", cx);
    press("e", cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.snippet_dialog())
        .expect("open again");
    dialog
        .read_with(cx, |d, _| d.text_field())
        .expect("text")
        .update(cx, |f, cx| f.set_text("conf t", cx));
    dialog.update_in(cx, nsn_ui::dialogs::SnippetDialog::submit);
    flush(cx);
    assert_eq!(h.snippets.snippets.borrow()[0].body, "conf t");
}

#[gpui::test]
fn delete_asks_first_with_cancel_focused_and_then_removes_the_snippet(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, library(), cx);
    h.open(cx);
    press("tab", cx);
    press("delete", cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.snippet_dialog())
        .expect("the confirmation");
    assert_eq!(
        dialog
            .read_with(cx, |d, _| d.snippet().map(|s| s.name.clone()))
            .as_deref(),
        Some("Clock")
    );
    let modal = dialog.read_with(cx, |d, _| d.modal());
    let accessibility = modal.read_with(cx, |m, _| m.accessibility());
    assert_eq!(accessibility.role, Role::AlertDialog);
    assert_eq!(accessibility.label.as_str(), "Delete snippet Clock?");
    let cancel = modal.read_with(cx, |m, _| m.initial_focus_handle());
    assert!(focused_is(&cancel, cx), "Cancel is focused");

    // Enter activates only the focused Cancel.
    press("enter", cx);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.snippet_dialog().is_none())
    );
    assert_eq!(h.snippets.snippets.borrow().len(), 2);

    h.open(cx);
    press("tab", cx);
    press("backspace", cx);
    let dialog = h
        .shell
        .read_with(cx, |shell, _| shell.snippet_dialog())
        .expect("asked again");
    dialog
        .read_with(cx, |d, _| d.modal())
        .update_in(cx, nsn_ui::widgets::Modal::confirm);
    flush(cx);
    let names: Vec<_> = h
        .snippets
        .snippets
        .borrow()
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert_eq!(names, ["Version"]);
    assert!(h.is_open(cx));
    assert_eq!(h.rows(cx), ["Version"]);
}

#[gpui::test]
fn the_terminal_menu_has_a_snippets_submenu_that_inserts(cx: &mut TestAppContext) {
    let (h, cx) = harness(
        Skin::Gnome,
        vec![
            snippet("v", "Version", "show version"),
            on_host(snippet("b", "Core only", "show bgp"), "core-rtr"),
        ],
        cx,
    );
    let right_click = |cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds("terminal-view").expect("the terminal");
        cx.simulate_mouse_down(bounds.center(), MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(bounds.center(), MouseButton::Right, Modifiers::none());
        flush(cx);
    };
    let menu = h.shell.read_with(cx, |shell, _| shell.context_menu());
    right_click(cx);
    let top = menu.read_with(cx, |menu, _| {
        menu.items()
            .iter()
            .map(|item| item.label().map(ToString::to_string))
            .collect::<Vec<_>>()
    });
    assert_eq!(top.last(), Some(&Some("Snippets".to_owned())), "{top:?}");
    let submenu = menu.read_with(cx, |menu, _| {
        menu.items()
            .last()
            .and_then(|item| item.submenu_items())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.label().map(ToString::to_string))
                    .collect::<Vec<_>>()
            })
    });
    assert_eq!(
        submenu.as_deref(),
        Some(&["Version".to_owned(), "Manage Snippets\u{2026}".to_owned()][..]),
        "the host-limited snippet is not offered on a local shell"
    );

    // Choose Snippets (the last row), open it, take Version.
    press("end", cx);
    press("right", cx);
    press("enter", cx);
    assert_eq!(h.written(), vec![b"show version".to_vec()]);
}

#[gpui::test]
fn a_window_without_snippets_ignores_the_action_and_shows_no_control(cx: &mut TestAppContext) {
    let tabs = Rc::new(FakeTabs::default());
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        ShellView::new(
            Skin::Gnome,
            theme(Skin::Gnome),
            ActionSet::local_shell(Skin::Gnome, false),
            tabs,
            None,
            window,
            cx,
        )
    });
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::Snippets, window, cx);
    });
    flush(cx);
    assert!(
        shell
            .read_with(cx, |shell, _| shell.snippets_view())
            .is_none()
    );
    assert!(cx.debug_bounds("button: Snippets").is_none());
}

#[test]
fn the_chord_follows_the_skin_table_and_collides_with_nothing() {
    let chord = |skin| shortcut(ChromeAction::Snippets, skin).expect("a chord");
    assert_eq!(chord(Skin::MacOs).gpui, "cmd-shift-s");
    assert_eq!(chord(Skin::MacOs).display, "⇧⌘S");
    assert_eq!(chord(Skin::Windows11).gpui, "ctrl-shift-s");
    assert_eq!(chord(Skin::Gnome).display, "Ctrl+Shift+S");
    for skin in [Skin::MacOs, Skin::Windows11, Skin::Gnome] {
        let actions = ActionSet::local_shell(skin, true)
            .with_snippets()
            .with_clipboard_history()
            .with_sessions()
            .with_host_keys()
            .with_vault()
            .with_windows();
        let mut chords = BTreeSet::new();
        let menu_control = (skin != Skin::MacOs).then_some(ChromeAction::OpenMenu);
        for action in actions.iter().chain(menu_control) {
            if let Some(chord) = shortcut(action, skin) {
                assert!(chords.insert(chord.gpui), "duplicate {chord:?} on {skin:?}");
            }
        }
    }
}

#[test]
fn the_session_menu_lists_snippets_only_when_the_window_has_them() {
    for skin in [Skin::MacOs, Skin::Windows11, Skin::Gnome] {
        let session = |actions: &ActionSet| {
            menu_tree(actions, skin)
                .into_iter()
                .find(|group| group.name == "Session")
                .map_or_else(Vec::new, |group| group.items)
        };
        let without = ActionSet::local_shell(skin, false);
        assert!(
            session(&without)
                .iter()
                .all(|entry| entry.action != ChromeAction::Snippets)
        );
        let with = without.with_snippets();
        let entry = session(&with)
            .into_iter()
            .find(|entry| entry.action == ChromeAction::Snippets)
            .expect("Session > Snippets…");
        assert_eq!(entry.label.as_str(), "Snippets\u{2026}");
        assert_eq!(entry.accelerator, shortcut(ChromeAction::Snippets, skin));
    }
}

#[gpui::test]
fn the_palette_lists_snippets_and_running_it_opens_the_popover(cx: &mut TestAppContext) {
    let (h, cx) = harness(Skin::Gnome, library(), cx);
    h.shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::CommandPalette, window, cx);
    });
    flush(cx);
    let palette = h
        .shell
        .read_with(cx, |shell, _| shell.palette_dialog())
        .expect("the palette opened");
    palette
        .read_with(cx, |palette, _| palette.search_field())
        .update(cx, |field, cx| field.set_text("snip", cx));
    flush(cx);
    let rows = palette.read_with(cx, nsn_ui::dialogs::PaletteDialog::accessibility);
    let row = rows
        .rows
        .iter()
        .find(|row| row.name.as_str() == "Snippets\u{2026}")
        .expect("the Snippets command");
    assert_eq!(row.shortcut, Some("Ctrl+Shift+S"));
    assert!(row.selected, "it is the best match");

    press("enter", cx);
    assert!(
        h.shell
            .read_with(cx, |shell, _| shell.palette_dialog().is_none()),
        "the palette closed"
    );
    assert!(h.is_open(cx), "and the snippets popover opened");
    assert_eq!(h.rows(cx), ["Clock", "Version"]);
}

#[gpui::test]
fn a_window_without_snippets_offers_no_snippets_command_in_the_palette(cx: &mut TestAppContext) {
    let tabs = Rc::new(FakeTabs::default());
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        ShellView::new(
            Skin::Gnome,
            theme(Skin::Gnome),
            ActionSet::local_shell(Skin::Gnome, false),
            tabs,
            None,
            window,
            cx,
        )
    });
    shell.update_in(cx, |shell, window, cx| {
        shell.perform(ChromeAction::CommandPalette, window, cx);
    });
    flush(cx);
    let palette = shell
        .read_with(cx, |shell, _| shell.palette_dialog())
        .expect("the palette opened");
    palette
        .read_with(cx, |palette, _| palette.search_field())
        .update(cx, |field, cx| field.set_text("snip", cx));
    flush(cx);
    let rows = palette.read_with(cx, nsn_ui::dialogs::PaletteDialog::accessibility);
    assert!(
        rows.rows
            .iter()
            .all(|row| !row.name.as_str().starts_with("Snippets")),
        "{:?}",
        rows.rows
            .iter()
            .map(|row| row.name.clone())
            .collect::<Vec<_>>()
    );
}
