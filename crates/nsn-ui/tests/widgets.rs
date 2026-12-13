//! Integration tests for modal and popover widgets.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    App, Context, Entity, FocusHandle, KeyUpEvent, Keystroke, Role, TestAppContext,
    VisualTestContext, Window, div, point, prelude::*, px, size,
};
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::widgets::{Form, Modal, ModalEvent, ModalSize, Popover, PopoverItem, PopoverKind};

fn theme() -> Theme {
    tokens(Skin::Gnome, Theme::dark())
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

fn press_enter(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("enter");
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").expect("Enter keystroke"),
    });
    flush(cx);
}

#[derive(Clone, Copy)]
enum ModalFixtureKind {
    Dialog {
        fields: usize,
    },
    Alert {
        fields: usize,
        required: Option<&'static str>,
    },
    AlertAction,
}

fn modal_body(
    fields: Vec<FocusHandle>,
    body_action: Option<FocusHandle>,
    clicks: Rc<Cell<usize>>,
) -> impl Fn(&mut Window, &mut App) -> Form + 'static {
    move |_, _| {
        let mut children = fields
            .iter()
            .enumerate()
            .map(|(index, field)| {
                div()
                    .id(("fixture-field", index))
                    .role(Role::TextInput)
                    .aria_label(format!("Field {}", index + 1))
                    .track_focus(field)
                    .w(px(160.))
                    .h(px(30.))
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        if let Some(action) = &body_action {
            let clicks = clicks.clone();
            children.push(
                div()
                    .id("alert-body-action")
                    .role(Role::Button)
                    .aria_label("Body action")
                    .track_focus(action)
                    .w(px(160.))
                    .h(px(30.))
                    .on_click(move |_event, _window, _cx| {
                        clicks.set(clicks.get() + 1);
                    })
                    .into_any_element(),
            );
        }
        Form::new().custom(div().flex().flex_col().gap(px(4.)).children(children))
    }
}

struct ModalFixture {
    modal: Entity<Modal>,
    popover: Option<Entity<Popover>>,
    opener: FocusHandle,
    fallback: FocusHandle,
    page_action: FocusHandle,
    fields: Vec<FocusHandle>,
    body_action: Option<FocusHandle>,
    show_opener: bool,
    page_clicks: Rc<Cell<usize>>,
}

impl ModalFixture {
    fn new(kind: ModalFixtureKind, cx: &mut Context<Self>) -> Self {
        let field_count = match kind {
            ModalFixtureKind::Dialog { fields } | ModalFixtureKind::Alert { fields, .. } => fields,
            ModalFixtureKind::AlertAction => 1,
        };
        let fields = (0..field_count)
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect::<Vec<_>>();
        let body_action =
            matches!(kind, ModalFixtureKind::AlertAction).then(|| cx.focus_handle().tab_stop(true));
        let page_clicks = Rc::new(Cell::new(0));
        let body = modal_body(fields.clone(), body_action.clone(), page_clicks.clone());
        let opener = cx.focus_handle().tab_stop(true);
        let fallback = cx.focus_handle().tab_stop(true);
        let page_action = cx.focus_handle().tab_stop(true);
        let fallback_for_modal = fallback.clone();
        let fields_for_modal = fields.clone();
        let body_action_for_modal = body_action.clone();
        let modal = cx.new(|modal_cx| {
            let mut modal = match kind {
                ModalFixtureKind::Dialog { .. } => Modal::new(
                    "fixture-modal",
                    "Edit session",
                    "Done",
                    body,
                    theme(),
                    modal_cx,
                )
                .with_size(ModalSize::Small)
                .with_description("Fixture dialog description"),
                ModalFixtureKind::Alert { required, .. } => {
                    let mut alert = Modal::alert(
                        "fixture-modal",
                        "Host key changed",
                        "Cancel",
                        "Trust and connect",
                        body,
                        theme(),
                        modal_cx,
                    );
                    if let Some(required) = required {
                        alert = alert.with_typed_confirmation(
                            required,
                            "Type the text",
                            "text",
                            modal_cx,
                        );
                    }
                    alert
                }
                ModalFixtureKind::AlertAction => Modal::alert(
                    "fixture-modal",
                    "Host key changed",
                    "Cancel",
                    "Trust and connect",
                    body,
                    theme(),
                    modal_cx,
                ),
            };
            for field in fields_for_modal {
                modal = modal.with_focusable(field);
            }
            if let Some(action) = body_action_for_modal {
                modal = modal.with_action(action);
            }
            modal.with_fallback_focus(&fallback_for_modal)
        });
        Self {
            modal,
            popover: None,
            opener,
            fallback,
            page_action,
            fields,
            body_action,
            show_opener: true,
            page_clicks,
        }
    }
}

impl Render for ModalFixture {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clicks = self.page_clicks.clone();
        let page = div()
            .size_full()
            .child(
                div()
                    .id("fallback")
                    .role(Role::Button)
                    .aria_label("Content fallback")
                    .track_focus(&self.fallback)
                    .absolute()
                    .left(px(20.))
                    .top(px(300.))
                    .w(px(140.))
                    .h(px(36.)),
            )
            .child(
                div()
                    .id("page-action")
                    .role(Role::Button)
                    .aria_label("Page action")
                    .track_focus(&self.page_action)
                    .absolute()
                    .left(px(20.))
                    .top(px(20.))
                    .w(px(100.))
                    .h(px(36.))
                    .on_click(move |_event, _window, _cx| {
                        clicks.set(clicks.get() + 1);
                    }),
            )
            .when(self.show_opener, |page| {
                page.child(
                    div()
                        .id("opener")
                        .role(Role::Button)
                        .aria_label("Open modal")
                        .track_focus(&self.opener)
                        .absolute()
                        .left(px(20.))
                        .top(px(80.))
                        .w(px(100.))
                        .h(px(36.)),
                )
            })
            .when_some(self.popover.clone(), |page, popover| {
                page.child(div().absolute().left(px(300.)).top(px(20.)).child(popover))
            });
        let page = self.modal.read(cx).inert_page("fixture-page", "Page", page);
        div().size_full().child(page).child(self.modal.clone())
    }
}

