//! The **lookup card**: what is known about an identifier on the terminal's
//! screen (`docs/11` M2-T4).
//!
//! One card per window, a shared [`Popover`] hanging from the cells of the
//! token. It has one section per source, each reading "Looking up…" until
//! that source answers. The terminal opens it after the hover delay without
//! taking the keyboard; **Look Up** in the token's menu opens it attached,
//! with the keyboard in it, which is the keyboard path.
//!
//! Three things keep it from nagging. The × button, Escape, and a tap of
//! Ctrl or ⌘ snooze the token for 30 seconds, and reading another token lifts
//! the snooze. A card the pointer opened closes shortly after the pointer
//! leaves the token, unless the pointer went onto the card or the user pulled
//! the card away. And an answer that arrives for an earlier token is dropped:
//! every card opening bumps a generation, and answers carry the one they were
//! asked under.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, AppContext, Bounds, Context, Entity, FocusHandle, IntoElement, Pixels, Render,
    SharedString, WeakEntity, Window, div, prelude::*, px, size,
};
use nsn_backend::{
    EnrichRequest, EnrichSource, Fact, FactTone, Integrations, Outcome, SessionInfo, SourceAnswer,
};
use nsn_term::{Token, TokenKind};

use crate::enrichment_source::EnrichmentSource;
use crate::tokens::Theme;
use crate::widgets::{
    CardChrome, CardNote, Chip, IconToggle, KeyValues, LookupSection, Popover, PopoverKind, Tone,
};

/// How long a dismissed token stays quiet.
pub const SNOOZE: Duration = Duration::from_secs(30);

/// How long after the pointer leaves a token its card closes, so the pointer
/// can travel onto the card.
pub const LEAVE_GRACE: Duration = Duration::from_millis(150);

/// Where a lookup asks: the integrations configured in the settings, and the
/// session the token was found in. Port and neighbour questions need the
/// session to place the device on; an unconfigured integration simply stays
/// out of the answers.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LookupContext {
    /// Where the API integrations live.
    pub integrations: Integrations,
    /// The session the token was found in, when it is known.
    pub session: Option<SessionInfo>,
}

/// What one source's section shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SectionState {
    /// The question is out.
    Looking,
    /// Facts to list.
    Facts(Vec<Fact>),
    /// The source looked and found nothing: a muted line.
    NotFound(String),
    /// The lookup failed: a line in the danger colour.
    Failed(String),
}

/// One section of the card.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CardSection {
    /// Who the section is about.
    pub source: EnrichSource,
    /// What it shows now.
    pub state: SectionState,
    /// The JSON the service answered with, for an integration's `{}` toggle;
    /// `None` for a source that has no raw response.
    pub raw: Option<String>,
    /// Whether the raw response is shown under the facts.
    pub raw_shown: bool,
}

/// What the card shows.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CardContent {
    /// The token's normalised value, the card's title.
    pub title: SharedString,
    /// What kind of token it is, in the short lowercase form of the type
    /// badge (`ipv4`, `mac`).
    pub badge: SharedString,
    /// The sections, in the order the sources were asked.
    pub sections: Vec<CardSection>,
}

/// The token the card is for.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Shown {
    kind: TokenKind,
    value: String,
}

/// The lookup card of a window.
pub struct EnrichCard {
    source: Rc<dyn EnrichmentSource>,
    popover: Entity<Popover>,
    content: Rc<RefCell<CardContent>>,
    theme: Theme,
    /// Bumped by every opening and every close, so an answer or a timer of an
    /// earlier one finds it is stale.
    generation: u64,
    shown: Option<Shown>,
    /// Snoozed token values, each with the ticket whose timer lifts it.
    snoozed: HashMap<String, u64>,
    tickets: u64,
    /// Whether the keyboard was moved into the card: it was opened by Look Up
    /// and stays until dismissed, whatever the pointer does.
    attached: bool,
}

