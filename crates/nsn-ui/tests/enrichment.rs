//! Hover enrichment of M2-T4: the lookup card, the identifier menu and the
//! Enrichment settings.
//!
//! Everything runs on fakes: a tab source the test drives, an enrichment
//! source that answers when the test says so, and paused time. No threads,
//! DNS, PTYs or sockets are involved.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use gpui::{
    Focusable as _, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext,
    point, px,
};
use nsn_backend::{
    EnrichRequest, EnrichSource, Fact, Outcome, SessionCatalogSnapshot, SourceAnswer,
};
use nsn_core::{BackendIdentity, ConnectTarget, Osc52Policy, SavedSession, SessionProtocol};
use nsn_term::{Matcher, Matchers, TokenKind};
use nsn_ui::enrichment_source::EnrichmentSource;
use nsn_ui::sessions_source::{
    CatalogData, FolderDraft, ProfileDraft, SessionDraft, SessionsSource, SourceReply,
};
use nsn_ui::settings::{EnrichSettings, Registry, Section, Settings, matcher_key, source_key};
use nsn_ui::shell::{ShellView, TabCommand, TabEventSender, TabRequest, TabSource};
use nsn_ui::skin::{ActionSet, install_chrome};
use nsn_ui::terminal_settings::TerminalSettings;
use nsn_ui::tokens::{Skin, Theme, tokens};
use nsn_ui::views::{SectionState, TerminalView};
use nsn_ui::widgets::ContextMenu;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const SKIN: Skin = Skin::Gnome;
const NONE: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};
const CTRL: Modifiers = Modifiers {
    control: true,
    ..NONE
};
const URL: &str = "https://example.com/x";
/// The first row of every scene: a link, to learn the cell size from, then one
/// identifier of each kind.
const ROW: &str = "https://example.com/x 10.1.1.1 00:11:22:aa:bb:cc 10.0.0.0/24 AS65000 Gi0/1 core.example.net 2001:db8::1 VLAN 20\r\n";

fn theme() -> Theme {
    tokens(SKIN, Theme::dark())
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

fn after(cx: &mut VisualTestContext, milliseconds: u64) {
    cx.executor()
        .advance_clock(Duration::from_millis(milliseconds));
    flush(cx);
}

// ----- fakes -----------------------------------------------------------------------

/// An enrichment source that records what it was asked and answers on demand.
#[derive(Default)]
struct FakeEnrichment {
    requests: RefCell<Vec<EnrichRequest>>,
    answers: RefCell<Vec<UnboundedSender<SourceAnswer>>>,
}

impl EnrichmentSource for FakeEnrichment {
    fn lookup(&self, request: EnrichRequest) -> UnboundedReceiver<SourceAnswer> {
        let (answers, receiver) = unbounded_channel();
        self.requests.borrow_mut().push(request);
        self.answers.borrow_mut().push(answers);
        receiver
    }
}

impl FakeEnrichment {
    fn asked(&self) -> Vec<(TokenKind, String, Vec<EnrichSource>)> {
        self.requests
            .borrow()
            .iter()
            .map(|request| (request.kind, request.value.clone(), request.sources.clone()))
            .collect()
    }

    fn answer(&self, request: usize, source: EnrichSource, outcome: Outcome) {
        let sent = self.answers.borrow()[request].send(SourceAnswer { source, outcome });
        assert!(sent.is_ok(), "the card still listens");
    }
}

struct FakeTab {
    commands: Receiver<TabCommand>,
    _events: TabEventSender,
}

#[derive(Default)]
struct FakeSource {
    tabs: RefCell<Vec<FakeTab>>,
}

impl TabSource for FakeSource {
    fn open(
        &self,
        _request: TabRequest,
        events: TabEventSender,
    ) -> io::Result<mpsc::Sender<TabCommand>> {
        let (input, commands) = mpsc::channel();
        self.tabs.borrow_mut().push(FakeTab {
            commands,
            _events: events,
        });
        Ok(input)
    }
}

impl FakeSource {
    /// The text of the tab's writes since the last call.
    fn written(&self, index: usize) -> String {
        self.tabs.borrow()[index]
            .commands
            .try_iter()
            .filter_map(|command| match command {
                TabCommand::Write(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
                TabCommand::Resize(_)
                | TabCommand::Signal(_)
                | TabCommand::Break
                | TabCommand::MappedKey(_) => None,
            })
            .collect()
    }
}

// ----- a shell with enrichment --------------------------------------------------------

struct Scene {
    shell: gpui::Entity<ShellView>,
    tabs: Rc<FakeSource>,
    enrichment: Rc<FakeEnrichment>,
}

#[derive(Clone, Copy)]
struct Cells {
    origin: Point<Pixels>,
    width: Pixels,
    height: Pixels,
}

impl Cells {
    fn at(self, column: usize, line: usize) -> Point<Pixels> {
        point(
            self.origin.x + self.width * column + self.width / 2.,
            self.origin.y + self.height * line + self.height / 2.,
        )
    }
}

fn scene(cx: &mut TestAppContext) -> (Scene, &mut VisualTestContext) {
    let tabs = Rc::new(FakeSource::default());
    let enrichment = Rc::new(FakeEnrichment::default());
    let (opened, served) = (Rc::clone(&tabs), Rc::clone(&enrichment));
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = ShellView::new(
            SKIN,
            theme(),
            ActionSet::local_shell(SKIN, false),
            opened,
            None,
            window,
            cx,
        );
        shell.set_enrichment_source(served, cx);
        shell
    });
    cx.update(|_, app| {
        install_chrome(app, SKIN, &ActionSet::local_shell(SKIN, false)).expect("chrome installs");
    });
    cx.update(|window, _| window.activate_window());
    flush(cx);
    let scene = Scene {
        shell,
        tabs,
        enrichment,
    };
    scene.terminal(cx).update(cx, |terminal, cx| {
        terminal.feed(ROW.as_bytes(), cx);
    });
    flush(cx);
    (scene, cx)
}