fn modal_fixture(
    kind: ModalFixtureKind,
    cx: &mut TestAppContext,
) -> (Entity<ModalFixture>, &mut VisualTestContext) {
    cx.add_window_view(|_window, cx| ModalFixture::new(kind, cx))
}

fn open_modal(fixture: &Entity<ModalFixture>, cx: &mut VisualTestContext) -> Entity<Modal> {
    let (modal, opener) = fixture.read_with(cx, |fixture, _| {
        (fixture.modal.clone(), fixture.opener.clone())
    });
    modal.update_in(cx, |modal, window, cx| {
        modal.open(&opener, window, cx);
    });
    flush(cx);
    modal
}

fn assert_focused(cx: &mut VisualTestContext, handle: &FocusHandle) {
    cx.update(|window, _app| {
        assert!(handle.is_focused(window));
    });
}

#[gpui::test]
fn modal_initial_focus_uses_first_field_or_dismiss(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 2 }, cx);
    let modal = open_modal(&fixture, cx);
    let first = fixture.read_with(cx, |fixture, _| fixture.fields[0].clone());
    assert_focused(cx, &first);

    modal.update_in(cx, Modal::dismiss);
    flush(cx);
    fixture.update(cx, |fixture, cx| {
        fixture.modal = cx.new(|modal_cx| {
            Modal::new(
                "empty-modal",
                "Empty dialog",
                "Close",
                |_, _| Form::new(),
                theme(),
                modal_cx,
            )
        });
        cx.notify();
    });
    flush(cx);
    let modal = open_modal(&fixture, cx);
    let dismiss = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
    assert_focused(cx, &dismiss);
}

#[gpui::test]
fn modal_tab_and_shift_tab_wrap_without_reaching_page(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 2 }, cx);
    open_modal(&fixture, cx);
    let (first, second, page_action) = fixture.read_with(cx, |fixture, _| {
        (
            fixture.fields[0].clone(),
            fixture.fields[1].clone(),
            fixture.page_action.clone(),
        )
    });
    assert_focused(cx, &first);

    cx.simulate_keystrokes("tab");
    assert_focused(cx, &second);
    cx.simulate_keystrokes("tab");
    cx.update(|window, _| {
        assert!(!first.is_focused(window));
        assert!(!second.is_focused(window));
        assert!(!page_action.is_focused(window));
    });
    cx.simulate_keystrokes("tab");
    assert_focused(cx, &first);
    cx.simulate_keystrokes("shift-tab");
    cx.update(|window, _| {
        assert!(!first.is_focused(window));
        assert!(!second.is_focused(window));
        assert!(!page_action.is_focused(window));
    });
    cx.simulate_keystrokes("shift-tab");
    assert_focused(cx, &second);
    cx.simulate_keystrokes("shift-tab");
    assert_focused(cx, &first);
}

#[gpui::test]
fn modal_scrim_click_is_inert(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 0 }, cx);
    let modal = open_modal(&fixture, cx);
    let initial = modal.read_with(cx, |modal, _| modal.initial_focus_handle());

    cx.simulate_click(point(px(30.), px(30.)), gpui::Modifiers::none());
    flush(cx);

    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
    assert_eq!(
        fixture.read_with(cx, |fixture, _| fixture.page_clicks.get()),
        0
    );
    assert_focused(cx, &initial);
}

#[gpui::test]
fn opening_modal_closes_popover_and_scrim_blocks_its_old_items(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 0 }, cx);
    let selections = Rc::new(Cell::new(0));
    let popover = fixture.update(cx, |fixture, cx| {
        let popover = cx.new(|popover_cx| {
            Popover::new(
                "modal-fixture-popover",
                "Popover anchor",
                "Popover panel",
                size(px(180.), px(100.)),
                theme(),
                popover_cx,
            )
            .with_kind(PopoverKind::List)
            .with_items([PopoverItem::new("Old item", popover_cx, {
                let selections = selections.clone();
                move |_window, _cx| selections.set(selections.get() + 1)
            })])
        });
        fixture.popover = Some(popover.clone());
        cx.notify();
        popover
    });
    flush(cx);
    open_popover(&popover, cx);
    assert!(popover.read_with(cx, |popover, _| popover.is_open()));

    let modal = open_modal(&fixture, cx);
    assert!(!popover.read_with(cx, |popover, _| popover.is_open()));
    let initial = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
    cx.simulate_click(point(px(320.), px(80.)), gpui::Modifiers::none());
    flush(cx);
    assert_eq!(selections.get(), 0);
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
    assert_focused(cx, &initial);
}

#[gpui::test]
fn modal_escape_closes_and_restores_opener(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 1 }, cx);
    let modal = open_modal(&fixture, cx);
    let opener = fixture.read_with(cx, |fixture, _| fixture.opener.clone());

    cx.simulate_keystrokes("escape");
    flush(cx);

    assert!(!modal.read_with(cx, |modal, _| modal.is_open()));
    assert_focused(cx, &opener);
    let accessibility = modal.read_with(cx, |modal, _| modal.accessibility());
    assert!(!accessibility.modal);
    assert!(!accessibility.page_hidden);
}

#[gpui::test]
fn modal_immediate_close_cancels_deferred_initial_focus(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 1 }, cx);
    let (modal, opener) = fixture.read_with(cx, |fixture, _| {
        (fixture.modal.clone(), fixture.opener.clone())
    });
    modal.update_in(cx, |modal, window, cx| {
        modal.open(&opener, window, cx);
    });
    modal.update_in(cx, Modal::dismiss);
    flush(cx);

    assert!(!modal.read_with(cx, |modal, _| modal.is_open()));
    assert_focused(cx, &opener);
}

