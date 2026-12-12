//! Broadcast Command's words and files (`docs/11` M2-T12): the dialog's
//! title and target list, the timeout choices, and the report that **Copy
//! All** and **Export Results…** write. Pure functions over the backend's
//! results, so each is tested without a window.

use std::fmt::Write as _;

use nsn_core::{BulkOutcome, BulkResult};

/// The timeouts the dialog offers, in seconds.
pub const TIMEOUTS: [u64; 4] = [10, 30, 60, 120];

/// The timeout the dialog starts with, in seconds.
pub const DEFAULT_TIMEOUT: u64 = 30;

/// How many targets the dialog names before "+n more".
pub const LISTED_TARGETS: usize = 5;

/// The title of the dialog for `count` targets.
#[must_use]
pub fn dialog_title(count: usize) -> String {
    format!(
        "Broadcast Command to {count} Session{}",
        if count == 1 { "" } else { "s" }
    )
}

/// The lines the dialog lists for `names`: the first [`LISTED_TARGETS`] as
/// bullets, and "+n more" for the rest.
#[must_use]
pub fn listing(names: &[String]) -> (Vec<String>, Option<String>) {
    let shown = names.len().min(LISTED_TARGETS);
    let bullets = names[..shown]
        .iter()
        .map(|name| format!("\u{2022} {name}"))
        .collect();
    let more = names.len() - shown;
    (bullets, (more > 0).then(|| format!("+{more} more")))
}

/// The word for how a target ended.
#[must_use]
pub const fn status_label(outcome: &BulkOutcome) -> &'static str {
    match outcome {
        BulkOutcome::Success => "Success",
        BulkOutcome::Error(_) => "Error",
        BulkOutcome::Timeout => "Timeout",
        BulkOutcome::AuthFailed => "Auth failed",
    }
}

/// A target that did not run, with why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    /// The session's name.
    pub name: String,
    /// Why it did not run.
    pub reason: String,
}

/// Everything one Broadcast Command did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// The command line that was sent.
    pub command: String,
    /// When it was sent, as ISO 8601 UTC.
    pub executed: String,
    /// The finished targets, in the order they finished.
    pub results: Vec<BulkResult>,
    /// Targets Session Guard held in Enforce mode.
    pub held: Vec<Skipped>,
    /// Targets that cannot take a command.
    pub excluded: Vec<Skipped>,
}

impl Report {
    /// How many targets succeeded and how many ended any other way.
    #[must_use]
    pub fn counts(&self) -> (usize, usize) {
        let ok = self
            .results
            .iter()
            .filter(|result| result.outcome == BulkOutcome::Success)
            .count();
        (ok, self.results.len() - ok)
    }

