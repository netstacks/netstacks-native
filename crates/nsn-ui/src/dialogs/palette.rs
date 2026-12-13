//! The command palette (`docs/06` §6, `docs/10` M1.5-T2): a modal with a
//! search field above a list of commands and saved sessions.
//!
//! Down and Tab move to the next row, Up and Shift+Tab to the previous one,
//! Enter runs the row and Escape closes. The keyboard stays in the search
//! field throughout, as in a combo box. The palette lists what it is given
//! ([`crate::palette`]) and ends with [`DialogEvent::Command`] or
//! [`DialogEvent::Connect`]; the shell performs the answer once the modal has
//! gone and the keyboard is back where it was.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    Render, Role, ScrollHandle, SharedString, Subscription, WeakEntity, Window,
};
use nsn_core::{BackendIdentity, ConnectTarget};

use super::DialogEvent;
use crate::palette::{Group, History, Hit, Item, ItemKey, search};
use crate::settings::SettingsTarget;
use crate::tokens::Theme;
use crate::widgets::{
    Form, IconName, ListBox, ListRow, Modal, ModalAccessibility, ModalEvent, ModalSize, TextField,
    TextFieldEvent, Tone,
};

/// The palette's accessible name and title.
const TITLE: &str = "Command palette";

/// What the list says when nothing matches.
const NOTHING: &str = "No matching command or session";

/// One row as the body draws it.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Row {
    label: SharedString,
    detail: Option<SharedString>,
    chord: Option<&'static str>,
    icon: Option<IconName>,
    group: Group,
}

/// What the modal body reads on each frame.
#[derive(Default)]
struct Display {
    rows: Vec<Row>,
    selected: usize,
}

/// How a row appears to assistive technology.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaletteRowAccessibility {
    /// Always [`ListRow::ROLE`].
    pub role: Role,
    /// The row's name: its label.
    pub name: SharedString,
    /// The heading the row sits under.
    pub group: &'static str,
    /// The chord the row shows and announces.
    pub shortcut: Option<&'static str>,
    /// Whether Enter would run the row.
    pub selected: bool,
}

/// What assistive technology sees of the open palette.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaletteAccessibility {
    /// The dialog: its role, name and modality.
    pub dialog: ModalAccessibility,
    /// Always [`ListBox::ROLE`].
    pub list_role: Role,
    /// The list's name.
    pub list_name: &'static str,
    /// The rows, in display order.
    pub rows: Vec<PaletteRowAccessibility>,
}

/// The command palette dialog.
pub struct PaletteDialog {
    modal: Entity<Modal>,
    search: Entity<TextField>,
    items: Vec<Item>,
    connections: Vec<String>,
    display: Rc<RefCell<Display>>,
    shown: Vec<Hit>,
    reveal: Rc<Cell<Option<usize>>>,
    outcome: Option<DialogEvent>,
    _subscriptions: Vec<Subscription>,
}

impl PaletteDialog {
    /// Build the palette over `items`; `connections` are the ids of the saved
    /// sessions the catalogue lists as recent, newest first.
    pub fn new(
        items: Vec<Item>,
        connections: Vec<String>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_field = cx.new(|field_cx| {
            TextField::new(
                "command-palette-search",
                "Search commands and sessions",
                "Search commands and sessions",
                theme,
                field_cx,
            )
            .with_search()
        });
        let display = Rc::new(RefCell::new(Display::default()));
        let reveal = Rc::new(Cell::new(None));
        let scroll = ScrollHandle::new();
        let this = cx.weak_entity();
        let body = Body {
            display: Rc::clone(&display),
            search: search_field.clone(),
            reveal: Rc::clone(&reveal),
            scroll,
            this: this.clone(),
        };
        let key_target = this;
        let modal = cx.new(|modal_cx| {
            Modal::new(
                "command-palette",
                TITLE,
                "Close",
                move |_window, cx| body.render(cx),
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
            .with_description("Run a command or open a saved session")
            .with_focusable(search_field.read(modal_cx).focus_handle(modal_cx))
            .with_key_handler(move |event, window, cx| {
                key_target
                    .update(cx, |palette, cx| palette.on_key(event, window, cx))
                    .unwrap_or(false)
            })
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &modal,
                window,
                |this, _modal, event: &ModalEvent, _window, cx| {
                    this.on_modal_event(*event, cx);
                },
            ),
            cx.subscribe_in(
                &search_field,
                window,
                |this, _field, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Changed => this.requery(window, cx),
                    TextFieldEvent::Submit => this.run_selected(window, cx),
                    TextFieldEvent::SubmitBackward | TextFieldEvent::Cancelled => {}
                },
            ),
        ];
        let mut dialog = Self {
            modal,
            search: search_field,
            items,
            connections,
            display,
            shown: Vec::new(),
            reveal,
            outcome: None,
            _subscriptions: subscriptions,
        };
        dialog.requery(window, cx);
        dialog
    }