impl Scene {
    fn terminal(&self, cx: &mut VisualTestContext) -> gpui::Entity<TerminalView> {
        self.shell
            .read_with(cx, ShellView::active_terminal)
            .expect("a terminal")
    }

    /// The grid's cell size, from the link that starts the first row.
    fn cells(cx: &mut VisualTestContext) -> Cells {
        let bounds = cx.debug_bounds("terminal-view").expect("terminal drawn");
        let layout = theme().layout;
        let origin = bounds.origin
            + point(
                px(f32::from(layout.terminal_pad_x)),
                px(f32::from(layout.terminal_pad_y)),
            );
        cx.simulate_mouse_move(origin + point(px(1.), px(1.)), None, NONE);
        flush(cx);
        let link = cx.debug_bounds("terminal-link").expect("a link overlay");
        #[allow(clippy::cast_precision_loss)]
        let cells = Cells {
            origin,
            width: link.size.width / URL.len() as f32,
            height: link.size.height,
        };
        Self::away(cx);
        cells
    }

    /// Where the identifier `text` is on the first row, as a column inside it.
    fn column(text: &str) -> usize {
        ROW.find(text).expect("on the row") + 1
    }

    fn away(cx: &mut VisualTestContext) {
        cx.simulate_mouse_move(point(px(5.), px(5.)), None, NONE);
        flush(cx);
    }

    fn card(&self, cx: &mut VisualTestContext) -> gpui::Entity<nsn_ui::views::EnrichCard> {
        self.shell
            .read_with(cx, |shell, _| shell.enrich_card())
            .expect("the window has a card")
    }

    fn is_open(&self, cx: &mut VisualTestContext) -> bool {
        self.card(cx)
            .read_with(cx, nsn_ui::views::EnrichCard::is_open)
    }

    fn sections(&self, cx: &mut VisualTestContext) -> Vec<(EnrichSource, SectionState)> {
        self.card(cx).read_with(cx, |card, _| {
            card.content()
                .sections
                .into_iter()
                .map(|section| (section.source, section.state))
                .collect()
        })
    }

    fn apply(&self, settings: TerminalSettings, cx: &mut VisualTestContext) {
        self.shell
            .update(cx, |shell, cx| shell.apply_terminal_settings(settings, cx));
        flush(cx);
    }

    fn menu(&self, cx: &mut VisualTestContext) -> gpui::Entity<ContextMenu> {
        self.shell.read_with(cx, |shell, _| shell.context_menu())
    }

    /// The names of the open menu's rows, separators left out.
    fn names(&self, cx: &mut VisualTestContext) -> Vec<String> {
        self.menu(cx).read_with(cx, |menu, _| {
            menu.accessibility()
                .levels
                .first()
                .map_or_else(Vec::new, |level| {
                    level
                        .iter()
                        .filter(|item| !item.name.is_empty())
                        .map(|item| item.name.to_string())
                        .collect()
                })
        })
    }

