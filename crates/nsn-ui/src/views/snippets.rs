//! The **Snippets** popover (`docs/06` §7).
//!
//! A search field above the list of snippets that suit the active tab: those
//! with no host filter and those whose filter is the tab's host. Enter or a
//! click inserts the snippet at the prompt through the shell's paste path, so a
//! snippet with line breaks opens Paste review, and nothing here ever sends
//! Return. Edit and Delete are row actions and **New snippet** is a button,
//! all through the shared dialog. Nothing waits on SQLite: every call goes
//! through a [`SnippetsSource`] and its reply is awaited on the foreground.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, Focusable, IntoElement, Render, SharedString, Subscription,
    WeakEntity, Window, px, size,
};
use nsn_backend::Snippet;

use crate::shell::ShellView;
use crate::snippets_source::SnippetsSource;
use crate::tokens::Theme;
use crate::widgets::{
    Button, ButtonVariant, ContextMenuItem, Field, Form, IconName, Popover, PopoverItem,
    PopoverKind, TextField, TextFieldEvent, Tone,
};

/// Longest label of a row's text before it is cut with an ellipsis.
const PREVIEW_CHARS: usize = 80;

/// The hint line under the search field.
const HINT: &str = "Enter inserts \u{b7} E edits \u{b7} Delete removes \u{b7} never sends Return";

/// The group heading of snippets without a folder, when others have one.
const NO_FOLDER: &str = "No folder";

/// The popover and the snippets it shows.
pub struct SnippetsView {
    popover: Entity<Popover>,
    search: Entity<TextField>,
    /// The theme the popover's body draws its button with.
    theme: Rc<Cell<Theme>>,
    source: Rc<dyn SnippetsSource>,
    shell: WeakEntity<ShellView>,
    this: WeakEntity<Self>,
    notice: Rc<RefCell<SharedString>>,
    /// Every snippet last loaded, by name.
    snippets: Vec<Snippet>,
    /// The host of the tab the popover was opened for.
    host: Option<String>,
    _search_subscription: Subscription,
}

impl SnippetsView {
    /// A closed popover over `source`, inserting into `shell`. Its anchor is the
    /// Snippets icon on a button of `anchor_variant`, with the word "Snippets"
    /// beside it when `labelled` (the Windows command row), as the skin's
    /// chrome wants it.
    pub fn new(
        theme: Theme,
        anchor_variant: ButtonVariant,
        labelled: bool,
        source: Rc<dyn SnippetsSource>,
        shell: WeakEntity<ShellView>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let notice = Rc::new(RefCell::new(SharedString::default()));
        let search = cx.new(|field_cx| {
            TextField::new(
                "snippets-search",
                "Search snippets",
                "Search",
                theme,
                field_cx,
            )
            .with_search()
        });
        let shared_theme = Rc::new(Cell::new(theme));
        let (body_notice, body_search, body_this, body_theme) = (
            Rc::clone(&notice),
            search.clone(),
            cx.weak_entity(),
            Rc::clone(&shared_theme),
        );
        let (request_this, request_shell) = (cx.weak_entity(), shell.clone());
        let initial_focus = search.read(cx).focus_handle(cx);
        let popover = cx.new(|popover_cx| {
            let popover = Popover::new(
                "snippets",
                "Snippets",
                "Snippets",
                size(
                    px(f32::from(theme.spacing.space_4 * 28)),
                    px(f32::from(theme.spacing.space_6 * 14)),
                ),
                theme,
                popover_cx,
            )
            .with_kind(PopoverKind::List)
            .with_anchor_icon(IconName::Snippets)
            .with_anchor_variant(anchor_variant)
            .with_initial_focus(initial_focus)
            .with_open_request(move |window, cx| {
                // The anchor decides when the popover opens: the host of the
                // active tab is read first, then the snippets are fetched.
                let host = request_shell
                    .read_with(cx, ShellView::active_snippet_host)
                    .ok()
                    .flatten();
                let _ = request_this.update(cx, |view, view_cx| view.toggle(host, window, view_cx));
            })
            .with_body(move |_window, _cx| {
                let notice = body_notice.borrow().clone();
                let new_this = body_this.clone();
                let form = Form::new()
                    .field(Field::new("Search", body_search.clone()))
                    .help(HINT)
                    .custom(
                        Button::new("snippets-new", "New snippet\u{2026}", body_theme.get())
                            .variant(ButtonVariant::Secondary)
                            .on_click(move |_event, window, cx| {
                                let _ = new_this.update(cx, |view, view_cx| {
                                    view.open_dialog(None, false, window, view_cx);
                                });
                            }),
                    );
                if notice.is_empty() {
                    form
                } else {
                    form.status("snippets-notice", Tone::Muted, notice)
                }
            });
            if labelled {
                popover.with_anchor_text("Snippets")
            } else {
                popover
            }
        });
        let subscription = cx.subscribe_in(
            &search,
            window,
            |this, _field, event: &TextFieldEvent, window, cx| match event {
                TextFieldEvent::Changed => this.refresh(window, cx),
                TextFieldEvent::Submit => this.insert_first(window, cx),
                TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
            },
        );
        Self {
            popover,
            search,
            theme: shared_theme,
            source,
            shell,
            this: cx.weak_entity(),
            notice,
            snippets: Vec::new(),
            host: None,
            _search_subscription: subscription,
        }
    }

