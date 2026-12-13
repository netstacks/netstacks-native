//! Snapshot-backed terminal rendering and local pointer selection.

use std::cell::RefCell;
use std::ops::DerefMut;
use std::panic::Location;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, BorderStyle, Bounds, ContentMask, Context, Element, ElementId, EntityId, EventEmitter,
    FocusHandle, Focusable, Font, FontFeatures, FontStyle, FontWeight, Global, GlobalElementId,
    Hsla, InspectorElementId, KeyDownEvent, Keystroke, LayoutId, Modifiers, ModifiersChangedEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, Role,
    ScrollEvent, ShapedLine, SharedString, Size, StrikethroughStyle, Style, TextAlign, TextRun,
    UnderlineStyle, Window, div, fill, outline, point, prelude::*, px, relative, rgb, size,
};
use nsn_term::input::{
    self as term_input, MouseButton as ReportButton, MouseModifiers, MousePoint, MouseWheel,
};
use nsn_term::{
    CursorShape as TerminalCursorShape, CursorSnapshot, Damage, Extent, FairMutex, HighlightSpan,
    Link, PatternError, RenderRun, Scroll as TerminalScroll, SearchOptions, SearchStatus,
    SelectionSide, TermMode, TerminalModel, TerminalSize, TerminalSnapshot as ModelSnapshot,
    TerminalTheme, Token, UnderlineStyle as TerminalUnderlineStyle,
};

use crate::terminal_settings::{Bell, RightClick, TerminalSettings, TextWeight};
use crate::tokens::Theme;
use crate::views::resolve_font_family;
use crate::widgets::Tooltip;

/// Whether the grid follows the view's bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridFit {
    /// Refit the grid whenever the bounds change.
    Follow,
    /// Keep the grid as it is while the bounds change frame by frame (a
    /// sliding sidebar), so the session sees one resize when the hold ends.
    Hold,
}

#[derive(Clone, Copy, Debug)]
struct TerminalGeometry {
    bounds: Bounds<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
    fitted_size: Option<TerminalSize>,
    pending_size: Option<TerminalSize>,
}

impl Default for TerminalGeometry {
    fn default() -> Self {
        Self {
            bounds: Bounds::default(),
            cell_width: px(1.),
            line_height: px(1.),
            fitted_size: None,
            pending_size: None,
        }
    }
}

/// Accessibility metadata for the single, non-live terminal node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalAccessibility {
    /// Always [`Role::Terminal`], never a status or live-region role.
    pub role: Role,
    /// Current visible terminal text.
    pub label: String,
    /// Read-only state and visible cursor or scrollback position.
    pub description: String,
}

impl TerminalAccessibility {
    /// Project an owned terminal snapshot into the metadata used by the view.
    #[must_use]
    pub fn from_snapshot(snapshot: &ModelSnapshot) -> Self {
        let description = snapshot.cursor.map_or_else(
            || {
                format!(
                    "Read-only visible terminal text. {} lines scrolled into history.",
                    snapshot.display_offset
                )
            },
            |cursor| {
                format!(
                    "Read-only visible terminal text. Cursor at row {}, column {}.",
                    cursor.line + 1,
                    cursor.column + 1
                )
            },
        );
        Self {
            role: Role::Terminal,
            label: snapshot.plain_text(),
            description,
        }
    }
}

/// Events produced by a terminal viewport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalViewEvent {
    /// The model was resized to fit newly computed view geometry.
    Resized {
        /// New terminal column count.
        columns: usize,
        /// New terminal visible-line count.
        lines: usize,
        /// Measured cell width in logical pixels.
        cell_width: u16,
        /// Measured cell height in logical pixels.
        cell_height: u16,
    },
    /// Encoded keyboard or mouse-report input for the session's PTY.
    Input(Vec<u8>),
    /// A chord of a mapped key was pressed (`docs/11` M2-T13): the key's id. No
    /// bytes are sent for it; the shell decides what the key does.
    MappedKey(String),
    /// The pointer asked for the context menu: a right-click that the device
    /// did not take, at `position` (window coordinates), over `link` if there is one.
    ContextMenu {
        /// Where the menu opens.
        position: Point<Pixels>,
        /// The link under the pointer.
        link: Option<Link>,
        /// The identifier under the pointer, when there is no link.
        token: Option<TokenTarget>,
    },
    /// The pointer rested on an identifier long enough for its card.
    TokenHover(TokenTarget),
    /// The pointer left the identifier a card was shown for.
    TokenLeft,
    /// A key or a click dismissed the identifier's card: it stays quiet for a
    /// while.
    TokenDismissed,
    /// A click asked to paste the clipboard: a middle-click, or a right-click
    /// when the setting says so. The paste still goes through paste review.
    PasteRequested,
    /// The selection was copied because the mouse button was released
    /// (copy-on-select).
    Copied(String),
    /// Whether the terminal has a selection changed.
    SelectionChanged,
    /// The terminal's zoom changed, so a saved layout should keep it.
    Zoomed,
}

/// The chords of the mapped keys, by key id, which every terminal of the
/// application listens for (`docs/11` M2-T13). The shell sets it as a GPUI
/// global whenever the mapped keys are read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MappedChords(Vec<(String, String)>);

impl Global for MappedChords {}

impl MappedChords {
    /// The `(chord, key id)` pairs. A chord is in GPUI's syntax, as
    /// [`crate::skin::chord_text`] writes it.
    #[must_use]
    pub const fn new(chords: Vec<(String, String)>) -> Self {
        Self(chords)
    }

    /// The id of the mapped key `keystroke` presses, if any.
    #[must_use]
    pub fn key_for(&self, keystroke: &Keystroke) -> Option<&str> {
        if self.0.is_empty() {
            return None;
        }
        let pressed = crate::skin::chord_text(keystroke)?;
        self.0
            .iter()
            .find(|(chord, _)| *chord == pressed)
            .map(|(_, id)| id.as_str())
    }
}

/// An identifier in the text and where it is on the window.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenTarget {
    /// What was found.
    pub token: Token,
    /// The cells of the identifier's first row, in window coordinates.
    pub anchor: Bounds<Pixels>,
}

/// The key context of the terminal, for the chords that only it takes.
pub const TERMINAL_CONTEXT: &str = "Terminal";

/// The smallest and largest terminal font size zoom reaches, in logical pixels.
const MIN_FONT_PX: f32 = 8.;
const MAX_FONT_PX: f32 = 32.;
/// How long the cursor stays on and off while it blinks.
const BLINK_INTERVAL: Duration = Duration::from_millis(530);
/// How long the visual bell flashes.
const BELL_FLASH: Duration = Duration::from_millis(120);

/// Wheel reports sent for one scroll event, so a fast flick cannot flood the device.
const MAX_WHEEL_REPORTS: u32 = 5;

#[derive(Clone, Copy, Debug, Default)]
struct ScrollAccumulator {
    remainder: Pixels,
}

impl ScrollAccumulator {
    #[allow(clippy::cast_possible_truncation)]
    fn push(&mut self, delta: Pixels, line_height: Pixels) -> i32 {
        if !f32::from(delta).is_finite()
            || !f32::from(line_height).is_finite()
            || line_height <= px(0.)
        {
            self.remainder = px(0.);
            return 0;
        }
        let total = self.remainder + delta;
        let whole = (total / line_height).trunc();
        if !whole.is_finite() {
            self.remainder = px(0.);
            return 0;
        }
        let consumed = whole.clamp(-1_000_000., 1_000_000.);
        let lines = consumed as i32;
        self.remainder = total - line_height * consumed;
        lines
    }
}

/// A terminal viewport that renders owned [`nsn_term`] snapshots.
///
/// Feeding is explicit. Bounds-fitted resizing is queued during prepaint and
/// applied once in a subsequent render context, where its event can be emitted.
/// Call [`TerminalView::notify_damage`] after mutating a shared model elsewhere.
pub struct TerminalView {
    model: Arc<FairMutex<TerminalModel>>,
    theme: Theme,
    resolved_font_family: SharedString,
    focus: FocusHandle,
    geometry: Rc<RefCell<TerminalGeometry>>,
    /// The grid is kept as it is while the view is resized by an animation.
    fit: GridFit,
    scroll: ScrollAccumulator,
    selection: SelectionState,
    last_reported_cell: Option<(usize, usize)>,
    ligatures: bool,
    settings: TerminalSettings,
    /// Whole pixels added to the theme's font size by zooming this terminal.
    zoom: i16,
    zoom_scroll: ScrollAccumulator,
    /// The view as last painted, for what is under the pointer.
    snapshot: Option<Rc<ModelSnapshot>>,
    hover: Option<Link>,
    /// The highlighted stretch under the pointer, whose rule the tooltip names.
    highlight_hover: Option<HighlightSpan>,
    /// The open-link modifier was down at the last pointer move.
    open_modifier: bool,
    /// The identifier under the pointer: underlined, and after the hover delay
    /// the card opens for it.
    token: Option<Token>,
    /// Whether the card was opened for [`TerminalView::token`].
    token_shown: bool,
    /// Bumped whenever the identifier under the pointer changes, so a timer
    /// set for an earlier one finds it is stale.
    token_generation: u64,
    blink: Blink,
    bell: BellFlash,
    /// Whether typed input and the device-mouse reports reach the session.
    input: Input,
}

