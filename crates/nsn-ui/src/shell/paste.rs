//! Paste presets in the window (`docs/11` M2-T13): the preset picker of the
//! paste review, and which preset a paste starts on.
//!
//! The review is mandatory for any line break (`docs/03` §7); a preset only
//! chooses how the text is cleaned before it goes. The picker is hidden when
//! the backend keeps no presets, and the text then goes as copied.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{AppContext, Context, Entity, FocusHandle, Focusable, Window};
use nsn_core::PastePreset;
use nsn_term::{PasteStep, apply_steps, paste_line_count};

use super::ShellView;
use crate::paste_presets_source::PastePresetsSource;
use crate::tokens::Theme;
use crate::widgets::{Code, Field, Form, Modal, ModalSize, Picker, PickerOption, Tone};

/// The paste presets a window knows, and where they are read from.
pub(super) struct PresetState {
    source: Rc<dyn PastePresetsSource>,
    presets: Vec<PastePreset>,
}

/// The paste the review modal is showing: the clipboard text, the preset
/// applied to it and the tab it will go to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PasteReview {
    /// The clipboard text as copied.
    pub text: String,
    /// The presets the picker offers. Empty when the backend keeps none.
    pub presets: Vec<PastePreset>,
    /// The id of the preset applied now, if any.
    pub preset: Option<String>,
    /// The lines the command warning would stop, each with why. Empty when none.
    pub findings: Vec<String>,
    /// Whether any finding is a dangerous command.
    pub dangerous: bool,
    pub(super) tab: u64,
}

impl PasteReview {
    pub(super) fn new(text: String, tab: u64, (findings, dangerous): (Vec<String>, bool)) -> Self {
        Self {
            text,
            presets: Vec::new(),
            preset: None,
            findings,
            dangerous,
            tab,
        }
    }

    /// Offer `presets` and start on Raw, when the backend has it.
    pub(super) fn with_presets(mut self, presets: Vec<PastePreset>) -> Self {
        self.preset = presets
            .iter()
            .find(|preset| preset.id == PastePreset::RAW_ID)
            .map(|preset| preset.id.clone());
        self.presets = presets;
        self
    }

    /// The preset applied now.
    #[must_use]
    pub fn selected(&self) -> Option<&PastePreset> {
        let id = self.preset.as_ref()?;
        self.presets.iter().find(|preset| &preset.id == id)
    }

    /// The text that will be sent, after the selected preset's steps.
    #[must_use]
    pub fn cleaned(&self) -> String {
        self.selected().map_or_else(
            || self.text.clone(),
            |preset| apply_steps(&self.text, &steps_of(preset)),
        )
    }

    /// The number of lines in [`PasteReview::cleaned`].
    #[must_use]
    pub fn line_count(&self) -> usize {
        paste_line_count(&self.cleaned())
    }
}

/// The steps a preset runs. An id this build does not know is skipped.
fn steps_of(preset: &PastePreset) -> Vec<PasteStep> {
    preset
        .steps
        .iter()
        .filter_map(|id| PasteStep::from_id(id))
        .collect()
}

/// The picker of the review, with no options until a review opens.
pub(super) fn build_picker(theme: Theme, cx: &mut Context<ShellView>) -> Entity<Picker> {
    cx.new(|picker_cx| {
        Picker::new(
            "paste-preset",
            "Preset",
            vec![PickerOption::new("", "Raw")],
            "",
            theme,
            picker_cx,
        )
    })
}

/// The paste-review modal: the summary, the command warning's findings, the
/// preset picker and the text as it will be sent.
pub(super) fn build_modal(
    theme: Theme,
    review: &Rc<RefCell<Option<PasteReview>>>,
    picker: &Entity<Picker>,
    fallback: &FocusHandle,
    cx: &mut Context<ShellView>,
) -> Entity<Modal> {
    let (body_review, body_picker) = (review.clone(), picker.clone());
    cx.new(|modal_cx| {
        Modal::alert(
            "paste-review",
            "Paste review",
            "Cancel",
            "Paste",
            move |_window, _cx| body(&body_review, &body_picker),
            theme,
            modal_cx,
        )
        .with_size(ModalSize::Medium)
        .with_description("Review multi-line text before it is sent to the terminal")
        .with_fallback_focus(fallback)
    })
}

fn body(review: &Rc<RefCell<Option<PasteReview>>>, picker: &Entity<Picker>) -> Form {
    let Some(current) = review.borrow().clone() else {
        return Form::new();
    };
    let lines = current.line_count();
    let summary = if lines == 1 {
        "1 line".to_owned()
    } else {
        format!("{lines} lines")
    };
    let mut body = Form::new().status("paste-review-lines", Tone::Muted, summary);
    if !current.findings.is_empty() {
        let tone = if current.dangerous {
            Tone::Danger
        } else {
            Tone::Warning
        };
        body = body.toned(tone, "The command warning would stop these lines:");
        for finding in &current.findings {
            body = body.toned(tone, format!("\u{2022} {finding}"));
        }
    }
    if let Some(preset) = current.selected() {
        body = body.field(Field::new("Preset", picker.clone()).help(describe(preset)));
    }
    body.code(
        None::<gpui::SharedString>,
        Code::new("paste-review-text", "Text to paste", current.cleaned()).max_height(320.),
    )
}