    /// Restyle with `theme`, as when the application's theme changes.
    pub fn set_theme(&self, theme: Theme, cx: &mut Context<Self>) {
        self.theme.set(theme);
        self.popover
            .update(cx, |popover, cx| popover.set_theme(theme, cx));
        self.search
            .update(cx, |field, cx| field.set_theme(theme, cx));
    }

    /// The popover entity, for focus and open-state checks.
    #[must_use]
    pub fn popover(&self) -> Entity<Popover> {
        self.popover.clone()
    }

    /// The search field.
    #[must_use]
    pub fn search_field(&self) -> Entity<TextField> {
        self.search.clone()
    }

    /// Every snippet last loaded, by name.
    #[must_use]
    pub fn snippets(&self) -> &[Snippet] {
        &self.snippets
    }

    /// The snippets the list shows now: those that suit the host and match the
    /// search, folders last, by name inside each.
    #[must_use]
    pub fn visible(&self, cx: &gpui::App) -> Vec<Snippet> {
        visible(
            &self.snippets,
            self.host.as_deref(),
            self.search.read(cx).text(),
        )
    }

    /// The snippets offered on a tab of `host`, for the terminal's menu.
    #[must_use]
    pub fn offered(&self, host: Option<&str>) -> Vec<Snippet> {
        visible(&self.snippets, host, "")
    }

    /// The snippets source, for the dialogs.
    #[must_use]
    pub fn source(&self) -> Rc<dyn SnippetsSource> {
        Rc::clone(&self.source)
    }

    /// Close the popover when it is open, otherwise show it for a tab of
    /// `host` with an empty search.
    pub fn toggle(&mut self, host: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.popover.read(cx).is_open() {
            self.popover
                .update(cx, |popover, popover_cx| popover.close(window, popover_cx));
        } else {
            self.host = host;
            self.search
                .update(cx, |search, search_cx| search.set_text("", search_cx));
            self.load(true, window, cx);
        }
    }