impl EnrichCard {
    /// A closed card over `source`.
    pub fn new(source: Rc<dyn EnrichmentSource>, theme: Theme, cx: &mut Context<Self>) -> Self {
        let content = Rc::new(RefCell::new(CardContent::default()));
        let body = Rc::clone(&content);
        let dismissed = cx.weak_entity();
        let owner = cx.weak_entity();
        let popover = cx.new(|popover_cx| {
            Popover::new(
                "enrich-card",
                "Lookup",
                "Lookup",
                size(px(340.), px(360.)),
                theme,
                popover_cx,
            )
            .with_kind(PopoverKind::Details)
            .with_compact()
            .with_card(move |chrome, window, _cx| card_view(&body.borrow(), chrome, &owner, window))
            .with_dismiss_handler(move |window, cx| {
                // Inside the popover's own update: note it, close afterwards.
                let dismissed = dismissed.clone();
                window.defer(cx, move |_window, cx| {
                    let _ = dismissed.update(cx, EnrichCard::note_dismissed);
                });
            })
        });
        Self {
            source,
            popover,
            content,
            theme,
            generation: 0,
            shown: None,
            snoozed: HashMap::new(),
            tickets: 0,
            attached: false,
        }
    }

    /// The popover, for tests.
    #[must_use]
    pub fn popover(&self) -> Entity<Popover> {
        self.popover.clone()
    }

    /// What the card shows now.
    #[must_use]
    pub fn content(&self) -> CardContent {
        self.content.borrow().clone()
    }

    /// Whether the card is open.
    #[must_use]
    pub fn is_open(&self, cx: &gpui::App) -> bool {
        self.popover.read(cx).is_open()
    }

    /// The token the card is for, if it is open.
    #[must_use]
    pub fn shown_value(&self) -> Option<&str> {
        self.shown.as_ref().map(|shown| shown.value.as_str())
    }

    /// Whether `value` was dismissed and has not been lifted yet.
    #[must_use]
    pub fn is_snoozed(&self, value: &str) -> bool {
        self.snoozed.contains_key(value)
    }