/// Whether a terminal takes the keyboard and the device-mouse reports. A
/// playback tab is [`Input::ReadOnly`]: it shows the recording and ignores
/// them, while selection and scrolling still work.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Interactive,
    ReadOnly,
}

/// The pointer's selection: being dragged now, and whether one exists.
#[derive(Clone, Copy, Debug, Default)]
struct SelectionState {
    dragging: bool,
    present: bool,
}

/// The cursor's blink: its phase, whether the last paint wanted it to blink
/// and whether the timer that flips it is running.
#[derive(Clone, Copy, Debug)]
struct Blink {
    on: bool,
    wanted: bool,
    running: bool,
}

/// The visual bell: which ring is current and whether the flash shows.
#[derive(Clone, Copy, Debug, Default)]
struct BellFlash {
    generation: u64,
    flashing: bool,
}

impl TerminalView {
    /// Create a view owning a terminal model.
    #[must_use]
    pub fn new(model: TerminalModel, theme: Theme, cx: &mut Context<Self>) -> Self {
        Self::from_shared(Arc::new(FairMutex::new(model)), theme, cx)
    }

    /// Create a view over the shared model used by a session task.
    #[must_use]
    pub fn from_shared(
        model: Arc<FairMutex<TerminalModel>>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        let resolved_font_family = resolve_font_family(
            theme.typography.font_mono,
            "monospace",
            cx.text_system().as_ref(),
        );
        Self {
            model,
            theme,
            resolved_font_family,
            focus: cx.focus_handle(),
            geometry: Rc::new(RefCell::new(TerminalGeometry::default())),
            fit: GridFit::Follow,
            scroll: ScrollAccumulator::default(),
            selection: SelectionState::default(),
            last_reported_cell: None,
            ligatures: false,
            settings: TerminalSettings::default(),
            zoom: 0,
            zoom_scroll: ScrollAccumulator::default(),
            snapshot: None,
            hover: None,
            highlight_hover: None,
            open_modifier: false,
            token: None,
            token_shown: false,
            token_generation: 0,
            blink: Blink {
                on: true,
                wanted: false,
                running: false,
            },
            bell: BellFlash::default(),
            input: Input::Interactive,
        }
    }

