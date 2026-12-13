//! Each paste step against golden input (`docs/11` M2-T13): `tests/data/paste/<name>.in.txt`
//! through the step gives `<name>.out.txt`.

use std::fs;
use std::path::Path;

use nsn_term::{CliFlavour, PasteStep, apply_steps};

fn golden(name: &str) -> (String, String) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/paste");
    let read = |suffix: &str| {
        fs::read_to_string(dir.join(format!("{name}.{suffix}.txt"))).expect("golden file")
    };
    (read("in"), read("out"))
}

fn check(name: &str, step: PasteStep, flavour: CliFlavour) {
    let (input, expected) = golden(name);
    assert_eq!(step.apply(&input, flavour), expected, "{name}");
}

#[test]
fn normalize_line_endings() {
    check(
        "normalize-lf",
        PasteStep::NormalizeLineEndings,
        CliFlavour::Auto,
    );
}

#[test]
fn strip_trailing_whitespace() {
    check(
        "strip-trailing-ws",
        PasteStep::StripTrailingWhitespace,
        CliFlavour::Auto,
    );
}

#[test]
fn collapse_blank_lines() {
    check(
        "collapse-blank-lines",
        PasteStep::CollapseBlankLines,
        CliFlavour::Auto,
    );
}

#[test]
fn tabs_to_spaces() {
    check("tabs-to-spaces", PasteStep::TabsToSpaces, CliFlavour::Auto);
}

#[test]
fn strip_comments_uses_the_flavours_leader() {
    check(
        "strip-comments",
        PasteStep::StripComments,
        CliFlavour::CiscoIos,
    );
    assert_eq!(
        PasteStep::StripComments.apply("# a\n! b\nc", CliFlavour::Linux),
        "! b\nc"
    );
}

#[test]
fn remove_common_indentation() {
    check(
        "dedent",
        PasteStep::RemoveCommonIndentation,
        CliFlavour::Auto,
    );
}

#[test]
fn strip_prompts_and_echoed_commands() {
    check(
        "strip-prompts",
        PasteStep::StripPrompts,
        CliFlavour::CiscoIos,
    );
    assert_eq!(
        PasteStep::StripPrompts.apply("user@h:~/d$ ls\nout\n[u@h d]# id", CliFlavour::Linux),
        "out"
    );
}

#[test]
fn junos_display_set_cleanup() {
    check(
        "display-set",
        PasteStep::JunosDisplaySet,
        CliFlavour::Juniper,
    );
}

#[test]
fn steps_run_in_the_order_given() {
    let steps = [
        PasteStep::StripTrailingWhitespace,
        PasteStep::CollapseBlankLines,
    ];
    assert_eq!(
        apply_steps("a  \n   \n\nb", &steps, CliFlavour::Auto),
        "a\n\nb"
    );
    // Dropping prompts first changes what the common indentation is.
    let prompts_first = [PasteStep::StripPrompts, PasteStep::RemoveCommonIndentation];
    let dedent_first = [PasteStep::RemoveCommonIndentation, PasteStep::StripPrompts];
    let text = "r1#show\n    a\n      b";
    assert_eq!(
        apply_steps(text, &prompts_first, CliFlavour::CiscoIos),
        "a\n  b"
    );
    assert_eq!(
        apply_steps(text, &dedent_first, CliFlavour::CiscoIos),
        "    a\n      b"
    );
}

#[test]
fn step_spellings_round_trip() {
    for step in PasteStep::ALL {
        assert_eq!(PasteStep::from_id(step.id()), Some(step));
    }
    assert_eq!(PasteStep::from_id("nope"), None);
}
