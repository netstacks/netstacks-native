//! Hover cards and the identifier menu in the window (`docs/11` M2-T4).

use std::rc::Rc;

use gpui::{App, AppContext, ClipboardItem, Context, Entity, Focusable, Window};
use nsn_backend::{EnrichSource, SessionInfo};
use nsn_core::ConnectTarget;
use nsn_term::{CliFlavour, TokenKind};

use super::ShellView;
use crate::enrichment_source::EnrichmentSource;
use crate::views::{EnrichCard, LookupContext, TokenTarget};
use crate::widgets::ContextMenuItem;

/// The commands a menu item types at the prompt, for an address or a name.
const NETWORK_COMMANDS: [(&str, &str); 3] = [
    ("ping", "Ping"),
    ("traceroute", "Traceroute"),
    ("mtr", "MTR"),
];

impl ShellView {
    /// Give the window hover cards: the terminal shows what is known about an
    /// identifier the pointer rests on, and the terminal's menu gets the
    /// identifier's actions.
    ///
    /// Call it once, right after [`ShellView::new`], only when the backend
    /// serves enrichment: a window without it detects nothing (`docs/06` §10).
    pub fn set_enrichment_source(
        &mut self,
        source: Rc<dyn EnrichmentSource>,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme;
        self.enrich = Some(cx.new(|card_cx| EnrichCard::new(source, theme, card_cx)));
        // Panes that already exist start detecting identifiers.
        self.refresh_tab_settings(cx);
        cx.notify();
    }

    /// The terminal settings for a pane that connects to `target`: identifier
    /// detection is off when the window has no enrichment to ask (a feature the
    /// backend cannot serve is hidden), and the interface matchers follow the
    /// saved session's CLI flavour.
    pub(super) fn served_terminal_settings(
        &self,
        target: &ConnectTarget,
    ) -> crate::terminal_settings::TerminalSettings {
        let flavour = match target {
            ConnectTarget::Saved { id, .. } => self.session(id).map_or(CliFlavour::Auto, |saved| {
                CliFlavour::from_id(saved.cli_flavour.as_deref())
            }),
            _ => CliFlavour::Auto,
        };
        let mut settings = self.terminal_settings.clone();
        settings.enrich.enabled &= self.enrich.is_some();
        settings.enrich.matchers = settings.enrich.matchers.for_flavour(flavour);
        settings
    }

    /// The window's lookup card, when it has enrichment.
    #[must_use]
    pub fn enrich_card(&self) -> Option<Entity<EnrichCard>> {
        self.enrich.clone()
    }