    /// Fetch the snippets again, and show the popover when `open` is set.
    pub fn load(&mut self, open: bool, window: &Window, cx: &mut Context<Self>) {
        let reply = self.source.list();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply
                .await
                .unwrap_or_else(|_| {
                    Err(crate::sessions_source::SourceFailure::other(
                        "The snippets are not available",
                    ))
                })
                .map_err(|failure| failure.text);
            let _ = this.update_in(cx, |view, window, cx| view.show(outcome, open, window, cx));
        })
        .detach();
    }

    /// Replace the snippets with `outcome` and show the list.
    fn show(
        &mut self,
        outcome: Result<Vec<Snippet>, String>,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            Ok(snippets) => self.snippets = snippets,
            Err(message) => {
                self.snippets.clear();
                *self.notice.borrow_mut() = SharedString::from(message);
                self.set_items(Vec::new(), open, window, cx);
                return;
            }
        }
        self.refresh_with(open, window, cx);
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_with(false, window, cx);
    }

    /// Rebuild the rows and the line above them from the snippets, the host and
    /// the search.
    fn refresh_with(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_owned();
        let visible = self.visible(cx);
        let notice = if !visible.is_empty() {
            ""
        } else if !query.is_empty() {
            "No snippet matches."
        } else if self.snippets.is_empty() {
            "No snippets yet. Choose New snippet to add one."
        } else {
            "No snippets for this host."
        };
        *self.notice.borrow_mut() = SharedString::from(notice);
        let grouped = visible.iter().any(|snippet| snippet.folder.is_some());
        let items = visible
            .iter()
            .map(|snippet| self.item(snippet, grouped, cx))
            .collect();
        self.set_items(items, open, window, cx);
    }

    fn set_items(
        &mut self,
        items: Vec<PopoverItem>,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popover.update(cx, |popover, popover_cx| {
            popover.set_items(items, window, popover_cx);
            if open {
                popover.open(window, popover_cx);
            }
        });
        cx.notify();
    }

    fn item(&self, snippet: &Snippet, grouped: bool, cx: &Context<Self>) -> PopoverItem {
        let (shell, body) = (self.shell.clone(), snippet.body.clone());
        let (edit_view, edit_snippet) = (self.this.clone(), snippet.clone());
        let (delete_view, delete_snippet) = (self.this.clone(), snippet.clone());
        let mut item = PopoverItem::new(snippet.name.clone(), cx, move |window, cx| {
            let _ = shell.update(cx, |shell, shell_cx| {
                shell.insert_snippet_text(&body, window, shell_cx);
            });
        })
        .with_detail(detail(snippet))
        .with_action("Edit", &["e"], move |window, cx| {
            let _ = edit_view.update(cx, |view, view_cx| {
                view.open_dialog(Some(edit_snippet.clone()), false, window, view_cx);
            });
        })
        .with_action("Delete", &["delete", "backspace"], move |window, cx| {
            let _ = delete_view.update(cx, |view, view_cx| {
                view.open_dialog(Some(delete_snippet.clone()), true, window, view_cx);
            });
        });
        if grouped {
            item = item.with_group(
                snippet
                    .folder
                    .clone()
                    .unwrap_or_else(|| NO_FOLDER.to_owned()),
            );
        }
        item
    }

    /// Ask the shell for the New, Edit or Delete dialog. The popover is
    /// mid-update while its action runs and the modal closes popovers, so the
    /// shell opens it once that update is over.
    fn open_dialog(
        &mut self,
        snippet: Option<Snippet>,
        delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = self.shell.clone();
        let _ = shell.update(cx, |_shell, shell_cx| {
            shell_cx.defer_in(window, move |shell, window, cx| {
                shell.open_snippet_dialog(snippet, delete, window, cx);
            });
        });
    }

    /// Insert the first snippet the list shows and close the popover.
    fn insert_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = self.visible(cx).into_iter().next() else {
            return;
        };
        self.popover
            .update(cx, |popover, popover_cx| popover.close(window, popover_cx));
        let _ = self.shell.update(cx, |shell, shell_cx| {
            shell.insert_snippet_text(&first.body, window, shell_cx);
        });
    }
}

/// The snippets that suit a tab of `host` and match `query` in their name or
/// text, ignoring case: those without a folder first, then folder by folder,
/// each by name.
fn visible(snippets: &[Snippet], host: Option<&str>, query: &str) -> Vec<Snippet> {
    let query = query.trim().to_lowercase();
    let mut found: Vec<Snippet> = snippets
        .iter()
        .filter(|snippet| snippet.applies_to(host))
        .filter(|snippet| {
            query.is_empty()
                || snippet.name.to_lowercase().contains(&query)
                || snippet.body.to_lowercase().contains(&query)
        })
        .cloned()
        .collect();
    found.sort_by_cached_key(|snippet| {
        (
            snippet.folder.as_deref().map(str::to_lowercase),
            snippet.name.to_lowercase(),
        )
    });
    found
}