#[gpui::test]
fn modal_close_restoration_yields_to_newer_focus(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 0 }, cx);
    let modal = open_modal(&fixture, cx);
    let page_action = fixture.read_with(cx, |fixture, _| fixture.page_action.clone());
    modal.update_in(cx, Modal::dismiss);
    cx.update(|window, app| window.focus(&page_action, app));
    flush(cx);

    assert!(!modal.read_with(cx, |modal, _| modal.is_open()));
    assert_focused(cx, &page_action);
}

#[gpui::test]
fn modal_close_uses_content_fallback_when_opener_is_gone(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 0 }, cx);
    let modal = open_modal(&fixture, cx);
    let modal_for_close = modal.clone();
    fixture.update_in(cx, |fixture, window, cx| {
        fixture.show_opener = false;
        cx.notify();
        modal_for_close.update(cx, |modal, cx| modal.dismiss(window, cx));
    });
    flush(cx);

    let fallback = fixture.read_with(cx, |fixture, _| fixture.fallback.clone());
    let opener = fixture.read_with(cx, |fixture, _| fixture.opener.clone());
    cx.update(|window, app| {
        assert!(
            fallback.is_focused(window),
            "focused={:?}, opener_focused={}, opener_rendered={}, fallback_rendered={}",
            window.focused(app),
            opener.is_focused(window),
            opener.is_rendered(window),
            fallback.is_rendered(window),
        );
    });
    assert!(!modal.read_with(cx, |modal, _| modal.is_open()));
}

#[gpui::test]
fn dirty_dismiss_and_escape_require_discard_confirmation(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 1 }, cx);
    let modal = open_modal(&fixture, cx);
    let first = fixture.read_with(cx, |fixture, _| fixture.fields[0].clone());
    modal.update(cx, |modal, cx| modal.set_dirty(true, cx));

    modal.update_in(cx, Modal::dismiss);
    flush(cx);
    assert!(modal.read_with(cx, |modal, _| modal.discard_pending()));
    let keep_editing = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
    assert_focused(cx, &keep_editing);
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.accessibility().role),
        Role::AlertDialog
    );

    press_enter(cx);
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
    assert!(!modal.read_with(cx, |modal, _| modal.discard_pending()));
    assert_focused(cx, &first);

    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(modal.read_with(cx, |modal, _| modal.discard_pending()));
    assert_focused(cx, &keep_editing);
    press_enter(cx);
    assert_focused(cx, &first);
}

#[gpui::test]
fn dirty_alert_keep_editing_and_discard_work_with_enter(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(
        ModalFixtureKind::Alert {
            fields: 1,
            required: None,
        },
        cx,
    );
    let modal = open_modal(&fixture, cx);
    modal.update(cx, |modal, cx| modal.set_dirty(true, cx));

    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(modal.read_with(cx, |modal, _| modal.discard_pending()));
    let keep_editing = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
    assert_focused(cx, &keep_editing);
    press_enter(cx);
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
    assert!(!modal.read_with(cx, |modal, _| modal.discard_pending()));

    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(modal.read_with(cx, |modal, _| modal.discard_pending()));
    cx.simulate_keystrokes("tab");
    press_enter(cx);
    assert!(!modal.read_with(cx, |modal, _| modal.is_open()));
}

#[gpui::test]
fn busy_modal_blocks_escape_and_dismiss(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 1 }, cx);
    let modal = open_modal(&fixture, cx);
    modal.update(cx, |modal, cx| {
        modal.set_dirty(true, cx);
        modal.set_busy(true, cx);
    });
    flush(cx);

    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
    assert!(modal.read_with(cx, |modal, _| modal.is_busy()));
    assert!(!modal.read_with(cx, |modal, _| modal.discard_pending()));

    modal.update_in(cx, Modal::dismiss);
    flush(cx);
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
}

#[gpui::test]
fn alert_opens_on_cancel_and_enter_cancels(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(
        ModalFixtureKind::Alert {
            fields: 1,
            required: None,
        },
        cx,
    );
    let events = Rc::new(RefCell::new(Vec::new()));
    let modal = fixture.read_with(cx, |fixture, _| fixture.modal.clone());
    let _subscription = cx.cx.update(|app| {
        app.subscribe(&modal, {
            let events = events.clone();
            move |_modal, event: &ModalEvent, _cx| events.borrow_mut().push(*event)
        })
    });
    let modal = open_modal(&fixture, cx);
    let cancel = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
    assert_focused(cx, &cancel);
    let field = fixture.read_with(cx, |fixture, _| fixture.fields[0].clone());
    cx.update(|window, _| assert!(!field.is_focused(window)));

    press_enter(cx);

    assert!(!modal.read_with(cx, |modal, _| modal.is_open()));
    assert_eq!(*events.borrow(), [ModalEvent::Dismissed]);
}

#[gpui::test]
fn alert_enter_on_non_button_does_nothing_and_only_focused_confirm_confirms(
    cx: &mut TestAppContext,
) {
    let (fixture, cx) = modal_fixture(
        ModalFixtureKind::Alert {
            fields: 1,
            required: None,
        },
        cx,
    );
    let events = Rc::new(RefCell::new(Vec::new()));
    let modal = fixture.read_with(cx, |fixture, _| fixture.modal.clone());
    let _subscription = cx.cx.update(|app| {
        app.subscribe(&modal, {
            let events = events.clone();
            move |_modal, event: &ModalEvent, _cx| events.borrow_mut().push(*event)
        })
    });
    let modal = open_modal(&fixture, cx);
    let field = fixture.read_with(cx, |fixture, _| fixture.fields[0].clone());
    cx.update(|window, app| window.focus(&field, app));
    press_enter(cx);
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
    assert!(events.borrow().is_empty());

    let confirm = modal.read_with(cx, |modal, _| {
        modal.confirm_focus_handle().expect("alert confirm")
    });
    cx.update(|window, app| window.focus(&confirm, app));
    press_enter(cx);

    assert!(!modal.read_with(cx, |modal, _| modal.is_open()));
    assert_eq!(*events.borrow(), [ModalEvent::Confirmed]);
}