    /// Right-click the identifier `text` and the names of the menu's rows
    /// above Copy, the terminal's own first row.
    fn identifier_menu(&self, text: &str, cx: &mut VisualTestContext) -> Vec<String> {
        let cells = Self::cells(cx);
        let at = cells.at(Self::column(text), 0);
        cx.simulate_mouse_down(at, MouseButton::Right, NONE);
        cx.simulate_mouse_up(at, MouseButton::Right, NONE);
        flush(cx);
        let names = self.names(cx);
        let end = names
            .iter()
            .position(|name| name == "Copy")
            .unwrap_or(names.len());
        names[..end].to_vec()
    }
}

fn choose(label: &str, cx: &mut VisualTestContext) {
    let selector: &'static str = Box::leak(format!("menu-item:{label}").into_boxed_str());
    let bounds = cx.debug_bounds(selector).expect("the row is drawn");
    cx.simulate_mouse_down(bounds.center(), MouseButton::Left, NONE);
    cx.simulate_mouse_up(bounds.center(), MouseButton::Left, NONE);
    flush(cx);
}

fn rest_on(text: &str, cx: &mut VisualTestContext) {
    let cells = Scene::cells(cx);
    cx.simulate_mouse_move(cells.at(Scene::column(text), 0), None, NONE);
    flush(cx);
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app| app.read_from_clipboard().and_then(|item| item.text()))
}

// ----- the hover card ---------------------------------------------------------------------

#[gpui::test]
fn the_card_opens_after_the_hover_delay_and_closes_when_the_pointer_leaves(
    cx: &mut TestAppContext,
) {
    let (s, cx) = scene(cx);
    rest_on("10.1.1.1", cx);
    // Resting is not enough: the delay is 500 ms.
    after(cx, 499);
    assert!(!s.is_open(cx));
    assert_eq!(s.enrichment.asked(), []);
    after(cx, 1);
    assert!(s.is_open(cx));
    // One request, for the sources that are on and apply: Team Cymru is off.
    assert_eq!(
        s.enrichment.asked(),
        [(
            TokenKind::Ipv4,
            "10.1.1.1".to_owned(),
            vec![EnrichSource::Dns]
        )]
    );
    assert_eq!(s.sections(cx), [(EnrichSource::Dns, SectionState::Looking)]);
    // The card hangs over the terminal without taking the keyboard from it.
    let terminal = s.terminal(cx);
    assert!(cx.update(|window, app| { window.focused(app) == Some(terminal.focus_handle(app)) }));

    Scene::away(cx);
    after(cx, 149);
    assert!(s.is_open(cx), "the pointer may be on its way to the card");
    after(cx, 1);
    assert!(!s.is_open(cx));
}

#[gpui::test]
fn the_delay_is_a_setting_and_instant_is_zero(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    s.apply(
        TerminalSettings {
            enrich: EnrichSettings {
                delay: Duration::ZERO,
                ..EnrichSettings::default()
            },
            ..TerminalSettings::default()
        },
        cx,
    );
    rest_on("00:11:22:aa:bb:cc", cx);
    assert!(s.is_open(cx));
    assert_eq!(s.enrichment.asked().len(), 1);
}

#[gpui::test]
fn each_source_shows_looking_up_until_it_answers(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    rest_on("00:11:22:aa:bb:cc", cx);
    after(cx, 500);
    assert_eq!(
        s.enrichment.asked(),
        [(
            TokenKind::Mac,
            "00:11:22:aa:bb:cc".to_owned(),
            vec![EnrichSource::OuiVendor, EnrichSource::MacType]
        )]
    );
    let looking = |sources: &[EnrichSource]| -> Vec<_> {
        sources
            .iter()
            .map(|source| (*source, SectionState::Looking))
            .collect()
    };
    assert_eq!(
        s.sections(cx),
        looking(&[EnrichSource::OuiVendor, EnrichSource::MacType])
    );

    s.enrichment.answer(
        0,
        EnrichSource::OuiVendor,
        Outcome::Facts(vec![Fact::new("Vendor", "Acme")]),
    );
    flush(cx);
    assert_eq!(
        s.sections(cx),
        [
            (
                EnrichSource::OuiVendor,
                SectionState::Facts(vec![Fact::new("Vendor", "Acme")])
            ),
            (EnrichSource::MacType, SectionState::Looking),
        ]
    );
    // A source with nothing to say leaves its section out.
    s.enrichment
        .answer(0, EnrichSource::MacType, Outcome::Nothing);
    flush(cx);
    assert_eq!(s.sections(cx).len(), 1);
}