    /// Make a playback tab's terminal show the recording without taking the
    /// keyboard or the device-mouse reports.
    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.input = if read_only {
            Input::ReadOnly
        } else {
            Input::Interactive
        };
        cx.notify();
    }

    /// Whether the keyboard and the device-mouse reports act on this view.
    fn accepts_input(&self) -> bool {
        matches!(self.input, Input::Interactive)
    }

    /// Apply the terminal-area settings: what the mouse does, the cursor and
    /// the bell. They take effect at once and apply to what is on screen.
    pub fn set_settings(&mut self, settings: TerminalSettings, cx: &mut Context<Self>) {
        if self.settings != settings {
            let family_changed = self.settings.font_family != settings.font_family;
            self.settings = settings;
            if family_changed {
                self.resolve_font(cx.text_system().as_ref());
            }
            // The size moved under the zoom: keep the zoomed size inside the limits.
            self.zoom_by(0, cx);
            self.apply_cursor_default();
            cx.notify();
        }
    }

    /// The settings in effect.
    #[must_use]
    pub const fn settings(&self) -> &TerminalSettings {
        &self.settings
    }

    /// Pick the font family: the user's when it is installed, else the skin's.
    fn resolve_font(&mut self, text_system: &gpui::TextSystem) {
        let chosen = self.settings.font_family.clone();
        let mut families: Vec<&str> = chosen.as_deref().into_iter().collect();
        families.extend(self.theme.typography.font_mono.iter().copied());
        self.resolved_font_family = resolve_font_family(&families, "monospace", text_system);
    }

    fn apply_cursor_default(&self) {
        self.lock_model().set_default_cursor(
            self.settings.cursor_style.shape(),
            self.settings.cursor_blink,
        );
    }

    /// The font size in logical pixels: the setting's, plus this terminal's zoom.
    #[must_use]
    pub fn font_size(&self) -> f32 {
        (f32::from(self.settings.font_size) + f32::from(self.zoom)).clamp(MIN_FONT_PX, MAX_FONT_PX)
    }

    /// Whether zooming in by one step would change the font size.
    #[must_use]
    pub fn can_zoom_in(&self) -> bool {
        self.font_size() < MAX_FONT_PX
    }

    /// Whether zooming out by one step would change the font size.
    #[must_use]
    pub fn can_zoom_out(&self) -> bool {
        self.font_size() > MIN_FONT_PX
    }

    /// Whether this terminal is zoomed away from the theme's font size.
    #[must_use]
    pub const fn is_zoomed(&self) -> bool {
        self.zoom != 0
    }

    /// Make the font `steps` pixels larger (smaller when negative), within
    /// the limits. The grid refits on the next paint and the session's PTY is
    /// resized with it.
    pub fn zoom_by(&mut self, steps: i16, cx: &mut Context<Self>) {
        let body = f32::from(self.settings.font_size);
        #[allow(clippy::cast_possible_truncation)]
        let (lowest, highest) = (
            (MIN_FONT_PX - body).ceil() as i16,
            (MAX_FONT_PX - body).floor() as i16,
        );
        let zoom = self.zoom.saturating_add(steps).clamp(lowest, highest);
        if zoom != self.zoom {
            self.zoom = zoom;
            cx.emit(TerminalViewEvent::Zoomed);
            cx.notify();
        }
    }

    /// Whole pixels this terminal's zoom adds to the font size (negative when
    /// smaller), as a saved layout keeps it.
    #[must_use]
    pub const fn zoom(&self) -> i16 {
        self.zoom
    }

    /// Zoom to `zoom` pixels over the font size, within the limits, as a
    /// restored tab was.
    pub fn set_zoom(&mut self, zoom: i16, cx: &mut Context<Self>) {
        self.zoom_by(zoom.saturating_sub(self.zoom), cx);
    }

    /// Go back to the theme's font size.
    pub fn zoom_reset(&mut self, cx: &mut Context<Self>) {
        if self.zoom != 0 {
            self.zoom = 0;
            cx.emit(TerminalViewEvent::Zoomed);
            cx.notify();
        }
    }

    /// The link under the pointer, which is underlined and named in a tooltip.
    #[must_use]
    pub const fn hovered_link(&self) -> Option<&Link> {
        self.hover.as_ref()
    }

    /// The highlighted stretch under the pointer, whose rule the tooltip names.
    #[must_use]
    pub const fn hovered_highlight(&self) -> Option<&HighlightSpan> {
        self.highlight_hover.as_ref()
    }

    /// Whether the cursor is in the on phase of its blink, or does not blink.
    #[must_use]
    pub const fn cursor_is_visible(&self) -> bool {
        !self.blink.wanted || self.blink.on
    }

    /// Whether the visual bell is flashing.
    #[must_use]
    pub const fn bell_is_flashing(&self) -> bool {
        self.bell.flashing
    }

    /// The device rang the bell: flash the terminal once, unless the bell is off.
    pub fn ring_bell(&mut self, cx: &mut Context<Self>) {
        if self.settings.bell != Bell::Visual {
            return;
        }
        self.bell.generation = self.bell.generation.wrapping_add(1);
        let generation = self.bell.generation;
        self.bell.flashing = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BELL_FLASH).await;
            let _ = this.update(cx, |view, cx| {
                if view.bell.generation == generation {
                    view.bell.flashing = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Whether anything is selected.
    #[must_use]
    pub fn has_selection(&self) -> bool {
        self.lock_model().has_selection()
    }

    /// Scroll to the oldest retained line.
    pub fn scroll_to_top(&mut self, cx: &mut Context<Self>) {
        self.scroll(TerminalScroll::Top, cx);
    }

    /// Scroll back to the live screen.
    pub fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.scroll(TerminalScroll::Bottom, cx);
    }

    /// How far the view is scrolled back and how much history there is, in lines.
    #[must_use]
    pub fn scrollback(&self) -> (usize, usize) {
        let model = self.lock_model();
        (model.display_offset(), model.history_lines())
    }

    /// Forget the scrollback and keep the screen.
    pub fn clear_scrollback(&mut self, cx: &mut Context<Self>) {
        self.lock_model().clear_scrollback();
        self.after_local_change(cx);
    }

    /// Reset the terminal's modes and clear its screen and scrollback. Only
    /// the local model changes; nothing is sent to the device.
    pub fn reset_terminal(&mut self, cx: &mut Context<Self>) {
        self.lock_model().reset();
        self.after_local_change(cx);
    }

    /// Repaint the whole terminal.
    pub fn redraw(&mut self, cx: &mut Context<Self>) {
        self.lock_model().redraw();
        self.after_local_change(cx);
    }

    fn after_local_change(&mut self, cx: &mut Context<Self>) {
        self.hover = None;
        self.forget_token(cx);
        let mut model = self.lock_model();
        let _ = model.take_damage();
        drop(model);
        self.sync_selection(cx);
        cx.notify();
    }

    /// Tell the shell when the selection appears or disappears, so Copy's
    /// enabled state follows it.
    fn sync_selection(&mut self, cx: &mut Context<Self>) {
        let has = self.has_selection();
        if has != self.selection.present {
            self.selection.present = has;
            cx.emit(TerminalViewEvent::SelectionChanged);
        }
    }

    /// Start or stop the cursor's blink timer to match what the last paint wanted.
    fn follow_blink(&mut self, cx: &mut Context<Self>) {
        if !self.blink.wanted || self.blink.running {
            return;
        }
        self.blink.running = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK_INTERVAL).await;
                let more = this.update(cx, TerminalView::blink_tick);
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn blink_tick(&mut self, cx: &mut Context<Self>) -> bool {
        if self.blink.wanted {
            self.blink.on = !self.blink.on;
        } else {
            self.blink.on = true;
            self.blink.running = false;
        }
        cx.notify();
        self.blink.wanted
    }

    /// Return the shared model for integration with a session feed task.
    #[must_use]
    pub fn model(&self) -> Arc<FairMutex<TerminalModel>> {
        self.model.clone()
    }

    /// Show a different shared model, for a session whose model is created after the view.
    ///
    /// The new model is fitted to the view's current bounds on the next paint,
    /// which emits a resize event like any other size change.
    pub fn attach_model(&mut self, model: Arc<FairMutex<TerminalModel>>, cx: &mut Context<Self>) {
        self.model = model;
        self.apply_cursor_default();
        {
            let mut geometry = self.geometry.borrow_mut();
            geometry.pending_size = geometry.fitted_size;
        }
        cx.notify();
    }

    /// Whether the cursor is drawn filled: the terminal has the keyboard and its
    /// window is the active one. Otherwise it is hollow, so the cursor shows
    /// where typing would go only when typing would go there (`docs/06` §4).
    #[must_use]
    pub fn cursor_is_filled(&self, window: &Window) -> bool {
        self.focus.is_focused(window) && window.is_window_active()
    }

    /// The terminal theme's background, for the surface around the terminal.
    #[must_use]
    pub fn background(&self) -> Hsla {
        gpui_terminal_color(self.lock_model().theme().background)
    }

    /// Current terminal grid dimensions.
    #[must_use]
    pub fn grid_size(&self) -> TerminalSize {
        self.lock_model().size()
    }

    /// Replace the UI theme and resolve its monospace family once for subsequent renders.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        // The Font setting's family stays first; the skin's list follows it.
        self.resolve_font(cx.text_system().as_ref());
        cx.notify();
    }

    /// Font family cached at construction or by the latest explicit theme change.
    #[must_use]
    pub const fn resolved_font_family(&self) -> &SharedString {
        &self.resolved_font_family
    }

    /// Enable or disable font ligatures. Ligatures are disabled by default.
    pub fn set_ligatures(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.ligatures != enabled {
            self.ligatures = enabled;
            cx.notify();
        }
    }

    /// Feed device bytes and schedule one repaint when the terminal reports damage.
    pub fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        let damaged = {
            let mut model = self.lock_model();
            model.feed(bytes);
            has_damage(model.take_damage())
        };
        if damaged {
            cx.notify();
        }
    }

    /// Resize the terminal model outside rendering and schedule a repaint.
    pub fn resize(&mut self, columns: usize, lines: usize, cx: &mut Context<Self>) {
        let damaged = {
            let mut model = self.lock_model();
            model.resize(columns, lines);
            has_damage(model.take_damage())
        };
        if damaged {
            cx.notify();
        }
    }

    /// Consume externally produced damage and schedule a repaint when needed.
    pub fn notify_damage(&mut self, cx: &mut Context<Self>) {
        if has_damage(self.lock_model().take_damage()) {
            cx.notify();
        }
    }

    /// Copy the current local selection as plain text. An empty selection is none.
    #[must_use]
    pub fn copy_selection(&self) -> Option<String> {
        self.lock_model()
            .copy_selection()
            .filter(|text| !text.is_empty())
    }

    /// Select the scrollback and the screen, for Select All.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.lock_model().select_all();
        self.selection.dragging = false;
        cx.notify();
    }

    /// Replace the search with a find-bar query and repaint the highlights.
    ///
    /// # Errors
    /// Returns [`PatternError`] when a regex query does not compile.
    pub fn set_search(
        &mut self,
        query: &str,
        options: SearchOptions,
        cx: &mut Context<Self>,
    ) -> Result<SearchStatus, PatternError> {
        let result = self.lock_model().set_search_query(query, options);
        cx.notify();
        result
    }

    /// Move to the next or previous match, scrolling it into view.
    pub fn search_step(&mut self, forward: bool, cx: &mut Context<Self>) -> SearchStatus {
        let status = {
            let mut model = self.lock_model();
            if forward {
                let _ = model.search_next();
            } else {
                let _ = model.search_previous();
            }
            model.search_status()
        };
        cx.notify();
        status
    }

    /// Match count and current match of the active search.
    #[must_use]
    pub fn search_status(&self) -> SearchStatus {
        self.lock_model().search_status()
    }

    /// Remove the search and its highlights.
    pub fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.lock_model().clear_search();
        cx.notify();
    }

    fn lock_model(&self) -> impl DerefMut<Target = TerminalModel> + '_ {
        self.model.lock()
    }

    /// Choose whether the grid follows the view's bounds or is held (see
    /// [`GridFit`]); a hold ends in one refit, not one per frame.
    pub fn set_grid_fit(&mut self, fit: GridFit, cx: &mut Context<Self>) {
        if self.fit != fit {
            self.fit = fit;
            cx.notify();
        }
    }

    fn flush_pending_resize(&mut self, cx: &mut Context<Self>) {
        let Some(size) = self.geometry.borrow_mut().pending_size.take() else {
            return;
        };
        let changed = {
            let mut model = self.lock_model();
            if model.size() == size {
                false
            } else {
                model.resize(size.columns, size.lines);
                true
            }
        };
        if changed {
            let geometry = self.geometry.borrow();
            cx.emit(TerminalViewEvent::Resized {
                columns: size.columns,
                lines: size.lines,
                cell_width: terminal_pixel_dimension(geometry.cell_width),
                cell_height: terminal_pixel_dimension(geometry.line_height),
            });
        }
    }

    fn scroll(&mut self, scroll: TerminalScroll, cx: &mut Context<Self>) {
        let mut model = self.lock_model();
        let previous = model.display_offset();
        model.scroll(scroll);
        let changed = model.display_offset() != previous;
        drop(model);
        if changed {
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.shift {
            match event.keystroke.key.as_str() {
                "pageup" => {
                    cx.stop_propagation();
                    self.scroll(TerminalScroll::PageUp, cx);
                    return;
                }
                "pagedown" => {
                    cx.stop_propagation();
                    self.scroll(TerminalScroll::PageDown, cx);
                    return;
                }
                "home" => {
                    cx.stop_propagation();
                    self.scroll(TerminalScroll::Top, cx);
                    return;
                }
                "end" => {
                    cx.stop_propagation();
                    self.scroll(TerminalScroll::Bottom, cx);
                    return;
                }
                _ => {}
            }
        }
        // A mapped chord is the user's own command key: it is checked before
        // the key is encoded, and it is never sent as the key.
        if self.accepts_input()
            && let Some(id) = cx
                .try_global::<MappedChords>()
                .and_then(|chords| chords.key_for(&event.keystroke))
                .map(str::to_owned)
        {
            self.dismiss_token(cx);
            cx.stop_propagation();
            cx.emit(TerminalViewEvent::MappedKey(id));
            return;
        }
        let mode = self.lock_model().mode();
        if let Some(bytes) = terminal_key_bytes(&event.keystroke, mode)
            && self.accepts_input()
        {
            self.dismiss_token(cx);
            self.blink.on = true;
            self.lock_model().scroll_to_bottom();
            cx.stop_propagation();
            cx.emit(TerminalViewEvent::Input(bytes));
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let line_height = self.geometry.borrow().line_height;
        let delta = event.delta.pixel_delta(line_height).y;
        // ⌘ or Ctrl with the wheel zooms this terminal, one pixel a notch,
        // whatever the device asked for.
        if open_modifier(event.modifiers, cx) {
            let notches = self.zoom_scroll.push(delta, line_height);
            let steps = i16::try_from(notches.signum()).unwrap_or(0);
            if steps != 0 {
                self.zoom_by(
                    steps * i16::try_from(notches.unsigned_abs().min(8)).unwrap_or(1),
                    cx,
                );
            }
            cx.stop_propagation();
            return;
        }
        let lines = self.scroll.push(delta, line_height);
        if lines == 0 {
            return;
        }
        let mode = self.lock_model().mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !event.modifiers.shift && self.accepts_input() {
            let wheel = if lines > 0 {
                MouseWheel::Up
            } else {
                MouseWheel::Down
            };
            if let Some((column, line, _)) = self.grid_point(event.position)
                && let Some(report) = term_input::mouse_scroll_report(
                    mode,
                    MousePoint { column, line },
                    wheel,
                    report_modifiers(event.modifiers),
                )
            {
                for _ in 0..lines.unsigned_abs().min(MAX_WHEEL_REPORTS) {
                    cx.emit(TerminalViewEvent::Input(report.clone()));
                }
            }
            return;
        }
        self.scroll(TerminalScroll::Delta(lines), cx);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let cell = self.grid_point(event.position);
        let mode = self.lock_model().mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !event.modifiers.shift && self.accepts_input() {
            if let Some((column, line, _)) = cell
                && let Some(report) = button_report(
                    mode,
                    MousePoint { column, line },
                    event.button,
                    true,
                    event.modifiers,
                )
            {
                self.last_reported_cell = Some((column, line));
                cx.emit(TerminalViewEvent::Input(report));
                // The device asked for the mouse, so the click is its: no
                // context menu opens over it (Shift+right-click still does).
                cx.stop_propagation();
            }
            return;
        }
        match event.button {
            MouseButton::Right => {
                cx.stop_propagation();
                if self.settings.right_click == RightClick::Paste && !event.modifiers.shift {
                    cx.emit(TerminalViewEvent::PasteRequested);
                } else {
                    let link = cell.and_then(|(column, line, _)| self.link_at(line, column));
                    let token = match (&link, cell) {
                        (None, Some((x, y, _))) => self.token_target_at(y, x),
                        _ => None,
                    };
                    cx.emit(TerminalViewEvent::ContextMenu {
                        position: event.position,
                        link,
                        token,
                    });
                }
            }
            MouseButton::Middle => {
                if self.settings.middle_click_paste {
                    cx.stop_propagation();
                    cx.emit(TerminalViewEvent::PasteRequested);
                }
            }
            MouseButton::Left => {
                let Some((column, line, side)) = cell else {
                    return;
                };
                // A click on the identifier's card is not what this is; a click on
                // the terminal is the user moving on.
                self.dismiss_token(cx);
                // ⌘-click or Ctrl-click follows a link; a plain click only selects.
                if open_modifier(event.modifiers, cx)
                    && let Some(link) = self.link_at(line, column)
                    && nsn_term::is_openable(&link.url)
                {
                    cx.open_url(&link.url);
                    return;
                }
                let mut model = self.lock_model();
                if event.modifiers.alt {
                    model.select_block(column, line, side);
                } else {
                    model.select_click(
                        column,
                        line,
                        u8::try_from(event.click_count.min(3)).unwrap_or(3),
                        side,
                    );
                }
                drop(model);
                self.selection.dragging = true;
                self.sync_selection(cx);
                cx.notify();
            }
            MouseButton::Navigate(_) => {}
        }
    }

    /// The highlighted stretch at a visible cell of the last painted view.
    fn highlight_at(&self, line: usize, column: usize) -> Option<HighlightSpan> {
        self.snapshot.as_ref()?.highlight_at(line, column).cloned()
    }

    /// The link at a visible cell of the last painted view.
    fn link_at(&self, line: usize, column: usize) -> Option<Link> {
        self.snapshot.as_ref()?.link_at(line, column)
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let mode = self.lock_model().mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !event.modifiers.shift && self.accepts_input() {
            // The device has the mouse, so nothing is a link to open or an
            // identifier to look up.
            let had_highlight = self.highlight_hover.take().is_some();
            if self.hover.take().is_some() || had_highlight {
                cx.notify();
            }
            self.forget_token(cx);
            if let Some((column, line, _)) = self.grid_point(event.position)
                && self.last_reported_cell != Some((column, line))
                && let Some(report) = term_input::mouse_motion_report(
                    mode,
                    MousePoint { column, line },
                    event.pressed_button.and_then(report_button),
                    report_modifiers(event.modifiers),
                )
            {
                self.last_reported_cell = Some((column, line));
                cx.emit(TerminalViewEvent::Input(report));
            }
            return;
        }
        self.follow_pointer(event, cx);
        if !self.selection.dragging || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some((column, line, side)) = self.grid_point(event.position) else {
            return;
        };
        self.lock_model().select_drag(column, line, side);
        self.sync_selection(cx);
        cx.notify();
    }

    /// Track what is under the pointer: the link to underline and name, and
    /// whether the open-link modifier is down.
    fn follow_pointer(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let link = if self.selection.dragging {
            None
        } else {
            self.grid_point(event.position)
                .and_then(|(column, line, _)| self.link_at(line, column))
        };
        let highlight = if self.selection.dragging {
            None
        } else {
            self.grid_point(event.position)
                .and_then(|(column, line, _)| self.highlight_at(line, column))
        };
        let modifier = open_modifier(event.modifiers, cx);
        let token = if link.is_none() && !self.selection.dragging && event.pressed_button.is_none()
        {
            self.grid_point(event.position)
                .and_then(|(column, line, _)| self.token_at(line, column))
        } else {
            None
        };
        if link != self.hover || modifier != self.open_modifier || highlight != self.highlight_hover
        {
            self.hover = link;
            self.highlight_hover = highlight;
            self.open_modifier = modifier;
            cx.notify();
        }
        self.follow_token(token, cx);
    }

    /// Ctrl or ⌘ went down or up. Going down is the tap that dismisses the
    /// identifier's card.
    fn on_modifiers_changed(&mut self, event: &ModifiersChangedEvent, cx: &mut Context<Self>) {
        let modifier = open_modifier(event.modifiers, cx);
        if modifier == self.open_modifier {
            return;
        }
        self.open_modifier = modifier;
        if modifier {
            self.dismiss_token(cx);
        }
        cx.notify();
    }

    /// The identifier at a visible cell, found by the matchers that are on.
    fn token_at(&self, line: usize, column: usize) -> Option<Token> {
        let enrich = &self.settings.enrich;
        if !enrich.enabled {
            return None;
        }
        self.snapshot
            .as_ref()?
            .token_at(line, column, enrich.matchers)
    }

    /// The identifier at a visible cell and where its first row is on the window.
    fn token_target_at(&self, line: usize, column: usize) -> Option<TokenTarget> {
        self.token_at(line, column)
            .map(|token| self.token_target(token))
    }

    /// `token` with where its first row is on the window, as of the last frame.
    #[must_use]
    pub fn token_target(&self, token: Token) -> TokenTarget {
        let geometry = *self.geometry.borrow();
        let columns = self
            .snapshot
            .as_ref()
            .map_or(0, |snapshot| snapshot.columns);
        let (line, start, end) = token.extent.rows(columns).first().copied().unwrap_or((
            token.extent.line,
            token.extent.start,
            token.extent.end,
        ));
        let anchor = Bounds::new(
            point(
                geometry.bounds.origin.x + geometry.cell_width * start,
                geometry.bounds.origin.y + geometry.line_height * line,
            ),
            size(
                geometry.cell_width * (end + 1 - start),
                geometry.line_height,
            ),
        );
        TokenTarget { token, anchor }
    }

    /// The pointer is now over `token`, or over none. A new one is underlined
    /// at once and gets its card after the hover delay, unless the open-link
    /// modifier is down.
    fn follow_token(&mut self, token: Option<Token>, cx: &mut Context<Self>) {
        if token == self.token {
            return;
        }
        let left = self.token_shown;
        self.token = token;
        self.token_shown = false;
        self.token_generation = self.token_generation.wrapping_add(1);
        if left {
            cx.emit(TerminalViewEvent::TokenLeft);
        }
        cx.notify();
        let Some(token) = &self.token else {
            return;
        };
        let enrich = &self.settings.enrich;
        if self.open_modifier || enrich.sources_for(token.kind).is_empty() {
            return;
        }
        if enrich.delay.is_zero() {
            self.show_token(cx);
            return;
        }
        let (generation, delay) = (self.token_generation, enrich.delay);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |view, cx| {
                if view.token_generation == generation {
                    view.show_token(cx);
                }
            });
        })
        .detach();
    }

    /// The delay is up and the pointer is still on the identifier: ask for its card.
    fn show_token(&mut self, cx: &mut Context<Self>) {
        if self.selection.dragging || self.open_modifier || self.token_shown {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.token_shown = true;
        cx.emit(TerminalViewEvent::TokenHover(self.token_target(token)));
    }

    /// The user moved on from the identifier under the pointer (a key, a
    /// click, Ctrl or ⌘): its card closes and it stays quiet.
    fn dismiss_token(&mut self, cx: &mut Context<Self>) {
        self.token_generation = self.token_generation.wrapping_add(1);
        if self.token_shown {
            self.token_shown = false;
            cx.emit(TerminalViewEvent::TokenDismissed);
        }
    }

    /// Nothing is under the pointer any more: the screen changed, or the
    /// device took the mouse.
    fn forget_token(&mut self, cx: &mut Context<Self>) {
        self.follow_token(None, cx);
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let mode = self.lock_model().mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !event.modifiers.shift {
            if let Some((column, line, _)) = self.grid_point(event.position)
                && let Some(report) = button_report(
                    mode,
                    MousePoint { column, line },
                    event.button,
                    false,
                    event.modifiers,
                )
            {
                self.last_reported_cell = Some((column, line));
                cx.emit(TerminalViewEvent::Input(report));
            }
            return;
        }
        if self.selection.dragging {
            self.selection.dragging = false;
            if self.settings.copy_on_select
                && event.button == MouseButton::Left
                && let Some(text) = self.copy_selection()
            {
                cx.emit(TerminalViewEvent::Copied(text));
            }
            self.sync_selection(cx);
            cx.notify();
        }
    }

    fn grid_point(&self, position: Point<Pixels>) -> Option<(usize, usize, SelectionSide)> {
        grid_position(*self.geometry.borrow(), position)
    }
}

