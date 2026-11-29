//! Snapshot-backed terminal rendering and local pointer selection.

use std::cell::RefCell;
use std::panic::Location;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};

use gpui::{
    App, BorderStyle, Bounds, ContentMask, Context, Element, ElementId, FocusHandle, Focusable,
    Font, FontFeatures, FontStyle, FontWeight, GlobalElementId, Hsla, InspectorElementId,
    KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Render, Role, ScrollEvent, ShapedLine, SharedString, Size, StrikethroughStyle, Style,
    TextAlign, TextRun, UnderlineStyle, Window, div, fill, outline, point, prelude::*, px,
    relative, rgb, size,
};
use nsn_term::{
    CursorShape as TerminalCursorShape, Damage, RenderRun, Scroll as TerminalScroll, TermMode,
    TerminalModel, TerminalSnapshot as ModelSnapshot, TerminalTheme,
    UnderlineStyle as TerminalUnderlineStyle,
};

use crate::tokens::{Color, Theme};
use crate::views::select_font_family;

#[derive(Clone, Copy, Debug)]
struct TerminalGeometry {
    bounds: Bounds<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
}

impl Default for TerminalGeometry {
    fn default() -> Self {
        Self {
            bounds: Bounds::default(),
            cell_width: px(1.),
            line_height: px(1.),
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

/// A terminal viewport that renders owned [`nsn_term`] snapshots.
///
/// Feeding and resizing are explicit operations so neither happens in [`Render::render`].
/// Call [`TerminalView::notify_damage`] after mutating a shared model elsewhere.
pub struct TerminalView {
    model: Arc<Mutex<TerminalModel>>,
    theme: Theme,
    focus: FocusHandle,
    geometry: Rc<RefCell<TerminalGeometry>>,
    selecting: bool,
    ligatures: bool,
}

impl TerminalView {
    /// Create a view owning a terminal model.
    #[must_use]
    pub fn new(model: TerminalModel, theme: Theme, cx: &mut Context<Self>) -> Self {
        Self::from_shared(Arc::new(Mutex::new(model)), theme, cx)
    }

    /// Create a view over the shared model used by a session task.
    #[must_use]
    pub fn from_shared(
        model: Arc<Mutex<TerminalModel>>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            model,
            theme,
            focus: cx.focus_handle(),
            geometry: Rc::new(RefCell::new(TerminalGeometry::default())),
            selecting: false,
            ligatures: false,
        }
    }

    /// Return the shared model for integration with a session feed task.
    #[must_use]
    pub fn model(&self) -> Arc<Mutex<TerminalModel>> {
        self.model.clone()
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

    /// Copy the current local selection as plain text.
    #[must_use]
    pub fn copy_selection(&self) -> Option<String> {
        self.lock_model().copy_selection()
    }

    fn lock_model(&self) -> MutexGuard<'_, TerminalModel> {
        self.model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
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
        if !event.keystroke.modifiers.shift {
            return;
        }
        match event.keystroke.key.as_str() {
            "pageup" => self.scroll(TerminalScroll::PageUp, cx),
            "pagedown" => self.scroll(TerminalScroll::PageDown, cx),
            "home" => self.scroll(TerminalScroll::Top, cx),
            "end" => self.scroll(TerminalScroll::Bottom, cx),
            _ => {}
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let line_height = self.geometry.borrow().line_height;
        let delta = event.delta.pixel_delta(line_height).y;
        if delta > px(0.) {
            let lines = scroll_lines(delta, line_height);
            self.scroll(TerminalScroll::Delta(lines), cx);
        } else if delta < px(0.) {
            let lines = scroll_lines(-delta, line_height);
            self.scroll(TerminalScroll::Delta(-lines), cx);
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let Some((column, line)) = self.grid_point(event.position) else {
            return;
        };
        let mut model = self.lock_model();
        if model.mode().intersects(TermMode::MOUSE_MODE) {
            return;
        }
        model.select_click(
            column,
            line,
            u8::try_from(event.click_count.min(3)).unwrap_or(3),
        );
        drop(model);
        self.selecting = true;
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some((column, line)) = self.grid_point(event.position) else {
            return;
        };
        self.lock_model().select_drag(column, line);
        cx.notify();
    }

    fn on_mouse_up(&mut self, _event: &MouseUpEvent, cx: &mut Context<Self>) {
        if self.selecting {
            self.selecting = false;
            cx.notify();
        }
    }

    fn grid_point(&self, position: Point<Pixels>) -> Option<(usize, usize)> {
        let geometry = *self.geometry.borrow();
        let local = geometry.bounds.localize(&position)?;
        Some((
            grid_coordinate(local.x / geometry.cell_width),
            grid_coordinate(local.y / geometry.line_height),
        ))
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (snapshot, terminal_theme) = {
            let mut model = self.lock_model();
            (model.snapshot(), model.theme().clone())
        };
        let accessibility = TerminalAccessibility::from_snapshot(&snapshot);
        let focus_color = gpui_token_color(self.theme.focus.color);
        let unfocused_color = gpui_token_color(self.theme.colors.bg.app);
        let font_families = self.theme.typography.font_mono;
        let font_size = px(f32::from(self.theme.typography.body));
        let line_height = font_size * 1.4;
        let geometry = self.geometry.clone();

        div()
            .id("terminal")
            .role(accessibility.role)
            .aria_label(accessibility.label)
            .aria_description(accessibility.description)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, _window, cx| this.on_key_down(event, cx)))
            .on_scroll(cx.listener(|this, event, _window, cx| this.on_scroll(event, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(TerminalView::on_mouse_down))
            .on_mouse_move(cx.listener(|this, event, _window, cx| this.on_mouse_move(event, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event, _window, cx| this.on_mouse_up(event, cx)),
            )
            .relative()
            .size_full()
            .overflow_hidden()
            .border(px(f32::from(self.theme.focus.width)))
            .border_color(unfocused_color)
            .focus(move |style| style.border_color(focus_color))
            .child(TerminalElement::new(
                snapshot,
                terminal_theme,
                font_families,
                font_size,
                line_height,
                self.ligatures,
                geometry,
            ))
    }
}

fn has_damage(damage: Damage) -> bool {
    match damage {
        Damage::Full => true,
        Damage::Partial(lines) => !lines.is_empty(),
    }
}

#[allow(clippy::cast_possible_truncation)] // The explicit clamp bounds this pixel-derived cast.
fn scroll_lines(delta: Pixels, line_height: Pixels) -> i32 {
    let lines = delta / line_height;
    if !lines.is_finite() {
        return 0;
    }
    lines.round().clamp(1., 1_000_000.) as i32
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

fn gpui_token_color(color: Color) -> Hsla {
    gpui::rgba(
        (u32::from(color.red) << 24)
            | (u32::from(color.green) << 16)
            | (u32::from(color.blue) << 8)
            | u32::from(color.alpha),
    )
    .into()
}

fn gpui_terminal_color(color: nsn_term::Rgb) -> Hsla {
    rgb((u32::from(color.r) << 16) | (u32::from(color.g) << 8) | u32::from(color.b)).into()
}

struct TerminalElement {
    snapshot: ModelSnapshot,
    theme: TerminalTheme,
    font_families: &'static [&'static str],
    font_size: Pixels,
    line_height: Pixels,
    ligatures: bool,
    geometry: Rc<RefCell<TerminalGeometry>>,
}

impl TerminalElement {
    fn new(
        snapshot: ModelSnapshot,
        theme: TerminalTheme,
        font_families: &'static [&'static str],
        font_size: Pixels,
        line_height: Pixels,
        ligatures: bool,
        geometry: Rc<RefCell<TerminalGeometry>>,
    ) -> Self {
        Self {
            snapshot,
            theme,
            font_families,
            font_size,
            line_height,
            ligatures,
            geometry,
        }
    }
}

struct PaintedRun {
    origin: Point<Pixels>,
    line: ShapedLine,
}

struct TerminalPaintState {
    backgrounds: Vec<(Bounds<Pixels>, Hsla)>,
    text: Vec<PaintedRun>,
    cursor: Option<(Bounds<Pixels>, Hsla, TerminalCursorShape)>,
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
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let features = if self.ligatures {
            FontFeatures::default()
        } else {
            FontFeatures::disable_ligatures()
        };
        let text_system = window.text_system();
        let available_fonts = text_system.all_font_names();
        let font_family =
            select_font_family(self.font_families, &available_fonts).unwrap_or("monospace");
        let font = Font {
            family: SharedString::from(font_family),
            features,
            ..Font::default()
        };
        let font_id = text_system.resolve_font(&font);
        let cell_width = text_system
            .advance(font_id, self.font_size, 'M')
            .map_or(self.font_size * 0.6, |advance| advance.width);
        self.geometry.replace(TerminalGeometry {
            bounds,
            cell_width,
            line_height: self.line_height,
        });

        let default_background = gpui_terminal_color(self.theme.background);
        let mut backgrounds = Vec::new();
        let mut text = Vec::new();
        for (line_index, line) in self.snapshot.lines.iter().enumerate() {
            for run in &line.runs {
                let origin = point(
                    bounds.origin.x + cell_width * run.column,
                    bounds.origin.y + self.line_height * line_index,
                );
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
                    Some(cell_width),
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
            .filter(|cursor| cursor.shape != TerminalCursorShape::Hidden)
            .map(|cursor| {
                (
                    Bounds::new(
                        point(
                            bounds.origin.x + cell_width * cursor.column,
                            bounds.origin.y + self.line_height * cursor.line,
                        ),
                        size(cell_width, self.line_height),
                    ),
                    gpui_terminal_color(self.theme.cursor),
                    cursor.shape,
                )
            });
        TerminalPaintState {
            backgrounds,
            text,
            cursor,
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
            if let Some((cursor_bounds, color, shape)) = prepaint.cursor {
                paint_cursor(cursor_bounds, color, shape, window);
            }
        });
    }
}

fn text_run(run: &RenderRun, font: &Font) -> TextRun {
    let mut foreground = gpui_terminal_color(run.style.foreground);
    if run.style.dim {
        foreground.a *= 0.7;
    }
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
            weight: if run.style.bold {
                FontWeight::BOLD
            } else {
                font.weight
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