#[gpui::test]
fn a_failed_and_an_empty_source_are_shown_for_what_they_are(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    rest_on("core.example.net", cx);
    after(cx, 500);
    s.enrichment.answer(
        0,
        EnrichSource::Dns,
        Outcome::Failed("no servers".to_owned()),
    );
    flush(cx);
    assert_eq!(
        s.sections(cx),
        [(
            EnrichSource::Dns,
            SectionState::Failed("no servers".to_owned())
        )]
    );
}

#[gpui::test]
fn an_answer_for_an_earlier_token_is_dropped(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    // The second token is to the left of the first: the card opens to the
    // right of the pointer, and moving onto the card keeps it.
    rest_on("00:11:22:aa:bb:cc", cx);
    after(cx, 500);
    rest_on("10.1.1.1", cx);
    after(cx, 500);
    assert_eq!(s.enrichment.asked().len(), 2);
    // Moving from one card to the next never takes the keyboard from the terminal.
    let terminal = s.terminal(cx);
    assert!(cx.update(|window, app| { window.focused(app) == Some(terminal.focus_handle(app)) }));
    let before = s.sections(cx);
    // The slow answer to the first question arrives after the second card opened.
    s.enrichment.answer(
        0,
        EnrichSource::MacType,
        Outcome::Facts(vec![Fact::new("Type", "stale")]),
    );
    flush(cx);
    assert_eq!(s.sections(cx), before);
    // The current card still takes its own.
    s.enrichment.answer(
        1,
        EnrichSource::Dns,
        Outcome::Failed("late but current".to_owned()),
    );
    flush(cx);
    assert!(s.sections(cx).iter().any(|(source, state)| {
        *source == EnrichSource::Dns
            && *state == SectionState::Failed("late but current".to_owned())
    }));
}

#[gpui::test]
fn a_tap_of_ctrl_snoozes_the_token_for_30_seconds_and_another_token_lifts_it(
    cx: &mut TestAppContext,
) {
    let (s, cx) = scene(cx);
    rest_on("10.1.1.1", cx);
    after(cx, 500);
    assert!(s.is_open(cx));
    cx.simulate_modifiers_change(CTRL);
    flush(cx);
    cx.simulate_modifiers_change(NONE);
    flush(cx);
    assert!(!s.is_open(cx));
    let card = s.card(cx);
    assert!(card.read_with(cx, |card, _| card.is_snoozed("10.1.1.1")));

    // Coming back to the token asks nothing.
    Scene::away(cx);
    rest_on("10.1.1.1", cx);
    after(cx, 1000);
    assert!(!s.is_open(cx));
    assert_eq!(s.enrichment.asked().len(), 1);

    // Reading another token lifts the snooze.
    Scene::away(cx);
    rest_on("00:11:22:aa:bb:cc", cx);
    after(cx, 500);
    assert!(s.is_open(cx));
    assert!(!card.read_with(cx, |card, _| card.is_snoozed("10.1.1.1")));
}

#[gpui::test]
fn a_snooze_lifts_itself_after_30_seconds(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    rest_on("10.1.1.1", cx);
    after(cx, 500);
    cx.simulate_modifiers_change(CTRL);
    flush(cx);
    cx.simulate_modifiers_change(NONE);
    flush(cx);
    let card = s.card(cx);
    after(cx, 29_000);
    assert!(card.read_with(cx, |card, _| card.is_snoozed("10.1.1.1")));
    after(cx, 1_000);
    assert!(!card.read_with(cx, |card, _| card.is_snoozed("10.1.1.1")));
    Scene::away(cx);
    rest_on("10.1.1.1", cx);
    after(cx, 500);
    assert!(s.is_open(cx));
}

#[gpui::test]
fn typing_dismisses_the_card(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    rest_on("10.1.1.1", cx);
    after(cx, 500);
    cx.simulate_keystrokes("a");
    flush(cx);
    assert!(!s.is_open(cx));
    assert!(
        s.card(cx)
            .read_with(cx, |card, _| card.is_snoozed("10.1.1.1"))
    );
}

#[gpui::test]
fn nothing_is_looked_up_while_the_device_tracks_the_mouse_or_a_drag_runs(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    let cells = Scene::cells(cx);
    // A selection drag across the row.
    cx.simulate_mouse_down(cells.at(0, 0), MouseButton::Left, NONE);
    cx.simulate_mouse_move(
        cells.at(Scene::column("10.1.1.1"), 0),
        Some(MouseButton::Left),
        NONE,
    );
    after(cx, 1000);
    assert_eq!(s.enrichment.asked(), []);
    cx.simulate_mouse_up(
        cells.at(Scene::column("10.1.1.1"), 0),
        MouseButton::Left,
        NONE,
    );
    flush(cx);
    Scene::away(cx);

    // A program that asked for the mouse keeps it.
    s.terminal(cx).update(cx, |terminal, cx| {
        terminal.feed(b"\x1b[?1000h\x1b[?1006h", cx);
    });
    flush(cx);
    cx.simulate_mouse_move(cells.at(Scene::column("10.1.1.1"), 0), None, NONE);
    flush(cx);
    after(cx, 1000);
    assert_eq!(s.enrichment.asked(), []);
    assert!(!s.is_open(cx));
}