#[gpui::test]
fn alert_enter_activates_explicit_body_action_without_confirming(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::AlertAction, cx);
    let modal = open_modal(&fixture, cx);
    let action = fixture.read_with(cx, |fixture, _| {
        fixture.body_action.clone().expect("body action")
    });
    cx.update(|window, app| window.focus(&action, app));
    press_enter(cx);

    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
    assert_eq!(
        fixture.read_with(cx, |fixture, _| fixture.page_clicks.get()),
        1
    );
}

#[gpui::test]
fn alert_typed_confirmation_gates_focus_and_enter(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(
        ModalFixtureKind::Alert {
            fields: 1,
            required: Some("SHA2"),
        },
        cx,
    );
    let events = Rc::new(RefCell::new(Vec::new()));
    let modal = fixture.read_with(cx, |fixture, _| fixture.modal.clone());
    let _subscription = cx.cx.update(|app| {
        app.subscribe(&modal, {
            let events = events.clone();
            move |_modal, event: &ModalEvent, _cx| events.borrow_mut().push(*event)
        })
    });
    let modal = open_modal(&fixture, cx);
    let confirm = modal.read_with(cx, |modal, _| {
        modal.confirm_focus_handle().expect("alert confirm")
    });
    let typed = modal
        .read_with(cx, |modal, _| modal.typed_field())
        .expect("the alert draws its typed field");
    let typed_focus = typed.read_with(cx, gpui::Focusable::focus_handle);
    assert_ne!(
        modal.read_with(cx, |modal, _| modal.initial_focus_handle()),
        typed_focus,
        "the alert opens on Cancel, not on the typed field"
    );
    assert!(!modal.read_with(cx, |modal, _| modal.confirm_enabled()));

    cx.update(|window, app| window.focus(&confirm, app));
    press_enter(cx);
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
    assert!(events.borrow().is_empty());

    modal.update(cx, |modal, cx| modal.set_confirmation_text("sha2", cx));
    assert!(!modal.read_with(cx, |modal, _| modal.confirm_enabled()));
    modal.update(cx, |modal, cx| modal.set_confirmation_text("SHA2", cx));
    flush(cx);
    assert!(modal.read_with(cx, |modal, _| modal.confirm_enabled()));
    cx.update(|window, app| window.focus(&typed_focus, app));
    press_enter(cx);
    assert!(
        events.borrow().is_empty(),
        "Enter in the typed field never confirms, even once it matches"
    );
    cx.update(|window, app| window.focus(&confirm, app));
    press_enter(cx);
    assert_eq!(*events.borrow(), [ModalEvent::Confirmed]);
}

#[gpui::test]
fn modal_accessibility_projects_role_name_modal_and_page_hidden(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 0 }, cx);
    let modal = open_modal(&fixture, cx);
    let accessibility = modal.read_with(cx, |modal, _| modal.accessibility());
    assert_eq!(accessibility.role, Role::Dialog);
    assert_eq!(accessibility.label.as_str(), "Edit session");
    assert!(accessibility.modal);
    assert!(accessibility.page_hidden);
}

struct PopoverFixture {
    first: Entity<Popover>,
    second: Option<Entity<Popover>>,
    initial_field: Option<FocusHandle>,
    outside: FocusHandle,
    outside_clicks: Rc<Cell<usize>>,
    selections: Rc<RefCell<Vec<usize>>>,
    selection_focus: Rc<RefCell<Option<FocusHandle>>>,
}

impl PopoverFixture {
    fn new(
        kind: PopoverKind,
        item_count: usize,
        with_field: bool,
        field_is_initial: bool,
        with_second: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let selections = Rc::new(RefCell::new(Vec::new()));
        let selection_focus = Rc::new(RefCell::new(None));
        let items = (0..item_count)
            .map(|index| {
                PopoverItem::new(format!("Item {}", index + 1), cx, {
                    let selections = selections.clone();
                    let selection_focus = selection_focus.clone();
                    move |window, cx| {
                        selections.borrow_mut().push(index);
                        let target = selection_focus.borrow().clone();
                        if let Some(target) = target {
                            window.focus(&target, cx);
                        }
                    }
                })
            })
            .collect::<Vec<_>>();
        let initial_field = with_field.then(|| cx.focus_handle().tab_stop(true));
        let field_for_body = initial_field.clone();
        let first = cx.new(|popover_cx| {
            let mut popover = Popover::new(
                "first-popover",
                "First anchor",
                "First panel",
                size(px(220.), px(140.)),
                theme(),
                popover_cx,
            )
            .with_kind(kind)
            .with_items(items);
            if let Some(field) = field_for_body {
                if field_is_initial {
                    popover = popover.with_initial_focus(field.clone());
                }
                popover = popover.with_body(move |_, _| {
                    Form::new().custom(
                        div()
                            .id("popover-field")
                            .role(Role::TextInput)
                            .aria_label("Popover field")
                            .track_focus(&field)
                            .w_full()
                            .h(px(30.)),
                    )
                });
            }
            popover
        });
        let second = with_second.then(|| {
            let second_items = (0..2)
                .map(|index| PopoverItem::new(format!("Second {index}"), cx, |_, _| {}))
                .collect::<Vec<_>>();
            cx.new(|popover_cx| {
                Popover::new(
                    "second-popover",
                    "Second anchor",
                    "Second panel",
                    size(px(220.), px(140.)),
                    theme(),
                    popover_cx,
                )
                .with_kind(PopoverKind::List)
                .with_items(second_items)
            })
        });
        Self {
            first,
            second,
            initial_field,
            outside: cx.focus_handle().tab_stop(true),
            outside_clicks: Rc::new(Cell::new(0)),
            selections,
            selection_focus,
        }
    }
}

