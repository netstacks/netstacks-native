//! The slider (`docs/11` M2-T8, `docs/06` §10): a focusable `role="slider"`
//! track with a thumb, shared by every feature that picks a value on a range.
//!
//! A click or a drag on the track moves the thumb there. The arrow keys move
//! by the owner's step (`Left` and `Down` back, `Right` and `Up` forward),
//! `PageUp` and `PageDown` by its page, Home to the start and End to the end, as the platform
//! sliders and the ARIA slider pattern do. Each move the user makes emits
//! [`SliderEvent::Changed`]; the owner moving the thumb to follow something
//! else ([`Slider::show_position`]) emits nothing.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Bounds, Context, DragMoveEvent, EventEmitter, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, Render, Role, SharedString, Window, canvas, div, prelude::*, px,
    relative,
};

use super::gpui_color;
use crate::tokens::Theme;

/// What a slider drag carries; it draws nothing under the pointer.
#[derive(Clone, Copy)]
struct SliderDrag;

impl Render for SliderDrag {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// What a [`Slider`] reports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SliderEvent {
    /// The user moved the thumb to this position, within `0..=max`.
    Changed(u64),
}

/// A horizontal track from 0 to `max` with a thumb at the position.
pub struct Slider {
    id: SharedString,
    name: SharedString,
    position: u64,
    max: u64,
    step: u64,
    page: u64,
    theme: Theme,
    focus: FocusHandle,
    disabled: bool,
    /// Where the track was drawn, for turning a click into a position.
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl Slider {
    /// A slider named `name` (its accessible name) at 0 of `max`. `step` and
    /// `page` are what the arrow keys and `PageUp` and `PageDown` move, in the
    /// same unit as the position.
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        max: u64,
        step: u64,
        page: u64,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            position: 0,
            max,
            step: step.max(1),
            page: page.max(1),
            theme,
            focus: cx.focus_handle(),
            disabled: false,
            bounds: Rc::new(Cell::new(Bounds::default())),
        }
    }

    /// The position.
    #[must_use]
    pub const fn position(&self) -> u64 {
        self.position
    }

    /// The keyboard focus of the track.
    #[must_use]
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Show `position` without reporting it: the owner follows something that
    /// moves on its own, such as a playing recording.
    pub fn show_position(&mut self, position: u64, cx: &mut Context<Self>) {
        let position = position.min(self.max);
        if position != self.position {
            self.position = position;
            cx.notify();
        }
    }

    /// Grey the slider out, or bring it back: a disabled slider ignores the
    /// pointer and the keys.
    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled != disabled {
            self.disabled = disabled;
            cx.notify();
        }
    }

    /// Move the thumb as the user asked, and report it.
    fn move_to(&mut self, position: u64, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        self.position = position.min(self.max);
        cx.emit(SliderEvent::Changed(self.position));
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let position = self.position;
        let target = match event.keystroke.key.as_str() {
            "left" | "down" => position.saturating_sub(self.step),
            "right" | "up" => position.saturating_add(self.step),
            "pagedown" => position.saturating_sub(self.page),
            "pageup" => position.saturating_add(self.page),
            "home" => 0,
            "end" => self.max,
            _ => return,
        };
        cx.stop_propagation();
        self.move_to(target, cx);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.move_to_point(event.position, cx);
    }

    fn on_drag_move(&mut self, event: &DragMoveEvent<SliderDrag>, cx: &mut Context<Self>) {
        self.move_to_point(event.event.position, cx);
    }

    /// Move the thumb under `point`, clamped to the track.
    fn move_to_point(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        let bounds = self.bounds.get();
        let width = f32::from(bounds.size.width);
        if width <= 0. {
            return;
        }
        let fraction = (f32::from(point.x - bounds.origin.x) / width).clamp(0., 1.);
        self.move_to(scale(self.max, fraction), cx);
    }
}