#[gpui::test]
fn the_open_link_modifier_keeps_the_card_closed(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    let cells = Scene::cells(cx);
    cx.simulate_mouse_move(cells.at(Scene::column("10.1.1.1"), 0), None, CTRL);
    flush(cx);
    after(cx, 1000);
    assert_eq!(s.enrichment.asked(), []);
}

#[gpui::test]
fn the_switch_and_the_matchers_decide_what_is_detected(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    s.apply(
        TerminalSettings {
            enrich: EnrichSettings {
                enabled: false,
                ..EnrichSettings::default()
            },
            ..TerminalSettings::default()
        },
        cx,
    );
    rest_on("10.1.1.1", cx);
    after(cx, 1000);
    assert_eq!(s.enrichment.asked(), []);
    // With the switch off the menu has no identifier items either.
    assert_eq!(s.identifier_menu("10.1.1.1", cx), Vec::<String>::new());
    cx.simulate_keystrokes("escape");

    s.apply(
        TerminalSettings {
            enrich: EnrichSettings {
                matchers: Matchers::all().with(Matcher::Ipv4, false),
                ..EnrichSettings::default()
            },
            ..TerminalSettings::default()
        },
        cx,
    );
    rest_on("10.1.1.1", cx);
    after(cx, 1000);
    assert_eq!(s.enrichment.asked(), []);
    Scene::away(cx);
    rest_on("00:11:22:aa:bb:cc", cx);
    after(cx, 500);
    assert_eq!(s.enrichment.asked().len(), 1);
}

#[gpui::test]
fn a_window_without_enrichment_detects_nothing(cx: &mut TestAppContext) {
    let tabs = Rc::new(FakeSource::default());
    let opened = Rc::clone(&tabs);
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        ShellView::new(
            SKIN,
            theme(),
            ActionSet::local_shell(SKIN, false),
            opened,
            None,
            window,
            cx,
        )
    });
    cx.update(|_, app| {
        install_chrome(app, SKIN, &ActionSet::local_shell(SKIN, false)).expect("chrome installs");
    });
    cx.update(|window, _| window.activate_window());
    flush(cx);
    assert!(shell.read_with(cx, |shell, _| shell.enrich_card().is_none()));
    let terminal = shell
        .read_with(cx, ShellView::active_terminal)
        .expect("a terminal");
    assert!(!terminal.read_with(cx, |terminal, _| terminal.settings().enrich.enabled));
}

// ----- the identifier menu ---------------------------------------------------------------

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

#[gpui::test]
fn the_menu_of_an_address_looks_up_and_types_commands(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    assert_eq!(
        s.identifier_menu("10.1.1.1", cx),
        names(&[
            "Look Up",
            "Ping 10.1.1.1",
            "Traceroute 10.1.1.1",
            "MTR 10.1.1.1",
            "Reverse Lookup",
            "Copy 10.1.1.1",
        ])
    );
    assert_eq!(
        s.identifier_menu("2001:db8::1", cx)[0..2],
        names(&["Look Up", "Ping 2001:db8::1"])[..]
    );
}

#[gpui::test]
fn the_menu_of_each_other_kind(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    assert_eq!(
        s.identifier_menu("00:11:22:aa:bb:cc", cx),
        names(&["Look Up", "OUI Lookup", "Copy 00:11:22:aa:bb:cc"])
    );
    assert_eq!(
        s.identifier_menu("10.0.0.0/24", cx),
        names(&[
            "Look Up",
            "Ping Network",
            "Calculate Subnet",
            "Copy 10.0.0.0/24",
        ])
    );
    assert_eq!(
        s.identifier_menu("core.example.net", cx),
        names(&[
            "Look Up",
            "Ping core.example.net",
            "Traceroute core.example.net",
            "MTR core.example.net",
            "DNS Lookup",
            "Copy core.example.net",
        ])
    );
    // An interface or a VLAN has no source: only Copy.
    assert_eq!(s.identifier_menu("Gi0/1", cx), names(&["Copy Gi0/1"]));
    assert_eq!(s.identifier_menu("VLAN 20", cx), names(&["Copy 20"]));
    // The AS number's one lookup is Team Cymru's, which is off.
    assert_eq!(s.identifier_menu("AS65000", cx), names(&["Copy AS65000"]));
}