impl Render for PopoverFixture {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let clicks = self.outside_clicks.clone();
        div()
            .size_full()
            .child(
                div()
                    .absolute()
                    .left(px(20.))
                    .top(px(20.))
                    .child(self.first.clone()),
            )
            .when_some(self.second.clone(), |root, second| {
                root.child(div().absolute().left(px(300.)).top(px(20.)).child(second))
            })
            .child(
                div()
                    .id("outside-popover")
                    .role(Role::Button)
                    .aria_label("Outside popover")
                    .track_focus(&self.outside)
                    .absolute()
                    .left(px(400.))
                    .top(px(300.))
                    .w(px(100.))
                    .h(px(40.))
                    .on_click(move |_event, _window, _cx| {
                        clicks.set(clicks.get() + 1);
                    }),
            )
    }
}

fn popover_fixture(
    kind: PopoverKind,
    item_count: usize,
    with_field: bool,
    with_second: bool,
    cx: &mut TestAppContext,
) -> (Entity<PopoverFixture>, &mut VisualTestContext) {
    cx.add_window_view(|_, cx| {
        PopoverFixture::new(kind, item_count, with_field, true, with_second, cx)
    })
}

fn popover_field_without_initial_fixture(
    cx: &mut TestAppContext,
) -> (Entity<PopoverFixture>, &mut VisualTestContext) {
    cx.add_window_view(|_, cx| PopoverFixture::new(PopoverKind::List, 3, true, false, false, cx))
}

fn open_popover(popover: &Entity<Popover>, cx: &mut VisualTestContext) {
    popover.update_in(cx, Popover::open);
    flush(cx);
}

fn focused_item(popover: &Entity<Popover>, cx: &mut VisualTestContext) -> Option<usize> {
    cx.update(|window, app| popover.read(app).focused_item(window))
}