    /// Restyle with `theme`, as when the application's theme changes.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.popover
            .update(cx, |popover, cx| popover.set_theme(theme, cx));
    }

    /// Open the card because the pointer rested on `token`, hanging from
    /// `anchor`. Nothing happens for a token that was dismissed lately.
    /// Reading a token lifts the snooze of every other.
    pub fn show_hover(
        &mut self,
        token: &Token,
        sources: Vec<EnrichSource>,
        context: LookupContext,
        anchor: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A card the keyboard is in stays until it is dismissed.
        if self.snoozed.contains_key(&token.value)
            || sources.is_empty()
            || (self.attached && self.is_open(cx))
        {
            return;
        }
        self.snoozed.retain(|value, _| *value == token.value);
        self.begin(token, sources, context, anchor, None, window, cx);
    }

    /// Open the card for `token` on request, with the keyboard in it; closing
    /// it gives the keyboard to `restore`. A snooze does not apply.
    #[allow(clippy::too_many_arguments)]
    pub fn show_attached(
        &mut self,
        token: &Token,
        sources: Vec<EnrichSource>,
        context: LookupContext,
        anchor: Bounds<Pixels>,
        restore: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if sources.is_empty() {
            return;
        }
        self.begin(token, sources, context, anchor, Some(restore), window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn begin(
        &mut self,
        token: &Token,
        sources: Vec<EnrichSource>,
        context: LookupContext,
        anchor: Bounds<Pixels>,
        restore: Option<&FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.generation += 1;
        let generation = self.generation;
        self.attached = restore.is_some();
        self.shown = Some(Shown {
            kind: token.kind,
            value: token.value.clone(),
        });
        *self.content.borrow_mut() = CardContent {
            title: SharedString::from(token.value.clone()),
            badge: SharedString::from(badge_name(token.kind)),
            sections: sources
                .iter()
                .map(|source| CardSection {
                    source: *source,
                    state: SectionState::Looking,
                    raw: None,
                    raw_shown: false,
                })
                .collect(),
        };
        let pointer = window.mouse_position();
        self.popover.update(cx, |popover, popover_cx| {
            popover.close(window, popover_cx);
            match restore {
                // Asked for from the menu: below the token, keyboard inside.
                Some(restore) => popover.open_at(anchor, Some(restore), window, popover_cx),
                // The pointer rested on the token: beside the pointer.
                None => popover.open_at_pointer(anchor, pointer, window, popover_cx),
            }
        });
        let mut answers = self.source.lookup(EnrichRequest {
            kind: token.kind,
            value: token.value.clone(),
            sources,
            integrations: context.integrations,
            session: context.session,
        });
        cx.spawn(async move |this, cx| {
            while let Some(answer) = answers.recv().await {
                let current = this.update(cx, |card, cx| {
                    if card.generation != generation {
                        return false;
                    }
                    card.apply(answer, cx);
                    true
                });
                // A newer card, or no card: nobody is waiting for the rest.
                if !matches!(current, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Put one source's answer into its section.
    fn apply(&mut self, answer: SourceAnswer, cx: &mut Context<Self>) {
        {
            let mut content = self.content.borrow_mut();
            let Some(position) = content
                .sections
                .iter()
                .position(|section| section.source == answer.source)
            else {
                return;
            };
            match answer.outcome {
                Outcome::Facts(facts) => {
                    content.sections[position].state = SectionState::Facts(facts);
                }
                Outcome::Record { facts, raw } => {
                    let section = &mut content.sections[position];
                    section.state = SectionState::Facts(facts);
                    section.raw = Some(raw);
                }
                Outcome::NotFound(note) => {
                    content.sections[position].state = SectionState::NotFound(note);
                }
                Outcome::Failed(reason) => {
                    content.sections[position].state = SectionState::Failed(reason);
                }
                // Nothing to say: the section is left out.
                Outcome::Nothing => {
                    content.sections.remove(position);
                }
            }
        }
        self.popover.update(cx, |_, popover_cx| popover_cx.notify());
        cx.notify();
    }

    /// Show or hide the raw response of `source`'s section.
    fn toggle_raw(&mut self, source: EnrichSource, cx: &mut Context<Self>) {
        {
            let mut content = self.content.borrow_mut();
            let Some(section) = content
                .sections
                .iter_mut()
                .find(|section| section.source == source && section.raw.is_some())
            else {
                return;
            };
            section.raw_shown = !section.raw_shown;
        }
        self.popover.update(cx, |_, popover_cx| popover_cx.notify());
        cx.notify();
    }

    /// The user dismissed the card (×, Escape): the token stays quiet for
    /// [`SNOOZE`]. The popover is closing itself.
    fn note_dismissed(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let Some(shown) = self.shown.take() else {
            return;
        };
        self.snooze_value(shown.value, cx);
    }

    /// Snooze `value`, and lift the snooze when the time is up.
    fn snooze_value(&mut self, value: String, cx: &mut Context<Self>) {
        self.tickets += 1;
        let ticket = self.tickets;
        self.snoozed.insert(value.clone(), ticket);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SNOOZE).await;
            let _ = this.update(cx, |card, _cx| {
                if card.snoozed.get(&value) == Some(&ticket) {
                    card.snoozed.remove(&value);
                }
            });
        })
        .detach();
    }

    /// Close the card and keep its token quiet: a tap of Ctrl or ⌘, or a
    /// click on the token.
    pub fn snooze(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_dismissed(cx);
        self.close_popover(window, cx);
    }

    /// Close the card without snoozing anything.
    pub fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        self.shown = None;
        self.close_popover(window, cx);
    }

    fn close_popover(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.popover
            .update(cx, |popover, popover_cx| popover.close(window, popover_cx));
    }

    /// The pointer left the token the card was opened for. The card closes
    /// after [`LEAVE_GRACE`] unless it was opened by request, the user pulled
    /// it away, the pointer is on it, or another token has taken it.
    pub fn pointer_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.attached || self.shown.is_none() {
            return;
        }
        let generation = self.generation;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LEAVE_GRACE).await;
            let _ = this.update_in(cx, |card, window, cx| {
                if card.generation != generation {
                    return;
                }
                let popover = card.popover.read(cx);
                let on_card = popover.panel_bounds().contains(&window.mouse_position());
                if !popover.is_detached() && !on_card {
                    card.hide(window, cx);
                }
            });
        })
        .detach();
    }
}

