//! The **Clipboard history** popover (`docs/06` §7).
//!
//! Lists the history pinned first, then newest first. Enter or a click inserts
//! the chosen entry through the shell's paste path, so Paste review still
//! applies to a multi-line entry. `P` (or the row's button) pins and unpins,
//! Delete or Backspace (or the row's button) removes. Nothing here waits on
//! SQLite: every call goes through a [`ClipSource`] and its reply is awaited on
//! the foreground.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    AppContext, Context, Entity, IntoElement, Render, SharedString, WeakEntity, Window, px, size,
};
use nsn_backend::{ClipCopy, ClipEntry, ClipOrigin};

use crate::clip_source::{ClipReply, ClipSource};
use crate::shell::ShellView;
use crate::tokens::Theme;
use crate::widgets::{ButtonVariant, Form, IconName, Popover, PopoverItem, PopoverKind, Tone};

/// Longest label before an entry is cut with an ellipsis.
const PREVIEW_CHARS: usize = 80;

/// The hint line at the top of the panel.
const HINT: &str = "Enter inserts \u{b7} P pins \u{b7} Delete removes";

/// The popover and the entries it shows.
pub struct ClipHistoryView {
    popover: Entity<Popover>,
    source: Rc<dyn ClipSource>,
    shell: WeakEntity<ShellView>,
    this: WeakEntity<Self>,
    notice: Rc<RefCell<SharedString>>,
    entries: Vec<ClipEntry>,
}

impl ClipHistoryView {
    /// A closed popover over `source`, inserting into `shell`. Its anchor is the
    /// History icon on a button of `anchor_variant`, with the word "History"
    /// beside it when `labelled` (the Windows command row), as the skin's
    /// chrome wants it.
    pub fn new(
        theme: Theme,
        anchor_variant: ButtonVariant,
        labelled: bool,
        source: Rc<dyn ClipSource>,
        shell: WeakEntity<ShellView>,
        cx: &mut Context<Self>,
    ) -> Self {
        let notice = Rc::new(RefCell::new(SharedString::default()));
        let body_notice = Rc::clone(&notice);
        let popover = cx.new(|popover_cx| {
            let popover = Popover::new(
                "clipboard-history",
                "Clipboard history",
                "Clipboard history",
                size(
                    px(f32::from(theme.spacing.space_4 * 28)),
                    px(f32::from(theme.spacing.space_6 * 12)),
                ),
                theme,
                popover_cx,
            )
            .with_kind(PopoverKind::List)
            .with_anchor_icon(IconName::History)
            .with_anchor_variant(anchor_variant)
            .with_body(move |_window, _cx| {
                let notice = body_notice.borrow().clone();
                let form = Form::new().help(HINT);
                if notice.is_empty() {
                    form
                } else {
                    form.status("clipboard-history-notice", Tone::Muted, notice)
                }
            });
            if labelled {
                popover.with_anchor_text("History")
            } else {
                popover
            }
        });
        Self {
            popover,
            source,
            shell,
            this: cx.weak_entity(),
            notice,
            entries: Vec::new(),
        }
    }

    /// The popover entity, for focus and open-state checks.
    #[must_use]
    pub fn popover(&self) -> Entity<Popover> {
        self.popover.clone()
    }

    /// The entries last loaded, in display order.
    #[must_use]
    pub fn entries(&self) -> &[ClipEntry] {
        &self.entries
    }

    /// Hand a copy to the history. Never blocks and never fails the copy.
    pub fn record(&self, copy: ClipCopy) {
        self.source.record(copy);
    }