#[gpui::test]
fn the_asn_items_appear_only_when_the_source_is_on(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    let mut enrich = EnrichSettings::default();
    enrich.sources.push(EnrichSource::Asn);
    s.apply(
        TerminalSettings {
            enrich,
            ..TerminalSettings::default()
        },
        cx,
    );
    assert_eq!(
        s.identifier_menu("AS65000", cx),
        names(&["Look Up", "ASN Lookup", "Copy AS65000"])
    );
    assert!(
        s.identifier_menu("10.1.1.1", cx)
            .iter()
            .any(|name| name == "ASN Lookup")
    );
}

#[gpui::test]
fn commands_are_typed_at_the_prompt_and_never_run(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    for (token, label, typed) in [
        ("10.1.1.1", "Ping 10.1.1.1", "ping 10.1.1.1"),
        ("10.1.1.1", "Traceroute 10.1.1.1", "traceroute 10.1.1.1"),
        ("10.1.1.1", "MTR 10.1.1.1", "mtr 10.1.1.1"),
        (
            "core.example.net",
            "Ping core.example.net",
            "ping core.example.net",
        ),
        ("10.0.0.0/24", "Ping Network", "ping 10.0.0.0"),
    ] {
        s.identifier_menu(token, cx);
        choose(label, cx);
        // Exactly the command: no Return, no line feed, nothing after it.
        assert_eq!(s.tabs.written(0), typed, "{label}");
    }
}

#[gpui::test]
fn copy_copies_the_normalised_value(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    // Upper-case hex and a different form are normalised.
    s.terminal(cx).update(cx, |terminal, cx| {
        terminal.feed(b"0011.22AA.BBCC", cx);
    });
    flush(cx);
    s.identifier_menu("10.1.1.1", cx);
    choose("Copy 10.1.1.1", cx);
    assert_eq!(clipboard(cx).as_deref(), Some("10.1.1.1"));
    s.identifier_menu("2001:db8::1", cx);
    choose("Copy 2001:db8::1", cx);
    assert_eq!(clipboard(cx).as_deref(), Some("2001:db8::1"));
}

#[gpui::test]
fn look_up_opens_the_card_with_the_keyboard_in_it_and_escape_gives_it_back(
    cx: &mut TestAppContext,
) {
    let (s, cx) = scene(cx);
    s.identifier_menu("00:11:22:aa:bb:cc", cx);
    choose("Look Up", cx);
    assert!(s.is_open(cx));
    // No delay and no hover were needed: the request went out at once.
    assert_eq!(s.enrichment.asked().len(), 1);
    let terminal = s.terminal(cx);
    let inside = cx.update(|window, app| window.focused(app) != Some(terminal.focus_handle(app)));
    assert!(inside, "the keyboard moved into the card");
    cx.simulate_keystrokes("escape");
    flush(cx);
    assert!(!s.is_open(cx));
    let back = cx.update(|window, app| window.focused(app) == Some(terminal.focus_handle(app)));
    assert!(
        back,
        "closing the card gives the terminal the keyboard back"
    );
    // Escape is a dismissal: the token is quiet for a while.
    assert!(
        s.card(cx)
            .read_with(cx, |card, _| card.is_snoozed("00:11:22:aa:bb:cc"))
    );
}

#[gpui::test]
fn a_one_source_item_asks_only_that_source(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    s.identifier_menu("00:11:22:aa:bb:cc", cx);
    choose("OUI Lookup", cx);
    assert_eq!(
        s.enrichment.asked(),
        [(
            TokenKind::Mac,
            "00:11:22:aa:bb:cc".to_owned(),
            vec![EnrichSource::OuiVendor]
        )]
    );
    assert_eq!(s.sections(cx).len(), 1);
}

// ----- the settings -----------------------------------------------------------------------