#[gpui::test]
fn popover_initial_focus_uses_field_else_first_item(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_fixture(PopoverKind::List, 3, false, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    open_popover(&popover, cx);
    assert_eq!(focused_item(&popover, cx), Some(0));

    let (fixture, cx) = popover_fixture(PopoverKind::List, 3, true, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    open_popover(&popover, cx);
    let field = fixture.read_with(cx, |fixture, _| {
        fixture.initial_field.clone().expect("field")
    });
    assert_focused(cx, &field);
    assert_eq!(focused_item(&popover, cx), None);
    for key in ["home", "end", "down", "up"] {
        cx.simulate_keystrokes(key);
        assert_focused(cx, &field);
        assert_eq!(focused_item(&popover, cx), None, "after {key}");
    }
}

#[gpui::test]
fn popover_body_field_keeps_edit_keys_without_initial_registration(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_field_without_initial_fixture(cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    open_popover(&popover, cx);
    assert_eq!(focused_item(&popover, cx), Some(0));
    let field = fixture.read_with(cx, |fixture, _| {
        fixture.initial_field.clone().expect("body field")
    });
    cx.update(|window, app| window.focus(&field, app));

    for key in ["home", "end", "down", "up"] {
        cx.simulate_keystrokes(key);
        assert_focused(cx, &field);
        assert_eq!(focused_item(&popover, cx), None, "after {key}");
    }
}

#[gpui::test]
fn popover_arrow_home_end_move_item_focus(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_fixture(PopoverKind::List, 3, false, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    open_popover(&popover, cx);

    for (key, expected) in [
        ("down", Some(1)),
        ("end", Some(2)),
        ("down", Some(2)),
        ("home", Some(0)),
        ("up", Some(0)),
        ("down", Some(1)),
    ] {
        cx.simulate_keystrokes(key);
        assert_eq!(focused_item(&popover, cx), expected, "after {key}");
    }
}

#[gpui::test]
fn popover_item_keyboard_selection_closes_and_calls_back(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_fixture(PopoverKind::List, 2, false, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    let outside = fixture.read_with(cx, |fixture, _| fixture.outside.clone());
    fixture.read_with(cx, |fixture, _| {
        fixture.selection_focus.replace(Some(outside.clone()));
    });
    open_popover(&popover, cx);
    cx.simulate_keystrokes("down");
    press_enter(cx);

    assert!(!popover.read_with(cx, |popover, _| popover.is_open()));
    assert_focused(cx, &outside);
    let selections = fixture.read_with(cx, |fixture, _| fixture.selections.clone());
    assert_eq!(*selections.borrow(), [1]);
}

#[gpui::test]
fn popover_escape_returns_focus_to_anchor(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_fixture(PopoverKind::List, 3, false, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    open_popover(&popover, cx);
    let anchor = popover.read_with(cx, |popover, _| popover.anchor_focus_handle());

    cx.simulate_keystrokes("escape");
    flush(cx);

    assert!(!popover.read_with(cx, |popover, _| popover.is_open()));
    assert_focused(cx, &anchor);
    assert!(!popover.read_with(cx, |popover, _| popover.accessibility().expanded));
}

#[gpui::test]
fn popover_immediate_close_cancels_deferred_item_focus(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_fixture(PopoverKind::List, 2, false, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    let anchor = popover.read_with(cx, |popover, _| popover.anchor_focus_handle());
    popover.update_in(cx, Popover::open);
    popover.update_in(cx, Popover::close);
    flush(cx);

    assert!(!popover.read_with(cx, |popover, _| popover.is_open()));
    assert_focused(cx, &anchor);
}

#[gpui::test]
fn popover_close_restoration_yields_to_newer_focus(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_fixture(PopoverKind::List, 2, false, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    let outside = fixture.read_with(cx, |fixture, _| fixture.outside.clone());
    open_popover(&popover, cx);
    popover.update_in(cx, Popover::close);
    cx.update(|window, app| window.focus(&outside, app));
    flush(cx);

    assert!(!popover.read_with(cx, |popover, _| popover.is_open()));
    assert_focused(cx, &outside);
}

#[gpui::test]
fn menu_popover_tab_closes(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_fixture(PopoverKind::Menu, 3, false, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    open_popover(&popover, cx);
    let anchor = popover.read_with(cx, |popover, _| popover.anchor_focus_handle());

    cx.simulate_keystrokes("tab");
    flush(cx);

    assert!(!popover.read_with(cx, |popover, _| popover.is_open()));
    assert_focused(cx, &anchor);
}

#[gpui::test]
fn opening_second_popover_closes_first(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_fixture(PopoverKind::List, 3, false, true, cx);
    let (first, second) = fixture.read_with(cx, |fixture, _| {
        (
            fixture.first.clone(),
            fixture.second.clone().expect("second popover"),
        )
    });
    open_popover(&first, cx);
    assert!(first.read_with(cx, |popover, _| popover.is_open()));

    open_popover(&second, cx);

    assert!(!first.read_with(cx, |popover, _| popover.is_open()));
    assert!(second.read_with(cx, |popover, _| popover.is_open()));
    assert_eq!(focused_item(&second, cx), Some(0));
}

#[gpui::test]
fn popover_outside_click_closes_without_stealing_click_focus(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_fixture(PopoverKind::Details, 0, false, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    open_popover(&popover, cx);
    let outside = fixture.read_with(cx, |fixture, _| fixture.outside.clone());

    cx.simulate_click(point(px(420.), px(320.)), gpui::Modifiers::none());
    flush(cx);

    assert!(!popover.read_with(cx, |popover, _| popover.is_open()));
    assert_focused(cx, &outside);
    assert_eq!(
        fixture.read_with(cx, |fixture, _| fixture.outside_clicks.get()),
        1
    );
}

#[gpui::test]
fn popover_accessibility_projects_role_label_expanded_and_controls(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_fixture(PopoverKind::List, 2, false, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    let collapsed = popover.read_with(cx, |popover, _| popover.accessibility());
    assert_eq!(collapsed.role, Role::ListBox);
    assert_eq!(collapsed.label.as_str(), "First panel");
    assert!(!collapsed.expanded);

    open_popover(&popover, cx);
    let expanded = popover.read_with(cx, |popover, _| popover.accessibility());
    assert!(expanded.expanded);
    assert!(expanded.controls.is_some());

    popover.update_in(cx, Popover::close);
    flush(cx);
    let collapsed = popover.read_with(cx, |popover, _| popover.accessibility());
    assert!(!collapsed.expanded);
    assert_eq!(collapsed.controls, None);
}

#[gpui::test]
fn a_details_popover_steps_through_its_items_with_tab_and_ignores_the_arrows(
    cx: &mut TestAppContext,
) {
    let (fixture, cx) = popover_fixture(PopoverKind::Details, 3, false, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    open_popover(&popover, cx);
    assert_eq!(focused_item(&popover, cx), Some(0));

    cx.simulate_keystrokes("down");
    flush(cx);
    assert_eq!(focused_item(&popover, cx), Some(0), "arrows are for lists");
    for expected in [1, 2, 0] {
        cx.simulate_keystrokes("tab");
        flush(cx);
        assert_eq!(focused_item(&popover, cx), Some(expected), "Tab wraps");
    }
    cx.simulate_keystrokes("shift-tab");
    flush(cx);
    assert_eq!(
        focused_item(&popover, cx),
        Some(2),
        "Shift+Tab wraps backwards"
    );
    assert!(popover.read_with(cx, |popover, _| popover.is_open()));
}

/// Drag from `from` by `by`, with two moves: GPUI starts a drag on the first
/// move past its threshold and reports drag moves after that.
fn drag(
    from: gpui::Point<gpui::Pixels>,
    by: gpui::Point<gpui::Pixels>,
    cx: &mut VisualTestContext,
) {
    let button = gpui::MouseButton::Left;
    let none = gpui::Modifiers::none();
    cx.simulate_mouse_down(from, button, none);
    cx.simulate_mouse_move(from + point(px(4.), px(4.)), Some(button), none);
    cx.simulate_mouse_move(from + by, Some(button), none);
    cx.simulate_mouse_up(from + by, button, none);
    flush(cx);
}

fn header_point(bounds: gpui::Bounds<gpui::Pixels>) -> gpui::Point<gpui::Pixels> {
    // The title row at the top of the panel is its drag handle.
    bounds.origin + point(px(48.), px(14.))
}

#[gpui::test]
fn a_modal_moves_by_its_header_stays_in_the_window_and_reopens_centred(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 1 }, cx);
    let modal = open_modal(&fixture, cx);
    let centred = modal.read_with(cx, |modal, _| modal.panel_bounds());
    assert_eq!(modal.read_with(cx, |modal, _| modal.position()), None);

    drag(header_point(centred), point(px(-120.), px(60.)), cx);
    let moved = modal
        .read_with(cx, |modal, _| modal.position())
        .expect("dragged");
    assert!(
        (moved.x - (centred.origin.x - px(120.))).abs() < px(1.),
        "{moved:?} {centred:?}"
    );
    assert!(
        (moved.y - (centred.origin.y + px(60.))).abs() < px(1.),
        "{moved:?}"
    );
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.panel_bounds()).origin,
        moved
    );

    // Far past the window's corner, it stops at the margin.
    let viewport = cx.update(|window, _| window.viewport_size());
    let from = header_point(modal.read_with(cx, |modal, _| modal.panel_bounds()));
    drag(from, point(px(5000.), px(5000.)), cx);
    let clamped = modal.read_with(cx, |modal, _| modal.panel_bounds());
    let margin = px(f32::from(theme().layout.overlay_margin));
    assert!(
        clamped.right() <= viewport.width - margin + px(0.5),
        "{clamped:?}"
    );
    assert!(
        clamped.bottom() <= viewport.height - margin + px(0.5),
        "{clamped:?}"
    );
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));

    modal.update_in(cx, Modal::dismiss);
    flush(cx);
    let modal = open_modal(&fixture, cx);
    assert_eq!(modal.read_with(cx, |modal, _| modal.position()), None);
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.panel_bounds()),
        centred
    );
}

#[gpui::test]
fn a_dragged_modal_keeps_its_focus_rules(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(
        ModalFixtureKind::Alert {
            fields: 0,
            required: None,
        },
        cx,
    );
    let modal = open_modal(&fixture, cx);
    let initial = modal.read_with(cx, |modal, _| modal.initial_focus_handle());
    let bounds = modal.read_with(cx, |modal, _| modal.panel_bounds());
    drag(header_point(bounds), point(px(40.), px(40.)), cx);
    assert_focused(cx, &initial);
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(!modal.read_with(cx, |modal, _| modal.is_open()));
}

#[gpui::test]
fn a_tall_modal_scrolls_its_body_and_keeps_its_actions_in_the_smallest_window(
    cx: &mut TestAppContext,
) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 40 }, cx);
    let layout = theme().layout;
    let smallest = size(
        px(f32::from(layout.window_min_width)),
        px(f32::from(layout.window_min_height)),
    );
    cx.simulate_resize(smallest);
    flush(cx);
    let modal = open_modal(&fixture, cx);
    let fit = modal.read_with(cx, |modal, _| modal.layout());
    let margin = px(f32::from(layout.overlay_margin));
    assert!(fit.panel.top() >= margin - px(0.5), "{fit:?}");
    assert!(
        fit.panel.bottom() <= smallest.height - margin + px(0.5),
        "{fit:?}"
    );
    assert!(
        fit.panel.right() <= smallest.width - margin + px(0.5),
        "{fit:?}"
    );
    assert!(fit.actions.size.height > px(0.), "{fit:?}");
    assert!(
        fit.actions.bottom() <= fit.panel.bottom() + px(0.5),
        "{fit:?}"
    );
    assert!(fit.body_scroll_range > px(0.), "the body scrolls: {fit:?}");

    // Wider and taller again, the same dialog reflows to its content.
    cx.simulate_resize(size(px(1400.), px(2400.)));
    flush(cx);
    let roomy = modal.read_with(cx, |modal, _| modal.layout());
    assert_eq!(roomy.body_scroll_range, px(0.), "{roomy:?}");
    assert!(roomy.panel.size.height > fit.panel.size.height);
}

#[gpui::test]
fn a_dragged_popover_is_detached_survives_an_outside_click_and_reattaches(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_fixture(PopoverKind::Details, 0, false, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    open_popover(&popover, cx);
    assert!(!popover.read_with(cx, |popover, _| popover.is_detached()));
    let attached = popover.read_with(cx, |popover, _| popover.panel_bounds());

    drag(header_point(attached), point(px(200.), px(150.)), cx);
    assert!(popover.read_with(cx, |popover, _| popover.is_detached()));
    let moved = popover.read_with(cx, |popover, _| popover.panel_bounds());
    assert!(
        (moved.origin.x - (attached.origin.x + px(200.))).abs() < px(1.),
        "{moved:?} {attached:?}"
    );
    assert!(
        (moved.origin.y - (attached.origin.y + px(150.))).abs() < px(1.),
        "{moved:?} {attached:?}"
    );

    cx.simulate_click(point(px(420.), px(320.)), gpui::Modifiers::none());
    flush(cx);
    assert!(popover.read_with(cx, |popover, _| popover.is_open()));

    popover.update_in(cx, Popover::close);
    flush(cx);
    open_popover(&popover, cx);
    assert!(!popover.read_with(cx, |popover, _| popover.is_detached()));
    assert_eq!(
        popover.read_with(cx, |popover, _| popover.panel_bounds()),
        attached
    );
}

#[gpui::test]
fn escape_closes_a_detached_popover(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_fixture(PopoverKind::List, 3, false, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    open_popover(&popover, cx);
    let bounds = popover.read_with(cx, |popover, _| popover.panel_bounds());
    drag(header_point(bounds), point(px(60.), px(80.)), cx);
    assert!(popover.read_with(cx, |popover, _| popover.is_detached()));
    let anchor = popover.read_with(cx, |popover, _| popover.anchor_focus_handle());
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(!popover.read_with(cx, |popover, _| popover.is_open()));
    assert_focused(cx, &anchor);
}

#[gpui::test]
fn a_menu_is_a_dropdown_that_does_not_move(cx: &mut TestAppContext) {
    let (fixture, cx) = popover_fixture(PopoverKind::Menu, 3, false, false, cx);
    let popover = fixture.read_with(cx, |fixture, _| fixture.first.clone());
    open_popover(&popover, cx);
    let bounds = popover.read_with(cx, |popover, _| popover.panel_bounds());
    drag(header_point(bounds), point(px(60.), px(80.)), cx);
    assert!(!popover.read_with(cx, |popover, _| popover.is_detached()));
}

// ----- paged forms (M2-T1) -------------------------------------------------

fn key(chord: &'static str) -> gpui::KeyDownEvent {
    gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse(chord).expect("a chord"),
        is_held: false,
        prefer_character_input: false,
    }
}

#[test]
fn each_platform_changes_pages_with_its_own_chord_only() {
    use nsn_ui::tokens::PageKeys;
    use nsn_ui::widgets::Pages;

    let tab_views = Pages::new("t", &["A", "B", "C"], PageKeys::ControlTab);
    assert_eq!(tab_views.chord(&key("ctrl-tab")), Some(true));
    assert_eq!(tab_views.chord(&key("ctrl-shift-tab")), Some(false));
    for other in [
        "tab",
        "shift-tab",
        "ctrl-pagedown",
        "alt-tab",
        "cmd-tab",
        "ctrl-a",
    ] {
        assert_eq!(tab_views.chord(&key(other)), None, "{other}");
    }
    let switcher = Pages::new("t", &["A", "B", "C"], PageKeys::ControlPageUpDown);
    assert_eq!(switcher.chord(&key("ctrl-pagedown")), Some(true));
    assert_eq!(switcher.chord(&key("ctrl-pageup")), Some(false));
    for other in ["pagedown", "ctrl-tab", "ctrl-shift-pagedown", "alt-pageup"] {
        assert_eq!(switcher.chord(&key(other)), None, "{other}");
    }
}

#[test]
fn pages_step_and_select_within_their_bounds_and_wrap() {
    use nsn_ui::tokens::PageKeys;
    use nsn_ui::widgets::Pages;

    let pages = Pages::new("t", &["A", "B", "C"], PageKeys::ControlTab);
    assert_eq!(pages.current(), 0);
    pages.step(false);
    assert_eq!(pages.current(), 2, "backwards from the first wraps");
    pages.step(true);
    assert_eq!(pages.current(), 0);
    assert!(pages.select(1));
    assert!(!pages.select(1), "unchanged");
    assert!(pages.select(99));
    assert_eq!(pages.current(), 2, "clamped to the last page");
    assert!(pages.select_label("B"));
    assert_eq!(pages.current(), 1, "a page is chosen by its label");
    assert!(!pages.select_label("Nope"), "no such page");
    assert_eq!(pages.current(), 1, "and the page stays");
}

/// The playback slider's keys (`docs/11` M2-T8): arrows by the step, `PageUp`
/// and `PageDown` by the page, `Home` and `End` to the ends, each reported; a click on
/// the track moves there; following the player reports nothing.
#[gpui::test]
fn slider_keys_and_clicks_move_and_report(cx: &mut TestAppContext) {
    use nsn_ui::widgets::{Slider, SliderEvent};

    struct SliderFixture {
        slider: Entity<Slider>,
        changes: Rc<RefCell<Vec<u64>>>,
        _changes: gpui::Subscription,
    }

    impl Render for SliderFixture {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().w(px(400.)).child(self.slider.clone())
        }
    }

    let (fixture, cx) = cx.add_window_view(|_window, cx| {
        let slider =
            cx.new(|cx| Slider::new("position", "Position", 90_000, 5_000, 30_000, theme(), cx));
        let changes = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&changes);
        let subscription = cx.subscribe(&slider, move |_, _, event: &SliderEvent, _| {
            let SliderEvent::Changed(position) = *event;
            seen.borrow_mut().push(position);
        });
        SliderFixture {
            slider,
            changes,
            _changes: subscription,
        }
    });
    let (slider, changes) = fixture.read_with(cx, |fixture, _| {
        (fixture.slider.clone(), Rc::clone(&fixture.changes))
    });
    flush(cx);
    let focus = slider.read_with(cx, |slider, _| slider.focus_handle());
    cx.update(|window, app| window.focus(&focus, app));
    flush(cx);
    let position = |cx: &mut VisualTestContext| slider.read_with(cx, |slider, _| slider.position());

    cx.simulate_keystrokes("right");
    assert_eq!(position(cx), 5_000);
    cx.simulate_keystrokes("pageup");
    assert_eq!(position(cx), 35_000);
    cx.simulate_keystrokes("left");
    assert_eq!(position(cx), 30_000);
    cx.simulate_keystrokes("pagedown pagedown");
    assert_eq!(position(cx), 0, "clamped at the start");
    cx.simulate_keystrokes("end");
    assert_eq!(position(cx), 90_000);
    cx.simulate_keystrokes("up");
    assert_eq!(position(cx), 90_000, "clamped at the end");
    cx.simulate_keystrokes("home");
    assert_eq!(position(cx), 0);
    assert_eq!(
        *changes.borrow(),
        [5_000, 35_000, 30_000, 0, 0, 90_000, 90_000, 0],
        "every key the slider took is reported"
    );

    slider.update(cx, |slider, cx| slider.show_position(45_000, cx));
    assert_eq!(position(cx), 45_000);
    assert_eq!(changes.borrow().len(), 8, "following is not a change");

    // The track runs from x = 0 to x = 400: a click three quarters along.
    cx.simulate_click(point(px(300.), px(6.)), gpui::Modifiers::none());
    assert_eq!(position(cx), 67_500);
    assert_eq!(changes.borrow().last(), Some(&67_500));
}