    /// What **Copy All** puts on the clipboard: each target's output under its
    /// name, or the reason it has none.
    #[must_use]
    pub fn copy_all(&self) -> String {
        self.results
            .iter()
            .map(|result| {
                let body = match (&result.outcome, result.output.is_empty()) {
                    (_, false) => result.output.trim_end().to_owned(),
                    (BulkOutcome::Error(text), true) => text.clone(),
                    (BulkOutcome::Success, true) => "No output".to_owned(),
                    (other, true) => status_label(other).to_owned(),
                };
                format!("=== {} ({}) ===\n{body}", result.name, result.host)
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// The Markdown file **Export Results…** writes.
    #[must_use]
    pub fn markdown(&self) -> String {
        let (ok, failed) = self.counts();
        let mut text = String::from("# Broadcast Command Results\n\n");
        if self.command.contains('\n') || self.command.contains('`') {
            let fence = fence_for(&self.command);
            let _ = write!(
                text,
                "**Command:**\n\n{fence}\n{}\n{fence}\n\n",
                self.command
            );
        } else {
            let _ = writeln!(text, "**Command:** `{}`", self.command);
        }
        let _ = writeln!(text, "**Executed:** {}", self.executed);
        let _ = write!(
            text,
            "**Sessions:** {} ({ok} succeeded, {failed} failed, {} held, {} excluded)\n\n",
            self.results.len() + self.held.len() + self.excluded.len(),
            self.held.len(),
            self.excluded.len(),
        );
        text.push_str("## Results\n\n");
        for result in &self.results {
            result_section(&mut text, result);
        }
        skipped_section(&mut text, "Held by Session Guard", &self.held);
        skipped_section(&mut text, "Excluded", &self.excluded);
        text
    }
}

fn result_section(text: &mut String, result: &BulkResult) {
    let mark = if result.outcome == BulkOutcome::Success {
        "\u{2713}"
    } else {
        "\u{2717}"
    };
    let _ = write!(
        text,
        "### {} ({}) {mark}\n\n**Status:** {}\n**Execution Time:** {:.2}s\n\n",
        result.name,
        result.host,
        status_label(&result.outcome),
        result.elapsed.as_secs_f64(),
    );
    if let BulkOutcome::Error(error) = &result.outcome {
        let _ = write!(text, "**Error:** {error}\n\n");
    }
    if !result.output.is_empty() {
        let fence = fence_for(&result.output);
        let _ = write!(text, "{fence}\n{}\n{fence}\n\n", result.output.trim_end());
        if result.truncated {
            text.push_str("_The output was cut at 1 MiB._\n\n");
        }
    }
}

fn skipped_section(text: &mut String, heading: &str, skipped: &[Skipped]) {
    if skipped.is_empty() {
        return;
    }
    let _ = write!(text, "## {heading}\n\n");
    for target in skipped {
        let _ = writeln!(text, "- {}: {}", target.name, target.reason);
    }
    text.push('\n');
}

/// A code fence longer than any run of backticks in `text`.
fn fence_for(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for character in text.chars() {
        if character == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    "`".repeat(longest.max(2) + 1)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn result(name: &str, outcome: BulkOutcome, output: &str) -> BulkResult {
        BulkResult {
            session_id: name.to_lowercase(),
            name: name.to_owned(),
            host: format!("{}.lab", name.to_lowercase()),
            outcome,
            output: output.to_owned(),
            truncated: false,
            elapsed: Duration::from_millis(1250),
        }
    }

    fn report() -> Report {
        Report {
            command: "show version".to_owned(),
            executed: "2026-12-12T10:00:00Z".to_owned(),
            results: vec![
                result("Core", BulkOutcome::Success, "IOS 17.3\n"),
                result("Edge", BulkOutcome::Timeout, ""),
                result(
                    "Dist",
                    BulkOutcome::Error("Could not connect: no".into()),
                    "",
                ),
                result("Lab", BulkOutcome::AuthFailed, ""),
            ],
            held: vec![Skipped {
                name: "Wan".into(),
                reason: "shuts an interface".into(),
            }],
            excluded: vec![Skipped {
                name: "Console".into(),
                reason: "console has no exec channel".into(),
            }],
        }
    }

    #[test]
    fn the_title_counts_the_targets() {
        assert_eq!(dialog_title(3), "Broadcast Command to 3 Sessions");
        assert_eq!(dialog_title(1), "Broadcast Command to 1 Session");
    }

    #[test]
    fn five_targets_are_named_and_the_rest_counted() {
        let names = (0..8).map(|n| format!("s{n}")).collect::<Vec<_>>();
        let (shown, more) = listing(&names);
        assert_eq!(shown.len(), 5);
        assert_eq!(shown[0], "\u{2022} s0");
        assert_eq!(more.as_deref(), Some("+3 more"));
        let (shown, more) = listing(&names[..2]);
        assert_eq!((shown.len(), more), (2, None));
    }

    #[test]
    fn the_export_is_markdown_with_every_target_and_the_reason_for_each_skip() {
        assert_eq!(
            report().markdown(),
            "# Broadcast Command Results\n\n\
             **Command:** `show version`\n\
             **Executed:** 2026-12-12T10:00:00Z\n\
             **Sessions:** 6 (1 succeeded, 3 failed, 1 held, 1 excluded)\n\n\
             ## Results\n\n\
             ### Core (core.lab) \u{2713}\n\n\
             **Status:** Success\n**Execution Time:** 1.25s\n\n\
             ```\nIOS 17.3\n```\n\n\
             ### Edge (edge.lab) \u{2717}\n\n\
             **Status:** Timeout\n**Execution Time:** 1.25s\n\n\
             ### Dist (dist.lab) \u{2717}\n\n\
             **Status:** Error\n**Execution Time:** 1.25s\n\n\
             **Error:** Could not connect: no\n\n\
             ### Lab (lab.lab) \u{2717}\n\n\
             **Status:** Auth failed\n**Execution Time:** 1.25s\n\n\
             ## Held by Session Guard\n\n- Wan: shuts an interface\n\n\
             ## Excluded\n\n- Console: console has no exec channel\n\n"
        );
    }

    #[test]
    fn output_with_backticks_gets_a_longer_fence_and_a_multi_line_command_a_block() {
        let mut report = report();
        report.command = "a\nb".to_owned();
        report.results = vec![result("Core", BulkOutcome::Success, "x ``` y\n")];
        let text = report.markdown();
        assert!(text.contains("**Command:**\n\n```\na\nb\n```\n"), "{text}");
        assert!(text.contains("````\nx ``` y\n````\n"), "{text}");
    }

    #[test]
    fn copy_all_puts_each_target_under_its_name() {
        assert_eq!(
            report().copy_all(),
            "=== Core (core.lab) ===\nIOS 17.3\n\n\
             === Edge (edge.lab) ===\nTimeout\n\n\
             === Dist (dist.lab) ===\nCould not connect: no\n\n\
             === Lab (lab.lab) ===\nAuth failed"
        );
    }
}