#[gpui::test]
fn an_integration_answer_offers_a_raw_toggle_that_shows_its_json(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    s.apply(
        TerminalSettings {
            enrich: EnrichSettings {
                crawler_url: "https://crawler.example".to_owned(),
                ..EnrichSettings::default()
            },
            ..TerminalSettings::default()
        },
        cx,
    );
    rest_on("10.1.1.1", cx);
    after(cx, 500);
    let toggle = "toggle: Raw response of Crawler (device)";
    let block = "raw: Raw response of Crawler (device)";
    s.enrichment.answer(
        0,
        EnrichSource::Dns,
        Outcome::Facts(vec![Fact::new("PTR", "gw.example")]),
    );
    s.enrichment.answer(
        0,
        EnrichSource::CrawlerDevice,
        Outcome::Record {
            facts: vec![Fact::new("Name", "sw1.example")],
            raw: "{\n  \"id\": 7\n}".to_owned(),
        },
    );
    flush(cx);
    // Only the integration has a raw answer to offer, and it starts hidden.
    assert!(cx.debug_bounds(toggle).is_some());
    assert!(cx.debug_bounds("toggle: Raw response of DNS").is_none());
    assert!(cx.debug_bounds(block).is_none());
    let bounds = cx.debug_bounds(toggle).expect("the toggle is drawn");
    cx.simulate_mouse_down(bounds.center(), MouseButton::Left, NONE);
    cx.simulate_mouse_up(bounds.center(), MouseButton::Left, NONE);
    flush(cx);
    assert!(
        cx.debug_bounds(block).is_some(),
        "the toggle shows the JSON"
    );
}

#[gpui::test]
fn the_pointers_card_hangs_20_px_beside_the_pointer(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    let at = Scene::cells(cx).at(Scene::column("10.1.1.1"), 0);
    rest_on("10.1.1.1", cx);
    after(cx, 500);
    flush(cx);
    let bounds = s
        .card(cx)
        .read_with(cx, |card, cx| card.popover().read(cx).panel_bounds());
    let right = (bounds.left() - (at.x + px(20.))).abs() < px(1.);
    let left = (bounds.right() - (at.x - px(20.))).abs() < px(1.);
    assert!(right || left, "{bounds:?} beside {at:?}");
}

fn registry() -> Rc<Registry> {
    Rc::new(Registry::new(SKIN, &ActionSet::local_shell(SKIN, false)))
}

#[test]
fn the_enrichment_page_declares_the_switch_the_delay_every_source_every_matcher_and_the_integrations()
 {
    let registry = registry();
    let declared: Vec<&str> = registry
        .section(Section::Enrichment)
        .map(|setting| setting.key.as_ref())
        .collect();
    assert_eq!(
        declared.len(),
        5 + EnrichSource::ALL.len() + Matcher::ALL.len()
    );
    assert!(declared.contains(&"enrichment.enabled"));
    assert!(declared.contains(&"enrichment.delay"));
    assert!(declared.contains(&"enrichment.crawler_url"));
    assert!(declared.contains(&"enrichment.netbox_url"));
    assert!(declared.contains(&"enrichment.netbox_api_token"));
    for source in EnrichSource::ALL {
        assert!(
            declared.contains(&source_key(source).as_str()),
            "{source:?}"
        );
    }
    for matcher in Matcher::ALL {
        assert!(
            declared.contains(&matcher_key(matcher).as_str()),
            "{matcher:?}"
        );
    }
}

#[test]
fn the_defaults_are_on_at_500_ms_with_team_cymru_off() {
    let settings = Settings::defaults(registry());
    let enrich = EnrichSettings::from_settings(&settings);
    assert_eq!(enrich, EnrichSettings::default());
    assert!(enrich.enabled);
    assert_eq!(enrich.delay, Duration::from_millis(500));
    assert!(!enrich.has_source(EnrichSource::Asn));
    for source in [
        EnrichSource::OuiVendor,
        EnrichSource::MacType,
        EnrichSource::Dns,
        EnrichSource::Subnet,
    ] {
        assert!(enrich.has_source(source), "{source:?}");
    }
    assert_eq!(enrich.matchers, Matchers::all());
    // Until it is enabled, the card of an address asks DNS only.
    assert_eq!(enrich.sources_for(TokenKind::Ipv4), [EnrichSource::Dns]);
}