/// The short lowercase name of a token's kind, as the type badge shows it.
const fn badge_name(kind: TokenKind) -> &'static str {
    match kind {
        TokenKind::Ipv4 => "ipv4",
        TokenKind::Ipv6 => "ipv6",
        TokenKind::Mac => "mac",
        TokenKind::Cidr => "cidr",
        TokenKind::Asn => "asn",
        TokenKind::Hostname => "host",
        TokenKind::Vlan => "vlan",
        TokenKind::Interface => "interface",
    }
}

/// The source's tag over its section, and the tone that tints it: the
/// integrations are coloured by service, the rest are neutral, and a failure
/// is red.
fn tag_tone(source: EnrichSource, failed: bool) -> Option<Tone> {
    if failed {
        return Some(Tone::Danger);
    }
    match source {
        EnrichSource::CrawlerDevice
        | EnrichSource::CrawlerMac
        | EnrichSource::CrawlerPort
        | EnrichSource::CrawlerNeighbor => Some(Tone::Success),
        EnrichSource::NetboxIp | EnrichSource::NetboxInterface => Some(Tone::Info),
        EnrichSource::OuiVendor
        | EnrichSource::MacType
        | EnrichSource::Dns
        | EnrichSource::Asn
        | EnrichSource::Subnet => None,
    }
}

/// The card: a header with the token, then a section per source.
fn card_view(
    content: &CardContent,
    chrome: &CardChrome,
    owner: &WeakEntity<EnrichCard>,
    window: &Window,
) -> AnyElement {
    let theme = chrome.theme();
    let last = content.sections.len().saturating_sub(1);
    div()
        .flex()
        .flex_col()
        .child(chrome.header(
            content.title.clone(),
            Chip::badge(content.badge.clone(), Tone::Success, theme),
            window,
        ))
        .children(
            content
                .sections
                .iter()
                .enumerate()
                .map(|(index, section)| section_view(section, index == last, owner, theme)),
        )
        .into_any_element()
}

/// One source's section.
fn section_view(
    section: &CardSection,
    last: bool,
    owner: &WeakEntity<EnrichCard>,
    theme: Theme,
) -> LookupSection {
    let source = section.source;
    let failed = matches!(section.state, SectionState::Failed(_));
    let tag = Chip::tag(source.label(), tag_tone(source, failed), theme);
    let id = format!("enrich-{}", source.id());
    let view = LookupSection::new(id.clone(), tag, theme).last(last);
    match &section.state {
        SectionState::Looking => view.looking(),
        SectionState::NotFound(note) => view.row(CardNote::new(note.clone(), Tone::Muted, theme)),
        SectionState::Failed(reason) => {
            view.row(CardNote::new(reason.clone(), Tone::Danger, theme))
        }
        SectionState::Facts(facts) => {
            let rows = facts.iter().fold(KeyValues::new(theme), |rows, fact| {
                match fact.tone {
                    // A status worth colouring: Active, Deprecated, …
                    Some(tone) => {
                        rows.chip(fact.label.clone(), fact.value.clone(), tone_color(tone))
                    }
                    None => rows.row(fact.label.clone(), fact.value.clone()),
                }
            });
            let mut view = view.row(rows);
            if let Some(raw) = &section.raw {
                let owner = owner.clone();
                view = view.toggle(
                    IconToggle::new(
                        format!("{id}-raw-toggle"),
                        "{}",
                        format!("Raw response of {}", source.label()),
                        section.raw_shown,
                        theme,
                    )
                    .on_click(move |_window, cx| {
                        let _ = owner.update(cx, |card, card_cx| card.toggle_raw(source, card_cx));
                    }),
                );
                if section.raw_shown {
                    view = view.raw(format!("Raw response of {}", source.label()), raw.clone());
                }
            }
            view
        }
    }
}

/// The form tone of an integration fact's own tone.
const fn tone_color(tone: FactTone) -> Tone {
    match tone {
        FactTone::Success => Tone::Success,
        FactTone::Warning => Tone::Warning,
        FactTone::Danger => Tone::Danger,
        FactTone::Info => Tone::Info,
    }
}

impl Render for EnrichCard {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // No size of its own: the popover's panel floats from the token.
        div().absolute().size_0().child(self.popover.clone())
    }
}