/// `fraction` (0 to 1) of `max`, to the nearest whole unit.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
// The permille is in 0..=1000 by the clamp, so the cast is exact.
fn scale(max: u64, fraction: f32) -> u64 {
    let permille = (fraction.clamp(0., 1.) * 1_000.).round() as u64;
    max.saturating_mul(permille) / 1_000
}

/// How far along `max` the `position` is, from 0 to 1.
fn fraction(position: u64, max: u64) -> f32 {
    if max == 0 {
        return 0.;
    }
    let permille = u16::try_from(position.min(max).saturating_mul(1_000) / max).unwrap_or(1_000);
    f32::from(permille) / 1_000.
}

impl EventEmitter<SliderEvent> for Slider {}

impl Render for Slider {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let colors = theme.colors;
        let along = fraction(self.position, self.max);
        let focused = self.focus.is_focused(window);
        let bounds = Rc::clone(&self.bounds);
        let height = px(f32::from(theme.spacing.space_4));
        let track = px(4.);
        let thumb = px(f32::from(theme.spacing.space_3));
        let name = self.name.clone();
        div()
            .id(self.id.clone())
            .debug_selector({
                let id = self.id.clone();
                move || id.to_string()
            })
            .role(Role::Slider)
            .aria_label(name)
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(u64_value(self.max))
            .aria_numeric_value(u64_value(self.position))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, _window, cx| this.on_key_down(event, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(Slider::on_mouse_down))
            .on_drag(SliderDrag, |_drag, _offset, _window, cx| {
                cx.new(|_| SliderDrag)
            })
            .on_drag_move(cx.listener(|this, event, _window, cx| this.on_drag_move(event, cx)))
            .relative()
            .h(height)
            .w_full()
            .min_w(px(80.))
            .when(!self.disabled, gpui::Styled::cursor_pointer)
            .when(self.disabled, |slider| slider.opacity(0.5))
            // The ring is an outline over the track: the slider has no fill of
            // its own, so a spread shadow would paint over it as a solid pill,
            // and a border of its own would narrow the track.
            .when(focused, |slider| {
                slider.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(f32::from(theme.radius.capsule)))
                        .border(px(f32::from(theme.focus.width)))
                        .border_color(gpui_color(theme.focus.color)),
                )
            })
            .child(
                div()
                    .absolute()
                    .top((height - track) / 2.)
                    .left_0()
                    .right_0()
                    .h(track)
                    .rounded(track / 2.)
                    .bg(gpui_color(colors.bg.selected)),
            )
            .child(
                div()
                    .absolute()
                    .top((height - track) / 2.)
                    .left_0()
                    .h(track)
                    .w(relative(along))
                    .rounded(track / 2.)
                    .bg(gpui_color(colors.brand)),
            )
            .child(
                // The thumb's centre sits on the position.
                div()
                    .absolute()
                    .top((height - thumb) / 2.)
                    .left(relative(along))
                    .ml(-thumb / 2.)
                    .size(thumb)
                    .rounded(thumb / 2.)
                    .bg(gpui_color(colors.brand)),
            )
            .child(
                canvas(
                    |_bounds, _window, _cx| (),
                    move |drawn, (), _window, _cx| bounds.set(drawn),
                )
                .absolute()
                .size_full(),
            )
    }
}

/// A position as the accessibility tree's number.
#[allow(clippy::cast_precision_loss)]
// Positions are milliseconds of a recording; far below 2^52, so exact.
const fn u64_value(value: u64) -> f64 {
    value as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractions_and_scales_round_trip_at_the_ends() {
        assert!((fraction(0, 90_000)).abs() < f32::EPSILON);
        assert!((fraction(90_000, 90_000) - 1.).abs() < f32::EPSILON);
        assert!((fraction(45_000, 90_000) - 0.5).abs() < f32::EPSILON);
        assert!((fraction(5, 0)).abs() < f32::EPSILON, "an empty track");
        assert_eq!(scale(90_000, 0.), 0);
        assert_eq!(scale(90_000, 1.), 90_000);
        assert_eq!(scale(90_000, 0.5), 45_000);
        assert_eq!(scale(90_000, 2.), 90_000, "clamped");
    }
}