#[test]
fn stored_values_change_what_the_terminal_reads() {
    let stored = [
        ("enrichment.enabled", "false"),
        ("enrichment.delay", "1000"),
        ("enrichment.source.asn", "true"),
        ("enrichment.source.dns", "false"),
        ("enrichment.matcher.mac", "false"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect();
    let enrich = EnrichSettings::from_settings(&Settings::from_stored(registry(), stored));
    assert!(!enrich.enabled);
    assert_eq!(enrich.delay, Duration::from_secs(1));
    assert_eq!(enrich.sources_for(TokenKind::Ipv4), [EnrichSource::Asn]);
    assert!(!enrich.matchers.contains(Matcher::Mac));
    assert!(enrich.matchers.contains(Matcher::Ipv4));
}

// ----- the flavour of a saved session ------------------------------------------------------

/// A catalogue of saved sessions that nothing can change.
struct Catalogue(Vec<SavedSession>);

fn answered<T>(value: T) -> SourceReply<T> {
    let (reply, receiver) = tokio::sync::oneshot::channel();
    assert!(reply.send(Ok(value)).is_ok());
    receiver
}

impl SessionsSource for Catalogue {
    fn load(&self) -> SourceReply<CatalogData> {
        answered(CatalogData {
            snapshot: SessionCatalogSnapshot {
                sessions: self.0.clone(),
                ..SessionCatalogSnapshot::default()
            },
            profiles: Vec::new(),
        })
    }

    fn save_session(&self, _id: Option<&str>, _draft: SessionDraft) -> SourceReply<String> {
        answered(String::new())
    }

    fn set_favorite(&self, _id: &str, _favorite: bool) -> SourceReply<()> {
        answered(())
    }

    fn rename(&self, _node: nsn_core::TreeNode, _name: &str) -> SourceReply<()> {
        answered(())
    }

    fn arrange(&self, _placements: Vec<nsn_core::Placement>) -> SourceReply<()> {
        answered(())
    }

    fn remove_recent(&self, _key: &str) -> SourceReply<()> {
        answered(())
    }

    fn duplicate_session(&self, _id: &str) -> SourceReply<()> {
        answered(())
    }

    fn delete_session(&self, _id: &str) -> SourceReply<()> {
        answered(())
    }

    fn save_folder(&self, _id: Option<&str>, _draft: FolderDraft) -> SourceReply<()> {
        answered(())
    }

    fn delete_folder(&self, _id: &str) -> SourceReply<()> {
        answered(())
    }

    fn save_profile(&self, _draft: ProfileDraft) -> SourceReply<()> {
        answered(())
    }

    fn delete_profile(&self, _id: &str) -> SourceReply<()> {
        answered(())
    }
}

fn saved(id: &str, flavour: Option<&str>) -> SavedSession {
    SavedSession {
        id: id.to_owned(),
        name: id.to_owned(),
        folder_id: None,
        position: 0,
        protocol: SessionProtocol::Ssh,
        host: Some("10.0.0.9".to_owned()),
        port: Some(22),
        credential_profile_id: None,
        credential_override_id: None,
        jump_host_id: None,
        jump_session_id: None,
        jump_direct: false,
        cli_flavour: flavour.map(str::to_owned),
        sftp_start_path: None,
        terminal_theme_id: None,
        font_family: None,
        font_size: None,
        scrollback_lines: Some(1000),
        auto_reconnect: false,
        reconnect_delay: None,
        console_host: None,
        console_port: None,
        console_wake_delay_ms: None,
        console_protocol: None,
        console_profile_id: None,
        console_legacy_algorithms: false,
        telnet_auto_login: false,
        serial_device: None,
        serial_baud_rate: None,
        serial_data_bits: None,

        serial_parity: None,

        serial_stop_bits: None,
        serial_flow_control: None,

        legacy_algorithms: false,
        keepalive_seconds: None,
        auto_commands: None,
        osc52_policy: Osc52Policy::Disabled,
        log_to_file: false,
        record: false,
        agent_forwarding: false,
        local_echo: false,
        favorite: false,
        created_at: 0,
        updated_at: 0,
    }
}

#[gpui::test]
fn a_saved_sessions_flavour_decides_which_interface_forms_are_found(cx: &mut TestAppContext) {
    let (s, cx) = scene(cx);
    s.shell.update_in(cx, |shell, window, cx| {
        let sessions = vec![
            saved("junos", Some("juniper")),
            saved("ios", Some("cisco-ios")),
            saved("undeclared", None),
        ];
        shell.set_sessions_source(Rc::new(Catalogue(sessions)), window, cx);
    });
    flush(cx);
    let kinds = |id: &str, cx: &mut VisualTestContext| {
        s.shell.update_in(cx, |shell, window, cx| {
            shell.open_target(
                ConnectTarget::Saved {
                    backend: BackendIdentity::Local,
                    id: id.to_owned(),
                },
                id,
                window,
                cx,
            );
        });
        flush(cx);
        s.terminal(cx).read_with(cx, |terminal, _| {
            let matchers = terminal.settings().enrich.matchers;
            (
                matchers.contains(Matcher::CiscoInterface),
                matchers.contains(Matcher::JunosInterface),
            )
        })
    };
    assert_eq!(kinds("junos", cx), (false, true));
    assert_eq!(kinds("ios", cx), (true, false));
    assert_eq!(kinds("undeclared", cx), (true, true));
}