impl EventEmitter<TerminalViewEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.flush_pending_resize(cx);
        let (snapshot, terminal_theme) = {
            let mut model = self.lock_model();
            (Rc::new(model.snapshot()), model.theme().clone())
        };
        self.snapshot = Some(Rc::clone(&snapshot));
        let accessibility = TerminalAccessibility::from_snapshot(&snapshot);
        let font_family = self.resolved_font_family.clone();
        let focused = self.cursor_is_filled(window);
        let font_size = px(self.font_size());
        let line_height = font_size * 1.4;
        let geometry = self.geometry.clone();
        // The cursor blinks only while it is the one that shows where typing
        // goes; a hollow cursor stays put.
        self.blink.wanted = focused && snapshot.cursor.is_some_and(|cursor| cursor.blinking);
        self.follow_blink(cx);
        let cursor_visible = self.cursor_is_visible();
        let theme = self.theme;
        let pad_x = px(f32::from(theme.layout.terminal_pad_x));
        let pad_y = px(f32::from(theme.layout.terminal_pad_y));
        let cell = {
            let geometry = self.geometry.borrow();
            (geometry.cell_width, geometry.line_height)
        };

        let root = div()
            .id("terminal")
            .key_context(TERMINAL_CONTEXT)
            .role(accessibility.role)
            .aria_label(accessibility.label)
            .aria_description(accessibility.description)
            .debug_selector(|| "terminal-view".to_owned())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, _window, cx| this.on_key_down(event, cx)))
            .on_scroll(cx.listener(|this, event, _window, cx| this.on_scroll(event, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(TerminalView::on_mouse_down))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(TerminalView::on_mouse_down),
            )
            .on_mouse_down(MouseButton::Right, cx.listener(TerminalView::on_mouse_down))
            .on_mouse_move(cx.listener(|this, event, _window, cx| this.on_mouse_move(event, cx)))
            .on_modifiers_changed(cx.listener(|this, event, _window, cx| {
                this.on_modifiers_changed(event, cx);
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                if !hovered {
                    let had_highlight = this.highlight_hover.take().is_some();
                    if this.hover.take().is_some() || had_highlight {
                        cx.notify();
                    }
                }
                if !hovered {
                    this.forget_token(cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event, _window, cx| this.on_mouse_up(event, cx)),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, event, _window, cx| this.on_mouse_up(event, cx)),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, event, _window, cx| this.on_mouse_up(event, cx)),
            )
            .relative()
            .size_full()
            .overflow_hidden()
            // The padding is painted in the terminal's own background, so the grid
            // seems to float in it. Focus shows as the filled cursor, not a ring
            // (docs/06 §4).
            .bg(gpui_terminal_color(terminal_theme.background))
            .px(pad_x)
            .py(pad_y)
            .child(TerminalElement {
                snapshot,
                theme: terminal_theme.clone(),
                font_family,
                weight: match self.settings.weight {
                    TextWeight::Normal => FontWeight::NORMAL,
                    TextWeight::Bold => FontWeight::BOLD,
                },
                focused,
                cursor_visible,
                hover: self
                    .hover
                    .as_ref()
                    .map(Link::extent)
                    .or_else(|| self.token.as_ref().map(|token| token.extent)),
                entity_id: cx.entity_id(),
                font_size,
                line_height,
                ligatures: self.ligatures,
                fit: self.fit,
                geometry,
            });
        root.children(self.link_overlay(pad_x, pad_y, cell, theme))
            .children(self.highlight_overlay(pad_x, pad_y, cell, theme))
            .children(self.bell_overlay(terminal_theme.foreground))
    }
}