/// The row's second line: the first line of the text, the number of further
/// lines, and the host the snippet is limited to.
fn detail(snippet: &Snippet) -> String {
    let mut lines = snippet.body.lines().filter(|line| !line.trim().is_empty());
    let first = lines.next().unwrap_or_default().trim();
    let more = lines.count();
    let mut text: String = first.chars().take(PREVIEW_CHARS).collect();
    if first.chars().count() > PREVIEW_CHARS {
        text.push('\u{2026}');
    }
    match more {
        0 => {}
        1 => text.push_str(" (+1 line)"),
        n => text = format!("{text} (+{n} lines)"),
    }
    match &snippet.host_filter {
        Some(host) => format!("{text} \u{b7} only on {host}"),
        None => text,
    }
}

/// The terminal menu's Snippets submenu: one entry per snippet in `offered`,
/// then **Manage Snippets…**. It is disabled while there is nothing to insert
/// into (`can_insert` is false); with no snippets it holds only the manage
/// entry. `insert` runs for the chosen snippet's text and `manage` for the
/// last entry.
pub fn snippet_menu_items(
    offered: &[Snippet],
    can_insert: bool,
    insert: impl Fn(&str, &mut Window, &mut gpui::App) + Clone + 'static,
    manage: impl Fn(&mut Window, &mut gpui::App) + 'static,
) -> Vec<ContextMenuItem> {
    let mut items: Vec<ContextMenuItem> = offered
        .iter()
        .map(|snippet| {
            let (insert, body) = (insert.clone(), snippet.body.clone());
            ContextMenuItem::entry(
                format!("snippet-{}", snippet.id),
                snippet.name.clone(),
                move |window, cx| insert(&body, window, cx),
            )
            .with_enabled(can_insert)
        })
        .collect();
    if !items.is_empty() {
        items.push(ContextMenuItem::separator());
    }
    items.push(ContextMenuItem::entry(
        "snippets-manage",
        "Manage Snippets\u{2026}",
        manage,
    ));
    vec![ContextMenuItem::submenu("snippets-menu", "Snippets", items)]
}

impl Render for SnippetsView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.popover.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(name: &str, body: &str, folder: Option<&str>, host: Option<&str>) -> Snippet {
        Snippet {
            id: name.to_owned(),
            name: name.to_owned(),
            body: body.to_owned(),
            folder: folder.map(str::to_owned),
            host_filter: host.map(str::to_owned),
        }
    }

    fn names(found: &[Snippet]) -> Vec<&str> {
        found.iter().map(|snippet| snippet.name.as_str()).collect()
    }

    #[test]
    fn the_list_is_filtered_by_host_and_search_and_ordered_by_folder_then_name() {
        let all = [
            snippet("Version", "show version", Some("Cisco"), None),
            snippet("Clock", "show clock", None, None),
            snippet("Core only", "show bgp", None, Some("core-rtr")),
            snippet("Arista", "show ver", Some("Arista"), None),
        ];
        assert_eq!(
            names(&visible(&all, Some("core-rtr"), "")),
            ["Clock", "Core only", "Arista", "Version"]
        );
        assert_eq!(
            names(&visible(&all, Some("edge-rtr"), "")),
            ["Clock", "Arista", "Version"]
        );
        assert_eq!(
            names(&visible(&all, None, "")),
            ["Clock", "Arista", "Version"]
        );
        assert_eq!(
            names(&visible(&all, None, "  SHOW VER ")),
            ["Arista", "Version"]
        );
        assert_eq!(names(&visible(&all, None, "clock")), ["Clock"]);
        assert_eq!(visible(&all, None, "nothing").len(), 0);
    }

    #[test]
    fn details_preview_the_text_the_extra_lines_and_the_host() {
        assert_eq!(
            detail(&snippet("a", "show version", None, None)),
            "show version"
        );
        assert_eq!(
            detail(&snippet(
                "a",
                "\n show clock \nshow ntp\n",
                None,
                Some("core-rtr")
            )),
            "show clock (+1 line) \u{b7} only on core-rtr"
        );
        assert_eq!(detail(&snippet("a", "a\nb\nc", None, None)), "a (+2 lines)");
        let long = "x".repeat(PREVIEW_CHARS + 3);
        assert_eq!(
            detail(&snippet("a", &long, None, None)),
            format!("{}\u{2026}", "x".repeat(PREVIEW_CHARS))
        );
    }
}