    /// Close the popover when it is open, otherwise load the history and open it.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popover.read(cx).is_open() {
            self.popover
                .update(cx, |popover, popover_cx| popover.close(window, popover_cx));
        } else {
            self.load(window, cx);
        }
    }

    /// Fetch the history and show it; opens the popover when it is closed.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reply = self.source.list();
        Self::await_entries(reply, window, cx);
    }

    fn await_entries(
        reply: ClipReply<Vec<ClipEntry>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let outcome = settle(reply).await;
            let _ = this.update_in(cx, |view, window, cx| view.show(outcome, window, cx));
        })
        .detach();
    }

    /// Replace the rows with `outcome` and make sure the popover is open.
    fn show(
        &mut self,
        outcome: Result<Vec<ClipEntry>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let notice = match outcome {
            Ok(entries) => {
                self.entries = entries;
                if self.entries.is_empty() {
                    "Nothing copied yet. Text you copy in a terminal appears here."
                } else {
                    ""
                }
                .to_owned()
            }
            Err(message) => {
                self.entries.clear();
                message
            }
        };
        *self.notice.borrow_mut() = SharedString::from(notice);
        let now = now_seconds();
        let items = self
            .entries
            .iter()
            .map(|entry| self.item(entry, now, cx))
            .collect::<Vec<_>>();
        self.popover.update(cx, |popover, popover_cx| {
            popover.set_items(items, window, popover_cx);
            popover.open(window, popover_cx);
        });
        cx.notify();
    }

    fn item(&self, entry: &ClipEntry, now: i64, cx: &Context<Self>) -> PopoverItem {
        let shell = self.shell.clone();
        let content = entry.content.clone();
        let (pin_id, delete_id) = (entry.id.clone(), entry.id.clone());
        let (pin_view, delete_view) = (self.this.clone(), self.this.clone());
        let pinned = entry.pinned;
        PopoverItem::new(preview(&entry.content), cx, move |window, cx| {
            let _ = shell.update(cx, |shell, shell_cx| {
                shell.insert_history_text(content.clone(), window, shell_cx);
            });
        })
        .with_group(if pinned { "Pinned" } else { "Recent" })
        .with_detail(detail(entry, now))
        .with_action(
            if pinned { "Unpin" } else { "Pin" },
            &["p"],
            move |window, cx| {
                let _ = pin_view.update(cx, |view, view_cx| {
                    let reply = view.source.set_pinned(&pin_id, !pinned);
                    Self::reload_after(reply, window, view_cx);
                });
            },
        )
        .with_action("Delete", &["delete", "backspace"], move |window, cx| {
            let _ = delete_view.update(cx, |view, view_cx| {
                let reply = view.source.delete(&delete_id);
                Self::reload_after(reply, window, view_cx);
            });
        })
    }

    /// Wait for a change to finish, then show the history as it now is.
    fn reload_after(change: ClipReply<()>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let outcome = settle(change).await;
            let _ = this.update_in(cx, |view, window, cx| match outcome {
                Ok(()) => view.load(window, cx),
                Err(message) => view.show(Err(message), window, cx),
            });
        })
        .detach();
    }
}

/// A reply that has not arrived is a failure the popover can show.
async fn settle<T>(reply: ClipReply<T>) -> Result<T, String> {
    reply
        .await
        .unwrap_or_else(|_| Err("The clipboard history is not available".to_owned()))
}

impl Render for ClipHistoryView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.popover.clone()
    }
}

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0)
}

/// The row label: the first non-blank line, cut at [`PREVIEW_CHARS`], with the
/// number of further lines.
fn preview(content: &str) -> String {
    let mut lines = content.lines().filter(|line| !line.trim().is_empty());
    let first = lines.next().unwrap_or_default().trim();
    let more = lines.count();
    let mut text: String = first.chars().take(PREVIEW_CHARS).collect();
    if first.chars().count() > PREVIEW_CHARS {
        text.push('\u{2026}');
    }
    match more {
        0 => text,
        1 => format!("{text} (+1 line)"),
        n => format!("{text} (+{n} lines)"),
    }
}

/// The row's second line: where it came from and how long ago.
fn detail(entry: &ClipEntry, now: i64) -> String {
    let how = match entry.origin {
        ClipOrigin::Selection => "copied",
        ClipOrigin::Osc52 => "set by the device",
    };
    let when = age_text(now.saturating_sub(entry.copied_at));
    if entry.tab.is_empty() {
        format!("{how} {when}")
    } else {
        format!("{} \u{b7} {how} {when}", entry.tab)
    }
}

fn age_text(seconds: i64) -> String {
    match seconds {
        ..60 => "just now".to_owned(),
        60..3_600 => format!("{} min ago", seconds / 60),
        3_600..86_400 => format!("{} h ago", seconds / 3_600),
        _ => format!("{} d ago", seconds / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_show_the_first_line_and_count_the_rest() {
        assert_eq!(preview("show version"), "show version");
        assert_eq!(preview("\n  show clock  \n"), "show clock");
        assert_eq!(preview("a\nb"), "a (+1 line)");
        assert_eq!(preview("a\n\nb\nc\n"), "a (+2 lines)");
        let long = "x".repeat(PREVIEW_CHARS + 5);
        assert_eq!(
            preview(&long),
            format!("{}\u{2026}", "x".repeat(PREVIEW_CHARS))
        );
        assert_eq!(preview(""), "");
    }

    #[test]
    fn ages_read_naturally() {
        assert_eq!(age_text(-5), "just now");
        assert_eq!(age_text(59), "just now");
        assert_eq!(age_text(60), "1 min ago");
        assert_eq!(age_text(3_599), "59 min ago");
        assert_eq!(age_text(7_200), "2 h ago");
        assert_eq!(age_text(172_800), "2 d ago");
    }

    #[test]
    fn details_name_the_tab_and_the_origin() {
        let entry = ClipEntry {
            id: "c".into(),
            content: "x".into(),
            origin: ClipOrigin::Osc52,
            tab: "core-rtr".into(),
            copied_at: 1_000,
            pinned: false,
        };
        assert_eq!(
            detail(&entry, 1_130),
            "core-rtr \u{b7} set by the device 2 min ago"
        );
        let bare = ClipEntry {
            tab: String::new(),
            origin: ClipOrigin::Selection,
            ..entry
        };
        assert_eq!(detail(&bare, 1_010), "copied just now");
    }
}