impl TerminalView {
    /// The link's cells, carrying a tooltip with the URL so it is read before
    /// it is opened (`docs/03` §7): one area per row a wrapped link covers.
    fn link_overlay(
        &self,
        pad_x: Pixels,
        pad_y: Pixels,
        cell: (Pixels, Pixels),
        theme: Theme,
    ) -> Vec<impl IntoElement + use<>> {
        let Some(link) = self.hover.as_ref() else {
            return Vec::new();
        };
        let columns = self
            .snapshot
            .as_ref()
            .map_or(0, |snapshot| snapshot.columns);
        let url = SharedString::from(link.url.clone());
        link.rows(columns)
            .into_iter()
            .enumerate()
            .map(|(part, (line, start, end))| {
                let url = url.clone();
                div()
                    .id(("terminal-link", part))
                    .debug_selector(move || {
                        if part == 0 {
                            "terminal-link".to_owned()
                        } else {
                            format!("terminal-link-{part}")
                        }
                    })
                    .absolute()
                    .left(pad_x + cell.0 * start)
                    .top(pad_y + cell.1 * line)
                    .w(cell.0 * (end + 1 - start))
                    .h(cell.1)
                    .when(self.open_modifier, gpui::Styled::cursor_pointer)
                    .tooltip(move |_window, cx| Tooltip::view(url.clone(), theme, cx))
            })
            .collect()
    }

    /// The cells of the highlighted stretch under the pointer, carrying a
    /// tooltip that names the rule. Nothing while a link is under the pointer,
    /// or while the open-link modifier (Ctrl or ⌘) is held, which closes it.
    fn highlight_overlay(
        &self,
        pad_x: Pixels,
        pad_y: Pixels,
        cell: (Pixels, Pixels),
        theme: Theme,
    ) -> Vec<impl IntoElement + use<>> {
        let Some(span) = self
            .highlight_hover
            .as_ref()
            .filter(|_| self.hover.is_none() && self.token.is_none() && !self.open_modifier)
        else {
            return Vec::new();
        };
        let name = SharedString::from(span.rule_name.clone());
        vec![
            div()
                .id("terminal-highlight")
                .debug_selector(|| "terminal-highlight".to_owned())
                .absolute()
                .left(pad_x + cell.0 * span.start)
                .top(pad_y + cell.1 * span.line)
                .w(cell.0 * (span.end + 1 - span.start))
                .h(cell.1)
                .tooltip(move |_window, cx| Tooltip::view(name.clone(), theme, cx)),
        ]
    }

