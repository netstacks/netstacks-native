//! The modal an import of sessions ends with (`docs/11` M2-T15): what was
//! created, and every row or value the import skipped or changed.

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, IntoElement, Render, Subscription,
    Window,
};
use nsn_backend::ImportReport;

use super::DialogEvent;
use crate::host_key_source::KnownHostsOutcome;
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
pub(crate) fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

/// The body of the results: what was created, then every warning. The Import
/// dialog shows the same body as its last step.
pub(crate) fn results_form(report: &ImportReport) -> Form {
    let form = Form::new()
        .value("Sessions created", report.sessions_created.to_string())
        .value("Folders created", report.folders_created.to_string());
    if report.warnings.is_empty() {
        return form.toned(Tone::Muted, "Nothing was skipped or changed.");
    }
    form.section(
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
    )
}

/// The body of what importing a `known_hosts` file did: the counts, then what
/// was left out.
pub(crate) fn known_hosts_form(outcome: &KnownHostsOutcome) -> Form {
    let form = Form::new()
        .value("Keys trusted", outcome.added.to_string())
        .value("Already trusted", outcome.already_trusted.to_string())
        .value("Hashed hosts skipped", outcome.hashed.to_string());
    let form = if outcome.hashed > 0 {
        form.help(
            "A hashed host cannot be turned back into a name, so its key cannot be trusted by name. Connect to it once and accept its key.",
        )
    } else {
        form
    };
    with_warnings(form, &outcome.warnings)
}

fn with_warnings(form: Form, warnings: &[String]) -> Form {
    if warnings.is_empty() {
        return form;
    }
    form.section(
        Some(counted(warnings.len(), "warning")),
        Form::new().code(
            None::<&str>,
            Code::new(
                "known-hosts-warnings",
                "Import warnings",
                warnings.join("\n"),
            )
            .max_height(WARNINGS_HEIGHT),
        ),
    )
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
                move |_window, _cx| results_form(&body_report),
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
