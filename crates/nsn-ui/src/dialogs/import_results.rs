//! The modal an import of sessions ends with (`docs/11` M2-T15): what was
//! created, and every row or value the import skipped or changed.

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, IntoElement, Render, Subscription,
    Window,
};
use nsn_backend::ImportReport;

use super::DialogEvent;
use crate::tokens::Theme;
use crate::widgets::{Code, Form, Modal, ModalEvent, ModalSize, Tone};

/// The tallest the warnings grow before they scroll, in logical pixels.
const WARNINGS_HEIGHT: f32 = 220.;

/// The results of an import: counts, then the warnings, with a Close button.
pub struct ImportResultsDialog {
    modal: Entity<Modal>,
    report: ImportReport,
    _subscription: Subscription,
}

/// The modal's title for `report`.
#[must_use]
pub fn title(report: &ImportReport) -> &'static str {
    if report.sessions_created == 0 && report.folders_created == 0 {
        "Nothing was imported"
    } else {
        "Import finished"
    }
}

/// How many `noun`s, with the plural when it is not one.
fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

impl ImportResultsDialog {
    /// Build the results of `report`.
    pub fn new(
        report: ImportReport,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let body_report = report.clone();
        let modal = cx.new(|modal_cx| {
            Modal::new(
                "import-results",
                title(&report),
                "Close",
                move |_window, _cx| {
                    let report = &body_report;
                    let mut form = Form::new()
                        .value("Sessions created", report.sessions_created.to_string())
                        .value("Folders created", report.folders_created.to_string());
                    if report.warnings.is_empty() {
                        return form.toned(Tone::Muted, "Nothing was skipped or changed.");
                    }
                    form = form.section(
                        Some(counted(report.warnings.len(), "warning")),
                        Form::new().code(
                            None::<&str>,
                            Code::new(
                                "import-warnings",
                                "Import warnings",
                                report.warnings.join("\n"),
                            )
                            .max_height(WARNINGS_HEIGHT),
                        ),
                    );
                    form
                },
                theme,
                modal_cx,
            )
            .with_size(ModalSize::Medium)
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            |_this, _modal, event: &ModalEvent, _window, cx| {
                if matches!(event, ModalEvent::Dismissed | ModalEvent::Closed) {
                    cx.emit(DialogEvent::Cancelled);
                }
            },
        );
        Self {
            modal,
            report,
            _subscription: subscription,
        }
    }

    /// Show the results. `opener` gets focus back afterwards.
    pub fn open(&self, opener: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.modal
            .update(cx, |modal, modal_cx| modal.open(opener, window, modal_cx));
    }

    /// The modal entity, for the shell's inert page and for tests.
    #[must_use]
    pub fn modal(&self) -> Entity<Modal> {
        self.modal.clone()
    }

    /// What the dialog shows.
    #[must_use]
    pub const fn report(&self) -> &ImportReport {
        &self.report
    }
}

impl EventEmitter<DialogEvent> for ImportResultsDialog {}

impl Render for ImportResultsDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.modal.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_and_counts_say_what_happened() {
        let none = ImportReport::default();
        assert_eq!(title(&none), "Nothing was imported");
        let some = ImportReport {
            sessions_created: 1,
            ..ImportReport::default()
        };
        assert_eq!(title(&some), "Import finished");
        assert_eq!(counted(1, "warning"), "1 warning");
        assert_eq!(counted(2, "warning"), "2 warnings");
    }
}