    /// The pointer rested on an identifier in pane `pane`: open its card.
    pub(super) fn token_hover(
        &mut self,
        pane: u64,
        target: &TokenTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(card), Some(terminal)) = (self.enrich.clone(), self.terminal(pane)) else {
            return;
        };
        let enrich = terminal.read(cx).settings().enrich.clone();
        let sources = enrich.sources_for(target.token.kind);
        let context = self.lookup_context(pane, &enrich);
        card.update(cx, |card, card_cx| {
            card.show_hover(
                &target.token,
                sources,
                context,
                target.anchor,
                window,
                card_cx,
            );
        });
    }

    /// Where the lookups of pane `pane` ask: the configured integrations and
    /// the session the pane sits on, for the questions a bare token cannot
    /// answer ("which device is Gi0/1 on?"). A local shell or a serial cable
    /// is not a device the Crawler knows, so they sit on nothing.
    fn lookup_context(&self, pane: u64, enrich: &crate::settings::EnrichSettings) -> LookupContext {
        let session =
            self.tabs
                .iter()
                .find(|tab| tab.id == pane)
                .and_then(|tab| match &tab.target {
                    ConnectTarget::Saved { id, .. } => self.session(id).map(|saved| SessionInfo {
                        host: saved.host.clone().unwrap_or_default(),
                        name: saved.name.clone(),
                    }),
                    ConnectTarget::Ssh { host, .. }
                    | ConnectTarget::Telnet { host, .. }
                    | ConnectTarget::Console { host, .. } => Some(SessionInfo {
                        host: host.clone(),
                        name: host.clone(),
                    }),
                    _ => None,
                });
        LookupContext {
            integrations: enrich.integrations(),
            session,
        }
    }

    /// The pointer left the identifier.
    pub(super) fn token_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(card) = self.enrich.clone() {
            card.update(cx, |card, card_cx| card.pointer_left(window, card_cx));
        }
    }

    /// A key or a click dismissed the card.
    pub(super) fn token_dismissed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(card) = self.enrich.clone() {
            card.update(cx, |card, card_cx| card.snooze(window, card_cx));
        }
    }

    /// Open the card for `target` on request, asking `sources`, with the
    /// keyboard in it. Closing it gives the keyboard back to the terminal.
    fn look_up(
        &mut self,
        pane: u64,
        target: &TokenTarget,
        sources: Vec<EnrichSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(card), Some(terminal)) = (self.enrich.clone(), self.terminal(pane)) else {
            return;
        };
        let restore = terminal.read(cx).focus_handle(cx);
        let enrich = terminal.read(cx).settings().enrich.clone();
        let context = self.lookup_context(pane, &enrich);
        card.update(cx, |card, card_cx| {
            card.show_attached(
                &target.token,
                sources,
                context,
                target.anchor,
                &restore,
                window,
                card_cx,
            );
        });
    }

    /// The identifier's items at the top of the terminal's menu: Look Up, the
    /// commands it can be typed into, the one-source lookups, and Copy.
    /// Nothing here sends Return: a command is typed at the prompt for the
    /// user to run.
    pub(super) fn token_context_items(
        &self,
        pane: u64,
        target: &TokenTarget,
        cx: &App,
    ) -> Vec<ContextMenuItem> {
        let Some(terminal) = self.terminal(pane) else {
            return Vec::new();
        };
        let enrich = terminal.read(cx).settings().enrich.clone();
        let (kind, value) = (target.token.kind, target.token.value.clone());
        let mut items = Vec::new();
        let applicable = enrich.sources_for(kind);
        if !applicable.is_empty() {
            items.push(self.token_item("token-look-up", "Look Up", pane, target, applicable));
        }
        if matches!(
            kind,
            TokenKind::Ipv4 | TokenKind::Ipv6 | TokenKind::Hostname
        ) {
            for (command, label) in NETWORK_COMMANDS {
                items.push(self.typed_item(command, format!("{label} {value}"), &value));
            }
        }
        if kind == TokenKind::Cidr {
            let network = value
                .split_once('/')
                .map_or(value.as_str(), |(address, _)| address);
            items.push(self.typed_item("ping", "Ping Network".to_owned(), network));
        }
        let single = match kind {
            TokenKind::Ipv4 | TokenKind::Ipv6 => [
                (EnrichSource::Dns, "Reverse Lookup"),
                (EnrichSource::Asn, "ASN Lookup"),
            ]
            .to_vec(),
            TokenKind::Hostname => vec![(EnrichSource::Dns, "DNS Lookup")],
            TokenKind::Mac => vec![(EnrichSource::OuiVendor, "OUI Lookup")],
            TokenKind::Cidr => vec![(EnrichSource::Subnet, "Calculate Subnet")],
            TokenKind::Asn => vec![(EnrichSource::Asn, "ASN Lookup")],
            TokenKind::Vlan | TokenKind::Interface => Vec::new(),
        };
        for (source, label) in single {
            if enrich.has_source(source) {
                items.push(self.token_item(
                    format!("token-{}", source.id()),
                    label,
                    pane,
                    target,
                    vec![source],
                ));
            }
        }
        let copied = value.clone();
        items.push(ContextMenuItem::entry(
            "token-copy",
            format!("Copy {value}"),
            move |_window, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone())),
        ));
        items
    }

    /// An item that opens the card on `sources`.
    fn token_item(
        &self,
        id: impl Into<gpui::SharedString>,
        label: &'static str,
        pane: u64,
        target: &TokenTarget,
        sources: Vec<EnrichSource>,
    ) -> ContextMenuItem {
        let (shell, target) = (self.weak_self.clone(), target.clone());
        ContextMenuItem::entry(id, label, move |window, cx| {
            let _ = shell.update(cx, |shell, shell_cx| {
                shell.look_up(pane, &target, sources.clone(), window, shell_cx);
            });
        })
    }

    /// An item that types `command value` at the prompt, without Return.
    fn typed_item(&self, command: &'static str, label: String, value: &str) -> ContextMenuItem {
        let shell = self.weak_self.clone();
        let line = format!("{command} {value}");
        ContextMenuItem::entry(format!("token-{command}"), label, move |window, cx| {
            let _ = shell.update(cx, |shell, shell_cx| {
                shell.insert_history_text(line.clone(), window, shell_cx);
            });
        })
    }
}