    /// The flash of the visual bell: the terminal's own foreground, faint.
    fn bell_overlay(&self, foreground: nsn_term::Rgb) -> Option<impl IntoElement + use<>> {
        if !self.bell.flashing {
            return None;
        }
        let mut flash = gpui_terminal_color(foreground);
        flash.a = 0.25;
        Some(
            div()
                .debug_selector(|| "terminal-bell".to_owned())
                .absolute()
                .size_full()
                .top_0()
                .left_0()
                .bg(flash),
        )
    }
}

fn report_button(button: MouseButton) -> Option<ReportButton> {
    match button {
        MouseButton::Left => Some(ReportButton::Left),
        MouseButton::Middle => Some(ReportButton::Middle),
        MouseButton::Right => Some(ReportButton::Right),
        MouseButton::Navigate(_) => None,
    }
}

/// The link and card modifier: Ctrl on every platform, plus ⌘ on macOS, as
/// `docs/00` §16 puts it ("Ctrl or ⌘").
fn open_modifier(modifiers: Modifiers, cx: &App) -> bool {
    modifiers.control || modifiers.secondary(cx)
}

fn report_modifiers(modifiers: Modifiers) -> MouseModifiers {
    MouseModifiers {
        shift: modifiers.shift,
        alt: modifiers.alt,
        control: modifiers.control,
    }
}

/// The report for a button press or release, when the device asked for mouse reporting.
fn button_report(
    mode: TermMode,
    point: MousePoint,
    button: MouseButton,
    pressed: bool,
    modifiers: Modifiers,
) -> Option<Vec<u8>> {
    term_input::mouse_button_report(
        mode,
        point,
        report_button(button)?,
        pressed,
        report_modifiers(modifiers),
    )
}

fn terminal_key_bytes(keystroke: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let modifiers = keystroke.modifiers;
    let key = keystroke.key.as_str();
    if modifiers.function || modifiers.platform {
        return None;
    }
    if modifiers.control
        && modifiers.alt
        && let Some(text) = printable_key_text(keystroke)
    {
        return Some(text.as_bytes().to_vec());
    }
    if !modifiers.control
        && !modifiers.alt
        && let Some(bytes) = ordinary_key_bytes(key, modifiers.shift, mode)
    {
        return Some(bytes);
    }
    if modifiers.control && !modifiers.alt {
        match key {
            "backspace" => return Some(vec![8]),
            "space" => return Some(vec![0]),
            _ => {}
        }
        if let Some(byte) = control_key_byte(key) {
            return Some(vec![byte]);
        }
    }
    if modifiers.alt && !modifiers.control {
        match key {
            "enter" => return Some(b"\x1b\r".to_vec()),
            "backspace" => return Some(b"\x1b\x7f".to_vec()),
            _ => {}
        }
    }
    if (modifiers.alt || modifiers.control || modifiers.shift)
        && let Some(bytes) = modified_key_bytes(key, keystroke)
    {
        return Some(bytes);
    }
    if modifiers.alt && key.len() == 1 && key.is_ascii() {
        let mut bytes = vec![0x1b];
        if modifiers.control {
            if let Some(byte) = control_key_byte(key) {
                bytes.push(byte);
                return Some(bytes);
            }
        } else {
            let byte = key.as_bytes()[0];
            bytes.push(if modifiers.shift {
                byte.to_ascii_uppercase()
            } else {
                byte
            });
            return Some(bytes);
        }
    }
    if !modifiers.control
        && (!modifiers.alt || cfg!(target_os = "macos"))
        && let Some(text) = printable_key_text(keystroke)
    {
        return Some(text.as_bytes().to_vec());
    }
    None
}

fn ordinary_key_bytes(key: &str, shift: bool, mode: TermMode) -> Option<Vec<u8>> {
    let application = mode.contains(TermMode::APP_CURSOR);
    let encoded = match (key, shift) {
        ("tab", false) => "\t",
        ("tab", true) => "\x1b[Z",
        ("escape", false) => "\x1b",
        ("enter", false) => "\r",
        ("enter", true) => "\n",
        ("backspace", _) => "\x7f",
        ("insert", false) => "\x1b[2~",
        ("delete", false) => "\x1b[3~",
        ("pageup", false) => "\x1b[5~",
        ("pagedown", false) => "\x1b[6~",
        ("home", false) => {
            if application {
                "\x1bOH"
            } else {
                "\x1b[H"
            }
        }
        ("end", false) => {
            if application {
                "\x1bOF"
            } else {
                "\x1b[F"
            }
        }
        ("up", false) => {
            if application {
                "\x1bOA"
            } else {
                "\x1b[A"
            }
        }
        ("down", false) => {
            if application {
                "\x1bOB"
            } else {
                "\x1b[B"
            }
        }
        ("right", false) => {
            if application {
                "\x1bOC"
            } else {
                "\x1b[C"
            }
        }
        ("left", false) => {
            if application {
                "\x1bOD"
            } else {
                "\x1b[D"
            }
        }
        ("f1", false) => "\x1bOP",
        ("f2", false) => "\x1bOQ",
        ("f3", false) => "\x1bOR",
        ("f4", false) => "\x1bOS",
        ("f5", false) => "\x1b[15~",
        ("f6", false) => "\x1b[17~",
        ("f7", false) => "\x1b[18~",
        ("f8", false) => "\x1b[19~",
        ("f9", false) => "\x1b[20~",
        ("f10", false) => "\x1b[21~",
        ("f11", false) => "\x1b[23~",
        ("f12", false) => "\x1b[24~",
        _ => return None,
    };
    Some(encoded.as_bytes().to_vec())
}

fn modified_key_bytes(key: &str, keystroke: &Keystroke) -> Option<Vec<u8>> {
    let code = terminal_modifier_code(keystroke);
    let encoded = match key {
        "up" => format!("\x1b[1;{code}A"),
        "down" => format!("\x1b[1;{code}B"),
        "right" => format!("\x1b[1;{code}C"),
        "left" => format!("\x1b[1;{code}D"),
        "home" => format!("\x1b[1;{code}H"),
        "end" => format!("\x1b[1;{code}F"),
        "insert" => format!("\x1b[2;{code}~"),
        "delete" => format!("\x1b[3;{code}~"),
        "pageup" => format!("\x1b[5;{code}~"),
        "pagedown" => format!("\x1b[6;{code}~"),
        "f1" => format!("\x1b[1;{code}P"),
        "f2" => format!("\x1b[1;{code}Q"),
        "f3" => format!("\x1b[1;{code}R"),
        "f4" => format!("\x1b[1;{code}S"),
        "f5" => format!("\x1b[15;{code}~"),
        "f6" => format!("\x1b[17;{code}~"),
        "f7" => format!("\x1b[18;{code}~"),
        "f8" => format!("\x1b[19;{code}~"),
        "f9" => format!("\x1b[20;{code}~"),
        "f10" => format!("\x1b[21;{code}~"),
        "f11" => format!("\x1b[23;{code}~"),
        "f12" => format!("\x1b[24;{code}~"),
        _ => return None,
    };
    Some(encoded.into_bytes())
}

fn printable_key_text(keystroke: &Keystroke) -> Option<&str> {
    keystroke
        .key_char
        .as_deref()
        .filter(|text| !text.is_empty() && text.chars().all(|character| !character.is_control()))
}

fn control_key_byte(key: &str) -> Option<u8> {
    if key.len() != 1 || !key.is_ascii() {
        return None;
    }
    match key.as_bytes()[0].to_ascii_lowercase() {
        byte @ b'a'..=b'z' => Some(byte - b'a' + 1),
        b'@' => Some(0),
        b'[' => Some(27),
        b'\\' => Some(28),
        b']' => Some(29),
        b'^' => Some(30),
        b'_' => Some(31),
        b'?' => Some(127),
        _ => None,
    }
}

fn terminal_modifier_code(keystroke: &Keystroke) -> u8 {
    let modifiers = keystroke.modifiers;
    1 + u8::from(modifiers.shift)
        + (u8::from(modifiers.alt) << 1)
        + (u8::from(modifiers.control) << 2)
}

fn has_damage(damage: Damage) -> bool {
    match damage {
        Damage::Full => true,
        Damage::Partial(lines) => !lines.is_empty(),
    }
}

fn grid_position(
    geometry: TerminalGeometry,
    position: Point<Pixels>,
) -> Option<(usize, usize, SelectionSide)> {
    let local = geometry.bounds.localize(&position)?;
    let horizontal = local.x / geometry.cell_width;
    let side = if horizontal.is_finite() && horizontal.fract() >= 0.5 {
        SelectionSide::Right
    } else {
        SelectionSide::Left
    };
    Some((
        grid_coordinate(horizontal),
        grid_coordinate(local.y / geometry.line_height),
        side,
    ))
}