    /// Show the palette with the search field focused. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// Start the search with `query`, as if it had been typed.
    pub fn set_query(&self, query: &str, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, search_cx| search.set_text(query, search_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// The search field.
    #[must_use]
    pub fn search_field(&self) -> Entity<TextField> {
        self.search.clone()
    }

    /// The rows shown now, in display order, with the one Enter would run.
    #[must_use]
    pub fn accessibility(&self, cx: &gpui::App) -> PaletteAccessibility {
        let selected = self.display.borrow().selected;
        PaletteAccessibility {
            dialog: self.modal.read(cx).accessibility(),
            list_role: ListBox::ROLE,
            list_name: TITLE,
            rows: self
                .display
                .borrow()
                .rows
                .iter()
                .enumerate()
                .map(|(index, row)| PaletteRowAccessibility {
                    role: ListRow::ROLE,
                    name: row.label.clone(),
                    group: row.group.label(),
                    shortcut: row.chord,
                    selected: index == selected,
                })
                .collect(),
        }
    }

    /// Choose the row at `index`: close the palette and hand the choice to the shell.
    pub fn run(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self
            .shown
            .get(index)
            .and_then(|hit| self.items.get(hit.item))
        else {
            return;
        };
        let key = item.key.clone();
        let label = item.label.to_string();
        History::record(cx, key.clone());
        self.outcome = Some(match key {
            ItemKey::Action(action) => DialogEvent::Command(action),
            ItemKey::Session(id) => DialogEvent::Connect {
                target: ConnectTarget::Saved {
                    backend: BackendIdentity::Local,
                    id,
                },
                title: label,
            },
            ItemKey::SettingsPage(section) => {
                DialogEvent::Settings(SettingsTarget::Section(section))
            }
            ItemKey::Setting(key) => DialogEvent::Settings(SettingsTarget::Setting(key)),
            ItemKey::TrustedHost(endpoint) => {
                DialogEvent::Settings(SettingsTarget::TrustedHost(endpoint))
            }
            ItemKey::Layout(id) => DialogEvent::OpenLayout(id),
            ItemKey::Topology(path) => DialogEvent::OpenTopology(path),
        });
        self.modal
            .update(cx, |modal, modal_cx| modal.close(window, modal_cx));
    }

    fn run_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.display.borrow().selected;
        self.run(selected, window, cx);
    }

    /// Down and Tab move on, Up and Shift+Tab move back, wrapping at the ends.
    fn on_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return false;
        }
        let forward = match (event.keystroke.key.as_str(), modifiers.shift) {
            ("down" | "tab", false) => true,
            ("up", false) | ("tab", true) => false,
            _ => return false,
        };
        self.step(forward, window, cx);
        true
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.shown.len();
        if count == 0 {
            return;
        }
        {
            let mut display = self.display.borrow_mut();
            display.selected = if forward {
                (display.selected + 1) % count
            } else {
                (display.selected + count - 1) % count
            };
            self.reveal.set(Some(display.selected));
        }
        Self::redraw(window, cx);
    }

    /// Search again for what the field holds; the first row is the selected one.
    fn requery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().to_owned();
        self.shown = search(&self.items, &query, &History::used(cx), &self.connections);
        let rows = self
            .shown
            .iter()
            .map(|hit| {
                let item = &self.items[hit.item];
                Row {
                    label: item.label.clone(),
                    detail: item.detail.clone(),
                    chord: item.chord,
                    icon: item.icon,
                    group: hit.group,
                }
            })
            .collect();
        *self.display.borrow_mut() = Display { rows, selected: 0 };
        self.reveal.set(Some(0));
        Self::redraw(window, cx);
    }

    /// Draw again. It never updates the modal, which may be what is calling.
    fn redraw(window: &mut Window, cx: &mut Context<Self>) {
        window.refresh();
        cx.notify();
    }

    fn on_modal_event(&mut self, event: ModalEvent, cx: &mut Context<Self>) {
        match event {
            ModalEvent::Dismissed | ModalEvent::Closed | ModalEvent::Confirmed => {
                cx.emit(self.outcome.take().unwrap_or(DialogEvent::Cancelled));
            }
        }
    }
}

/// What the modal body reads on each frame.
struct Body {
    display: Rc<RefCell<Display>>,
    search: Entity<TextField>,
    reveal: Rc<Cell<Option<usize>>>,
    scroll: ScrollHandle,
    this: WeakEntity<PaletteDialog>,
}

impl Body {
    fn render(&self, _cx: &gpui::App) -> Form {
        let display = self.display.borrow();
        let rows = display.rows.iter().enumerate().map(|(index, row)| {
            let this = self.this.clone();
            ListRow::new(row.label.clone(), move |window, cx| {
                let _ = this.update(cx, |palette, palette_cx| {
                    palette.run(index, window, palette_cx);
                });
            })
            .group(row.group.label())
            .detail(row.detail.clone())
            .accelerator(row.chord)
            .icon(row.icon)
            .selected(index == display.selected)
        });
        let count = match display.rows.len() {
            0 => String::new(),
            1 => "1 result".to_owned(),
            n => format!("{n} results"),
        };
        let form = Form::new().custom(self.search.clone()).list(
            ListBox::new("command-palette-list", TITLE, NOTHING, &self.scroll)
                .rows(rows)
                .reveal(self.reveal.take()),
        );
        if count.is_empty() {
            form
        } else {
            form.status("command-palette-count", Tone::Muted, count)
        }
    }
}

impl EventEmitter<DialogEvent> for PaletteDialog {}

impl Render for PaletteDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}
