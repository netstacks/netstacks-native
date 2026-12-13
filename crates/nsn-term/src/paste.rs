//! Paste steps: the pure clean-ups a paste preset chains (`docs/11` M2-T13).
//!
//! A preset is an ordered list of steps; [`apply_steps`] runs them in that
//! order. The steps, their spellings and their behaviour are the old app's
//! `clipTransforms.ts`, so an imported preset reads the same.

use std::sync::LazyLock;

use regex::Regex;

use crate::CliFlavour;

/// One clean-up a paste preset can run.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PasteStep {
    /// CRLF and a bare CR become LF.
    NormalizeLineEndings,
    /// Remove spaces and tabs at the end of every line.
    StripTrailingWhitespace,
    /// Runs of blank lines become one; leading and trailing blank lines go.
    CollapseBlankLines,
    /// A tab becomes four spaces.
    TabsToSpaces,
    /// Drop lines that are only a comment.
    StripComments,
    /// Remove the indentation every non-blank line shares.
    RemoveCommonIndentation,
    /// Drop device prompt lines and the commands echoed after them.
    StripPrompts,
    /// Drop the echoed `show configuration` line and Junos banners.
    JunosDisplaySet,
}

impl PasteStep {
    /// Every step, in the order a preset runs and the settings page lists them.
    pub const ALL: [Self; 8] = [
        Self::NormalizeLineEndings,
        Self::StripTrailingWhitespace,
        Self::CollapseBlankLines,
        Self::TabsToSpaces,
        Self::StripComments,
        Self::RemoveCommonIndentation,
        Self::StripPrompts,
        Self::JunosDisplaySet,
    ];

    /// The stored spelling, which is the old app's.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::NormalizeLineEndings => "normalize-lf",
            Self::StripTrailingWhitespace => "strip-trailing-ws",
            Self::CollapseBlankLines => "collapse-blank-lines",
            Self::TabsToSpaces => "tabs-to-spaces",
            Self::StripComments => "strip-comments",
            Self::RemoveCommonIndentation => "dedent",
            Self::StripPrompts => "strip-prompts",
            Self::JunosDisplaySet => "display-set-to-set",
        }
    }

    /// The step a stored spelling names.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|step| step.id() == id)
    }

    /// The name the settings page shows.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::NormalizeLineEndings => "Normalize line endings",
            Self::StripTrailingWhitespace => "Strip trailing whitespace",
            Self::CollapseBlankLines => "Collapse blank lines",
            Self::TabsToSpaces => "Tabs to spaces",
            Self::StripComments => "Strip comment lines",
            Self::RemoveCommonIndentation => "Remove common indentation",
            Self::StripPrompts => "Strip prompts and echoed commands",
            Self::JunosDisplaySet => "Junos \"display set\" clean-up",
        }
    }

    /// One line on what the step does.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::NormalizeLineEndings => {
                "CRLF and bare CR become LF so a device never sees stray carriage returns."
            }
            Self::StripTrailingWhitespace => "Remove spaces and tabs at the end of every line.",
            Self::CollapseBlankLines => {
                "Runs of blank lines become one; leading and trailing blank lines are dropped."
            }
            Self::TabsToSpaces => {
                "Replace tab characters with four spaces (tabs trigger completion on many CLIs)."
            }
            Self::StripComments => {
                "Drop lines that are only a comment (! on Cisco and Arista, # elsewhere)."
            }
            Self::RemoveCommonIndentation => {
                "Strip the indentation shared by every non-blank line."
            }
            Self::StripPrompts => {
                "Remove lines that are a device prompt with the command typed after it."
            }
            Self::JunosDisplaySet => {
                "Drop the echoed \"show configuration\" line and {master:0}-style banners."
            }
        }
    }

    /// Run the step on `text`. `flavour` picks the comment leader and the prompt shape.
    #[must_use]
    pub fn apply(self, text: &str, flavour: CliFlavour) -> String {
        match self {
            Self::NormalizeLineEndings => text.replace("\r\n", "\n").replace('\r', "\n"),
            Self::StripTrailingWhitespace => {
                map_lines(text, |line| line.trim_end_matches([' ', '\t']).to_owned())
            }
            Self::CollapseBlankLines => collapse_blank_lines(text),
            Self::TabsToSpaces => text.replace('\t', "    "),
            Self::StripComments => {
                let leader = comment_leader(flavour);
                keep_lines(text, |line| !line.trim_start().starts_with(leader))
            }
            Self::RemoveCommonIndentation => remove_common_indentation(text),
            Self::StripPrompts => keep_lines(text, |line| !is_prompt_line(line, flavour)),
            Self::JunosDisplaySet => keep_lines(text, |line| {
                !SHOW_CONFIGURATION.is_match(line) && !JUNOS_BANNER.is_match(line)
            }),
        }
    }
}