fn fitted_grid(bounds: Bounds<Pixels>, cell_width: Pixels, line_height: Pixels) -> TerminalSize {
    TerminalSize {
        columns: grid_coordinate(bounds.size.width / cell_width).max(2),
        lines: grid_coordinate(bounds.size.height / line_height).max(1),
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn terminal_pixel_dimension(value: Pixels) -> u16 {
    let value = f32::from(value);
    if value.is_finite() {
        value.round().clamp(1., f32::from(u16::MAX)) as u16
    } else {
        1
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
// Rust float-to-integer casts saturate; local coordinates are already nonnegative.
fn grid_coordinate(value: f32) -> usize {
    if value.is_finite() {
        value.floor().max(0.) as usize
    } else {
        0
    }
}

/// The terminal theme of a session that names none: the built-in `default` (or
/// `netstacks-light` in a light UI) on the `bg.content` background, so the
/// terminal and the content area around it read as one surface (`docs/06` §2).
#[must_use]
pub fn default_terminal_theme(theme: &Theme) -> TerminalTheme {
    let content = theme.colors.bg.content;
    let light =
        u32::from(content.red) + u32::from(content.green) + u32::from(content.blue) > 3 * 128;
    let mut terminal = TerminalTheme::builtin(if light { "netstacks-light" } else { "default" })
        .unwrap_or_default();
    let background = nsn_term::Rgb {
        r: content.red,
        g: content.green,
        b: content.blue,
    };
    terminal.background = background;
    terminal.cursor_accent = background;
    terminal
}

fn gpui_terminal_color(color: nsn_term::Rgb) -> Hsla {
    rgb((u32::from(color.r) << 16) | (u32::from(color.g) << 8) | u32::from(color.b)).into()
}

struct TerminalElement {
    snapshot: Rc<ModelSnapshot>,
    theme: TerminalTheme,
    font_family: SharedString,
    weight: FontWeight,
    focused: bool,
    cursor_visible: bool,
    hover: Option<Extent>,
    entity_id: EntityId,
    font_size: Pixels,
    line_height: Pixels,
    ligatures: bool,
    fit: GridFit,
    geometry: Rc<RefCell<TerminalGeometry>>,
}

struct PaintedRun {
    origin: Point<Pixels>,
    line: ShapedLine,
}

impl TerminalElement {
    /// The hovered link's underline: a bar under its cells on each row it covers.
    fn link_underline(
        &self,
        bounds: Bounds<Pixels>,
        cell_width: Pixels,
    ) -> Vec<(Bounds<Pixels>, Hsla)> {
        let color = gpui_terminal_color(self.theme.foreground);
        self.hover
            .as_ref()
            .map_or_default(|extent| extent.rows(self.snapshot.columns))
            .into_iter()
            .map(|(line, start, end)| {
                (
                    Bounds::new(
                        point(
                            bounds.origin.x + cell_width * start,
                            bounds.origin.y + self.line_height * (line + 1) - px(2.),
                        ),
                        size(cell_width * (end + 1 - start), px(1.)),
                    ),
                    color,
                )
            })
            .collect()
    }
}

struct TerminalPaintState {
    backgrounds: Vec<(Bounds<Pixels>, Hsla)>,
    text: Vec<PaintedRun>,
    cursor: Option<(Bounds<Pixels>, Hsla, TerminalCursorShape)>,
    /// The hovered link's underline, one bar per row it covers.
    link_underline: Vec<(Bounds<Pixels>, Hsla)>,
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = TerminalPaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let layout_id = window.request_layout(
            Style {
                size: Size {
                    width: relative(1.).into(),
                    height: relative(1.).into(),
                },
                ..Style::default()
            },
            None,
            cx,
        );
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let features = if self.ligatures {
            FontFeatures::default()
        } else {
            FontFeatures::disable_ligatures()
        };
        let text_system = window.text_system();
        let font = Font {
            family: self.font_family.clone(),
            features,
            weight: self.weight,
            ..Font::default()
        };
        let font_id = text_system.resolve_font(&font);
        let cell_width = text_system
            .advance(font_id, self.font_size, 'M')
            .map_or(self.font_size * 0.6, |advance| advance.width);
        let fitted = fitted_grid(bounds, cell_width, self.line_height);
        let grid_size = match self.geometry.borrow().fitted_size {
            Some(held) if self.fit == GridFit::Hold => held,
            _ => fitted,
        };
        let size_changed = {
            let mut geometry = self.geometry.borrow_mut();
            let size_changed = geometry.fitted_size != Some(grid_size);
            *geometry = TerminalGeometry {
                bounds,
                cell_width,
                line_height: self.line_height,
                fitted_size: Some(grid_size),
                pending_size: size_changed.then_some(grid_size).or(geometry.pending_size),
            };
            size_changed
        };
        if size_changed {
            cx.notify(self.entity_id);
            // A view shown for the first time in this frame (a tab just
            // selected) is not yet tracked by the window, so the notify above
            // does not ask for a frame; the next frame renders it again and
            // applies the new grid size.
            let entity = self.entity_id;
            window.on_next_frame(move |_window, cx| cx.notify(entity));
        }

        let default_background = gpui_terminal_color(self.theme.background);
        let mut backgrounds = Vec::new();
        let mut text = Vec::new();
        for (line_index, line) in self.snapshot.lines.iter().enumerate() {
            for run in &line.runs {
                let origin = run_origin(bounds, cell_width, self.line_height, run, line_index);
                let background = gpui_terminal_color(run.style.background);
                if background != default_background {
                    backgrounds.push((
                        Bounds::new(origin, size(cell_width * run.columns, self.line_height)),
                        background,
                    ));
                }
                if run.text.is_empty() {
                    continue;
                }
                let text_run = text_run(run, &font);
                let shaped = text_system.shape_line(
                    SharedString::from(run.text.clone()),
                    self.font_size,
                    &[text_run],
                    Some(run_force_width(run, cell_width)),
                );
                text.push(PaintedRun {
                    origin,
                    line: shaped,
                });
            }
        }
        let cursor = self
            .snapshot
            .cursor
            .filter(|cursor| cursor.shape != TerminalCursorShape::Hidden && self.cursor_visible)
            .map(|cursor| {
                (
                    cursor_bounds(
                        &self.snapshot,
                        &cursor,
                        bounds,
                        cell_width,
                        self.line_height,
                    ),
                    gpui_terminal_color(self.theme.cursor),
                    focused_cursor_shape(cursor.shape, self.focused),
                )
            });
        let link_underline = self.link_underline(bounds, cell_width);
        TerminalPaintState {
            backgrounds,
            text,
            cursor,
            link_underline,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window.paint_quad(fill(bounds, gpui_terminal_color(self.theme.background)));
            for (background, color) in &prepaint.backgrounds {
                window.paint_quad(fill(*background, *color));
            }
            for run in &prepaint.text {
                let _ = run.line.paint(
                    run.origin,
                    self.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            for (underline, color) in prepaint.link_underline.drain(..) {
                window.paint_quad(fill(underline, color));
            }
            if let Some((cursor_bounds, color, shape)) = prepaint.cursor {
                paint_cursor(cursor_bounds, color, shape, window);
            }
        });
    }
}

fn run_origin(
    bounds: Bounds<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
    run: &RenderRun,
    line_index: usize,
) -> Point<Pixels> {
    point(
        bounds.origin.x + cell_width * run.column,
        bounds.origin.y + line_height * line_index,
    )
}

fn run_force_width(run: &RenderRun, cell_width: Pixels) -> Pixels {
    if run.style.wide {
        cell_width * 2
    } else {
        cell_width
    }
}

fn focused_cursor_shape(shape: TerminalCursorShape, focused: bool) -> TerminalCursorShape {
    match (shape, focused) {
        (TerminalCursorShape::Block, false) => TerminalCursorShape::HollowBlock,
        _ => shape,
    }
}

fn cursor_bounds(
    snapshot: &ModelSnapshot,
    cursor: &CursorSnapshot,
    bounds: Bounds<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
) -> Bounds<Pixels> {
    let wide = snapshot
        .lines
        .get(cursor.line)
        .into_iter()
        .flat_map(|line| &line.runs)
        .any(|run| {
            run.style.wide
                && (run.column..run.column.saturating_add(run.columns)).contains(&cursor.column)
        });
    Bounds::new(
        point(
            bounds.origin.x + cell_width * cursor.column,
            bounds.origin.y + line_height * cursor.line,
        ),
        size(run_force_width_for_cursor(wide, cell_width), line_height),
    )
}

fn run_force_width_for_cursor(wide: bool, cell_width: Pixels) -> Pixels {
    if wide { cell_width * 2 } else { cell_width }
}

fn text_run(run: &RenderRun, font: &Font) -> TextRun {
    let foreground = gpui_terminal_color(run.style.foreground);
    // GPUI has only straight and wavy underlines at this revision; Dotted,
    // Dashed and Double therefore retain their straight-underline fallback.
    let underline = (run.style.underline != TerminalUnderlineStyle::None).then(|| UnderlineStyle {
        color: Some(
            run.style
                .underline_color
                .map_or(foreground, gpui_terminal_color),
        ),
        thickness: px(1.),
        wavy: run.style.underline == TerminalUnderlineStyle::Curly,
    });
    let strikethrough = run.style.strikeout.then(|| StrikethroughStyle {
        color: Some(foreground),
        thickness: px(1.),
    });
    TextRun {
        len: run.text.len(),
        color: foreground,
        background_color: None,
        font: Font {
            // Bold text is a step heavier than the rest, which the Font weight
            // setting may have made bold already.
            weight: match (run.style.bold, font.weight >= FontWeight::BOLD) {
                (true, true) => FontWeight::EXTRA_BOLD,
                (true, false) => FontWeight::BOLD,
                (false, _) => font.weight,
            },
            style: if run.style.italic {
                FontStyle::Italic
            } else {
                font.style
            },
            ..font.clone()
        },
        underline,
        strikethrough,
    }
}

fn paint_cursor(
    bounds: Bounds<Pixels>,
    color: Hsla,
    shape: TerminalCursorShape,
    window: &mut Window,
) {
    match shape {
        TerminalCursorShape::Hidden => {}
        TerminalCursorShape::HollowBlock => {
            window.paint_quad(outline(bounds, color, BorderStyle::default()));
        }
        TerminalCursorShape::Block => {
            let mut translucent = color;
            translucent.a *= 0.4;
            window.paint_quad(fill(bounds, translucent));
        }
        TerminalCursorShape::Underline => {
            let thickness = px(2.);
            window.paint_quad(fill(
                Bounds::new(
                    point(
                        bounds.origin.x,
                        bounds.origin.y + bounds.size.height - thickness,
                    ),
                    size(bounds.size.width, thickness),
                ),
                color,
            ));
        }
        TerminalCursorShape::Beam => {
            window.paint_quad(fill(
                Bounds::new(bounds.origin, size(px(2.), bounds.size.height)),
                color,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_wide_runs_advance_two_cells_and_narrow_runs_keep_grid_width() {
        let mut model = TerminalModel::new(20, 4, 100);
        model.feed("界界x".as_bytes());
        let snapshot = model.snapshot();
        let runs: Vec<_> = snapshot.lines[0]
            .runs
            .iter()
            .filter(|run| !run.text.is_empty())
            .collect();
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].column, 0);
        assert_eq!(runs[1].column, 2);
        assert_eq!(runs[2].column, 4);

        let bounds = Bounds::default();
        let cell_width = px(7.);
        let origins: Vec<_> = runs
            .iter()
            .map(|run| run_origin(bounds, cell_width, px(19.), run, 0).x)
            .collect();
        let widths: Vec<_> = runs
            .iter()
            .map(|run| run_force_width(run, cell_width))
            .collect();
        assert_eq!(origins, [px(0.), px(14.), px(28.)]);
        assert_eq!(widths, [px(14.), px(14.), px(7.)]);
    }

    #[test]
    fn fractional_scroll_accumulates_ten_small_events_into_one_line() {
        let mut accumulator = ScrollAccumulator::default();
        let lines: i32 = (0..10).map(|_| accumulator.push(px(2.), px(19.))).sum();
        assert_eq!(lines, 1);
        assert_eq!(accumulator.push(-px(1.), px(19.)), 0);
    }

    #[test]
    fn pointer_cell_half_selects_left_or_right_for_clicks_and_drags() {
        let geometry = TerminalGeometry {
            bounds: Bounds::new(point(px(10.), px(20.)), size(px(100.), px(38.))),
            cell_width: px(10.),
            line_height: px(19.),
            fitted_size: None,
            pending_size: None,
        };
        assert_eq!(
            grid_position(geometry, point(px(14.9), px(20.))),
            Some((0, 0, SelectionSide::Left))
        );
        assert_eq!(
            grid_position(geometry, point(px(15.), px(20.))),
            Some((0, 0, SelectionSide::Right))
        );
        assert_eq!(
            grid_position(geometry, point(px(24.9), px(39.))),
            Some((1, 1, SelectionSide::Left))
        );
        assert_eq!(
            grid_position(geometry, point(px(25.), px(39.))),
            Some((1, 1, SelectionSide::Right))
        );
    }

    #[test]
    fn block_cursor_tracks_focus_and_covers_a_wide_glyph() {
        assert_eq!(
            focused_cursor_shape(TerminalCursorShape::Block, false),
            TerminalCursorShape::HollowBlock
        );
        assert_eq!(
            focused_cursor_shape(TerminalCursorShape::Block, true),
            TerminalCursorShape::Block
        );
        assert_eq!(
            focused_cursor_shape(TerminalCursorShape::Beam, false),
            TerminalCursorShape::Beam
        );

        let mut model = TerminalModel::new(20, 4, 100);
        model.feed("界\x1b[1;1H".as_bytes());
        let snapshot = model.snapshot();
        let cursor = snapshot.cursor.expect("block cursor snapshot");
        assert_eq!(cursor.column, 0);
        let bounds = cursor_bounds(&snapshot, &cursor, Bounds::default(), px(7.), px(19.));
        assert_eq!(bounds.size, size(px(14.), px(19.)));
    }

    #[test]
    fn sgr_dim_does_not_reduce_text_alpha() {
        let mut model = TerminalModel::new(20, 4, 100);
        model.feed(b"\x1b[2mdim");
        let snapshot = model.snapshot();
        let run = snapshot.lines[0]
            .runs
            .iter()
            .find(|run| run.text == "dim")
            .expect("dim run");
        assert!(run.style.dim);
        let styled = text_run(run, &Font::default());
        assert_eq!(styled.color.a, 1.);
    }

    #[test]
    fn terminal_keys_encode_text_controls_navigation_and_application_cursor() {
        let mut text = Keystroke::parse("a").expect("letter keystroke");
        text.key_char = Some("a".to_owned());
        assert_eq!(
            terminal_key_bytes(&text, TermMode::NONE),
            Some(b"a".to_vec())
        );
        assert_eq!(
            terminal_key_bytes(&Keystroke::parse("enter").expect("enter"), TermMode::NONE),
            Some(b"\r".to_vec())
        );
        assert_eq!(
            terminal_key_bytes(
                &Keystroke::parse("ctrl-c").expect("control"),
                TermMode::NONE
            ),
            Some(vec![3])
        );
        assert_eq!(
            terminal_key_bytes(
                &Keystroke::parse("shift-up").expect("arrow"),
                TermMode::NONE
            ),
            Some(b"\x1b[1;2A".to_vec())
        );
        assert_eq!(
            terminal_key_bytes(
                &Keystroke::parse("up").expect("arrow"),
                TermMode::APP_CURSOR
            ),
            Some(b"\x1bOA".to_vec())
        );
    }
    #[test]
    fn pointer_events_become_reports_only_when_the_device_asked_for_them() {
        let point = MousePoint { column: 4, line: 2 };
        let none = Modifiers::default();
        assert_eq!(
            button_report(TermMode::NONE, point, MouseButton::Left, true, none),
            None
        );
        assert_eq!(
            button_report(
                TermMode::MOUSE_REPORT_CLICK,
                point,
                MouseButton::Left,
                true,
                none
            ),
            Some(b"\x1b[M %#".to_vec())
        );
        assert_eq!(
            button_report(
                TermMode::MOUSE_REPORT_CLICK,
                point,
                MouseButton::Left,
                false,
                none
            ),
            Some(b"\x1b[M#%#".to_vec())
        );
        assert_eq!(
            button_report(
                TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE,
                point,
                MouseButton::Right,
                true,
                Modifiers {
                    control: true,
                    ..Modifiers::default()
                }
            ),
            Some(b"\x1b[<18;5;3M".to_vec())
        );
        assert_eq!(
            button_report(
                TermMode::MOUSE_REPORT_CLICK,
                point,
                MouseButton::Navigate(gpui::NavigationDirection::Back),
                true,
                none
            ),
            None
        );
    }
}