#[gpui::test]
fn a_dismiss_that_keeps_the_modal_open_reports_and_stays(cx: &mut TestAppContext) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 1 }, cx);
    let events = Rc::new(RefCell::new(Vec::new()));
    let modal = fixture.read_with(cx, |fixture, _| fixture.modal.clone());
    let _subscription = cx.cx.update(|app| {
        app.subscribe(&modal, {
            let events = events.clone();
            move |_modal, event: &ModalEvent, _cx| events.borrow_mut().push(*event)
        })
    });
    let modal = open_modal(&fixture, cx);
    modal.update(cx, |modal, cx| modal.set_dismiss_keeps_open(true, cx));
    modal.update_in(cx, Modal::dismiss);
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(modal.read_with(cx, |modal, _| modal.is_open()));
    assert_eq!(
        *events.borrow(),
        [ModalEvent::Dismissed, ModalEvent::Dismissed]
    );

    modal.update(cx, |modal, cx| modal.set_dismiss_keeps_open(false, cx));
    modal.update_in(cx, Modal::dismiss);
    flush(cx);
    assert!(!modal.read_with(cx, |modal, _| modal.is_open()));
}

#[gpui::test]
fn the_buttons_can_be_relabelled_and_the_confirm_button_dropped_between_steps(
    cx: &mut TestAppContext,
) {
    let (fixture, cx) = modal_fixture(ModalFixtureKind::Dialog { fields: 1 }, cx);
    let modal = open_modal(&fixture, cx);
    assert!(modal.read_with(cx, |modal, _| modal.button_labels().1.is_none()));
    modal.update(cx, |modal, cx| {
        modal.set_buttons("Cancel", Some("Import (2)".into()), cx);
    });
    flush(cx);
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.button_labels()),
        ("Cancel".into(), Some("Import (2)".into()))
    );
    assert!(modal.read_with(cx, |modal, _| modal.confirm_enabled()));
    modal.update(cx, |modal, cx| {
        modal.set_buttons("Close", None, cx);
    });
    assert_eq!(
        modal.read_with(cx, |modal, _| modal.button_labels()),
        ("Close".into(), None)
    );
    assert!(!modal.read_with(cx, |modal, _| modal.confirm_enabled()));
}