/// Run `steps` on `text`, in order.
#[must_use]
pub fn apply_steps(text: &str, steps: &[PasteStep], flavour: CliFlavour) -> String {
    steps
        .iter()
        .fold(text.to_owned(), |text, step| step.apply(&text, flavour))
}

fn map_lines(text: &str, change: impl Fn(&str) -> String) -> String {
    text.split('\n').map(change).collect::<Vec<_>>().join("\n")
}

fn keep_lines(text: &str, keep: impl Fn(&str) -> bool) -> String {
    text.split('\n')
        .filter(|line| keep(line))
        .collect::<Vec<_>>()
        .join("\n")
}

fn collapse_blank_lines(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for line in text.split('\n') {
        let blank = line.trim().is_empty();
        if blank && out.last().is_none_or(|last| last.is_empty()) {
            continue;
        }
        out.push(if blank { "" } else { line });
    }
    while out.last().is_some_and(|last| last.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

fn remove_common_indentation(text: &str) -> String {
    let indent = |line: &str| line.len() - line.trim_start_matches([' ', '\t']).len();
    let common = text
        .split('\n')
        .filter(|line| !line.trim().is_empty())
        .map(indent)
        .min()
        .unwrap_or(0);
    if common == 0 {
        return text.to_owned();
    }
    map_lines(text, |line| {
        if line.trim().is_empty() {
            line.to_owned()
        } else {
            line[common..].to_owned()
        }
    })
}

/// The comment leader a device CLI ignores.
fn comment_leader(flavour: CliFlavour) -> char {
    match flavour {
        CliFlavour::CiscoIos
        | CliFlavour::CiscoIosXr
        | CliFlavour::CiscoNxos
        | CliFlavour::Arista => '!',
        _ => '#',
    }
}

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("the paste patterns are fixed and valid")
}

static SHOW_CONFIGURATION: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)^\s*show\s+configuration\b"));
static JUNOS_BANNER: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)^\{(master|backup|line card|primary|secondary)[^}]*\}\s*$"));

/// The prompt shapes, strict about what comes before the `>` or `#` so that
/// `banner motd #` and `description WAN>Core` are not prompts.
struct Prompts {
    cisco: Regex,
    juniper: Regex,
    paloalto: Regex,
    linux: Regex,
}

static PROMPTS: LazyLock<Prompts> = LazyLock::new(|| Prompts {
    // hostname>, hostname#, hostname(config-if)#, RP/0/RP0/CPU0:xr#
    cisco: pattern(r"^[A-Za-z0-9_./:-]+(\([A-Za-z0-9_./:-]*\))?[>#]\s?.*$"),
    // user@host> and user@host# (Junos)
    juniper: pattern(r"^[A-Za-z0-9_.-]+@[A-Za-z0-9_.-]+[>#%]\s?.*$"),
    // admin@fw>, admin@fw(active)#
    paloalto: pattern(r"^[A-Za-z0-9_.-]+@[A-Za-z0-9_.-]+(\([A-Za-z0-9_.-]*\))?[>#]\s?.*$"),
    // user@host:~/dir$, [user@host dir]#, bash-5.1$
    linux: pattern(
        r"^(\[[^\]]*\]|[A-Za-z0-9_.-]+@[A-Za-z0-9_.-]+:[^$#\n]*|[A-Za-z0-9_.-]+)[$#]\s?.*$",
    ),
});

fn is_prompt_line(line: &str, flavour: CliFlavour) -> bool {
    let line = line.trim_end();
    if line.is_empty() {
        return false;
    }
    let prompts = &*PROMPTS;
    match flavour {
        CliFlavour::Juniper => prompts.juniper.is_match(line),
        CliFlavour::PaloAlto => prompts.paloalto.is_match(line),
        CliFlavour::Linux => prompts.linux.is_match(line),
        CliFlavour::CiscoIos
        | CliFlavour::CiscoIosXr
        | CliFlavour::CiscoNxos
        | CliFlavour::Arista
        | CliFlavour::Fortinet => prompts.cisco.is_match(line),
        CliFlavour::Auto => [
            &prompts.cisco,
            &prompts.juniper,
            &prompts.paloalto,
            &prompts.linux,
        ]
        .into_iter()
        .any(|pattern| pattern.is_match(line)),
    }
}