/// What a preset does, in the steps' words.
fn describe(preset: &PastePreset) -> String {
    let steps = steps_of(preset)
        .into_iter()
        .map(PasteStep::label)
        .collect::<Vec<_>>();
    if steps.is_empty() {
        "Pasted as copied.".to_owned()
    } else {
        steps.join(", ")
    }
}

impl ShellView {
    /// Give the window paste presets: they are read now and again whenever the
    /// settings window changes them.
    ///
    /// Call it once, right after [`ShellView::new`], only when the backend
    /// keeps paste presets.
    pub fn set_paste_presets_source(
        &mut self,
        source: Rc<dyn PastePresetsSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paste_presets = Some(PresetState {
            source,
            presets: Vec::new(),
        });
        self.reload_paste_presets(window, cx);
    }

    /// Read the presets again.
    pub(super) fn reload_paste_presets(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(state) = &self.paste_presets else {
            return;
        };
        let reply = state.source.list();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(presets)) = reply.await else {
                return;
            };
            let _ = this.update(cx, |shell, _cx| {
                if let Some(state) = shell.paste_presets.as_mut() {
                    state.presets = presets;
                }
            });
        })
        .detach();
    }

    /// Open the review of `text` going to tab `tab`, on Raw.
    pub(super) fn open_paste_review(
        &mut self,
        tab: u64,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = self.terminal(tab) else {
            return;
        };
        let findings = self.paste_findings(tab, &text);
        let presets = self
            .paste_presets
            .as_ref()
            .map_or_else(Vec::new, |state| state.presets.clone());
        let review = PasteReview::new(text, tab, findings).with_presets(presets);
        self.show_preset_picker(&review, window, cx);
        *self.paste_review.borrow_mut() = Some(review);
        let opener = terminal.read(cx).focus_handle(cx);
        self.paste_modal
            .update(cx, |modal, modal_cx| modal.open(&opener, window, modal_cx));
        cx.notify();
    }

    /// Fill the picker with `review`'s presets, and take it out of the tab
    /// order when there are none.
    fn show_preset_picker(
        &self,
        review: &PasteReview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = review
            .presets
            .iter()
            .map(|preset| PickerOption::new(preset.id.clone(), preset.name.clone()))
            .collect();
        let selected = review.preset.clone().unwrap_or_default();
        self.paste_picker.update(cx, |picker, picker_cx| {
            picker.set_options(options, window, picker_cx);
            picker.set_selected(&selected, picker_cx);
        });
        let handles = review
            .selected()
            .map(|_| self.paste_picker.read(cx).focus_handle(cx));
        self.paste_modal.update(cx, |modal, modal_cx| {
            modal.set_body_actions(handles, modal_cx);
        });
    }

    /// The user chose the preset `id` in the review: apply it to the preview.
    pub(super) fn choose_paste_preset(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(review) = self.paste_review.borrow_mut().as_mut() {
            review.preset = Some(id.to_owned());
        }
        self.paste_modal
            .update(cx, |_modal, modal_cx| modal_cx.notify());
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preset(id: &str, steps: &[&str]) -> PastePreset {
        PastePreset {
            id: id.to_owned(),
            name: id.to_owned(),
            steps: steps.iter().map(|item| (*item).to_owned()).collect(),
            built_in: false,
        }
    }

    #[test]
    fn a_review_starts_on_raw_and_cleans_with_the_selected_preset() {
        let ios = preset(
            "ios",
            &[
                "strip-trailing-ws",
                "collapse-blank-lines",
                "strip-comments",
            ],
        );
        let mut review =
            PasteReview::new("! note\nhostname r1  \n".to_owned(), 1, (Vec::new(), false))
                .with_presets(vec![ios, preset("raw", &[])]);
        assert_eq!(review.preset.as_deref(), Some("raw"));
        assert_eq!(review.cleaned(), "! note\nhostname r1  \n");
        review.preset = Some("ios".to_owned());
        assert_eq!(review.cleaned(), "hostname r1");
        assert_eq!(review.line_count(), 1);
    }

    #[test]
    fn with_no_presets_the_text_goes_as_copied() {
        let none = PasteReview::new("a  \nb\n".to_owned(), 1, (Vec::new(), false));
        assert_eq!(none.preset, None);
        assert_eq!(none.cleaned(), "a  \nb\n");
        let without_raw = none.with_presets(vec![preset("ios", &["strip-trailing-ws"])]);
        assert_eq!(without_raw.preset, None);
        assert_eq!(without_raw.cleaned(), "a  \nb\n");
    }
}
