//! The config-context stack, cross-checked against every prompt.
//!
//! The stack is driven by the lines that were sent and cross-checked against
//! each prompt the device prints. When they disagree the device wins: the stack
//! resets and, if the object cannot be recovered from the prompt alone, the
//! context becomes unknown, which parses everything as unclassified until the
//! next prompt re-syncs it. Ported from the old app's `agent/src/guard/context.rs`.

use std::sync::OnceLock;

use regex::Regex;

use super::object::normalize_interface;

/// The most members `interface range` expands to, so a typo cannot allocate millions of names.
const MAX_RANGE_MEMBERS: usize = 1024;

/// Where in the configuration tree a line is evaluated.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextKind {
    /// User or privileged exec.
    Exec,
    /// Global configuration.
    Config,
    /// An interface.
    Interface,
    /// A routing process.
    Router,
    /// A VLAN.
    Vlan,
    /// A line (console, vty).
    Line,
    /// The stack could not be reconciled with the device's prompt.
    Unknown,
}

/// One level of the stack.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContextFrame {
    /// What kind of mode it is.
    pub kind: ContextKind,
    /// The object the frame is scoped to, canonical where possible.
    pub arg: Option<String>,
    /// For `interface range`, every member interface, so a verb in that frame
    /// is evaluated against all of them.
    pub members: Vec<String>,
    /// The line as the trace records it, for example `interface GigabitEthernet1/0/24`.
    pub raw: String,
}

/// The stack of configuration modes the session is in.
#[derive(Clone, Debug, Default)]
pub struct ContextStack {
    frames: Vec<ContextFrame>,
    unknown: bool,
}

/// The result of cross-checking a prompt against the stack.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PromptCheck {
    /// The text did not look like a prompt; the stack is untouched.
    NotAPrompt,
    /// The prompt and the stack agree.
    Agree,
    /// They disagreed; the stack was reset to what the prompt implies.
    Reset,
}

struct Triggers {
    configure: Regex,
    interface: Regex,
    router: Regex,
    vlan: Regex,
    line: Regex,
    exit: Regex,
    end: Regex,
    /// A prompt at the start of an output line, whatever follows it (`?` help
    /// and `logging synchronous` redraw the prompt and the half-typed command
    /// on one line).
    prompt_prefix: Regex,
    vlan_mention: Regex,
}

fn triggers() -> &'static Triggers {
    static TRIGGERS: OnceLock<Triggers> = OnceLock::new();
    TRIGGERS.get_or_init(|| {
        let regex = |pattern: &str| Regex::new(pattern).expect("the guard's patterns are valid");
        Triggers {
            configure: regex(r"(?i)^conf(?:igure)?(?:\s+t(?:erm(?:inal)?)?)?$"),
            interface: regex(r"(?i)^int(?:erface)?\s+(range\s+)?(.+)$"),
            router: regex(r"(?i)^router\s+(.+)$"),
            vlan: regex(r"(?i)^vlan\s+(\S+)$"),
            line: regex(r"(?i)^line\s+(.+)$"),
            exit: regex(r"(?i)^exit$"),
            end: regex(r"(?i)^end$"),
            prompt_prefix: regex(r"^[^\s()#>]+(\([^)]*\))?[#>]"),
            vlan_mention: regex(r"(?i)\bvlan\b"),
        }
    })
}

/// Collapse every run of white space to one space and trim the ends.
pub(crate) fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn config_frame() -> ContextFrame {
    ContextFrame {
        kind: ContextKind::Config,
        arg: None,
        members: Vec::new(),
        raw: "configure terminal".to_owned(),
    }
}

/// Byte offset just past a prompt that starts `line`, if one does. It ignores
/// whatever follows the prompt, so `sw(config-if)#shut` still locates the
/// prompt at 17.
#[must_use]
pub fn prompt_prefix_end(line: &str) -> Option<usize> {
    triggers().prompt_prefix.find(line).map(|found| found.end())
}

/// Expand an `interface range` argument (`gi1/0/1-4, gi1/0/24`,
/// `gi1/0/1 - 4`, `gi1/0/1-gi1/0/4`) into canonical member names. Tokens that
/// cannot be normalised are dropped.
#[must_use]
pub fn expand_interface_range(spec: &str) -> Vec<String> {
    let mut out = Vec::new();
    for token in spec.split(',') {
        let token: String = token.chars().filter(|c| !c.is_whitespace()).collect();
        if token.is_empty() {
            continue;
        }
        let Some((start_raw, end_raw)) = token.split_once('-') else {
            if let Some(name) = normalize_interface(&token) {
                out.push(name);
            }
            continue;
        };
        let Some(start) = normalize_interface(start_raw) else {
            continue;
        };
        let Some(dash) = start.rfind(|c: char| !c.is_ascii_digit()) else {
            continue;
        };
        let (stem, first) = start.split_at(dash + 1);
        let Ok(first) = first.parse::<u32>() else {
            continue;
        };
        // `gi1/0/1-4` or `gi1/0/1-gi1/0/4`: the end is the last number either way.
        let last_digits = end_raw
            .rsplit(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap_or("");
        let Ok(last) = last_digits.parse::<u32>() else {
            continue;
        };
        if last < first {
            continue;
        }
        for number in first..=last {
            if out.len() >= MAX_RANGE_MEMBERS {
                return out;
            }
            out.push(format!("{stem}{number}"));
        }
    }
    out
}

/// Whether a config-mode line names an interface or a VLAN: any such write may
/// add or remove an object from the session path, so it dirties the facts.
#[must_use]
pub fn mentions_interface_or_vlan(line: &str) -> bool {
    if triggers().vlan_mention.is_match(line) {
        return true;
    }
    line.split(|c: char| c.is_whitespace() || c == ',')
        .any(|token| !token.is_empty() && normalize_interface(token).is_some())
}

impl ContextStack {
    /// An empty stack: exec mode.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The context the next line will be evaluated in.
    #[must_use]
    pub fn kind(&self) -> ContextKind {
        if self.unknown {
            ContextKind::Unknown
        } else {
            self.frames
                .last()
                .map_or(ContextKind::Exec, |frame| frame.kind)
        }
    }

    /// The innermost frame.
    #[must_use]
    pub fn top(&self) -> Option<&ContextFrame> {
        self.frames.last()
    }

    /// The path recorded in a trace.
    #[must_use]
    pub fn path(&self) -> Vec<String> {
        self.frames.iter().map(|frame| frame.raw.clone()).collect()
    }

    /// Advance the stack after a line has been sent to the device.
    pub fn on_input_line(&mut self, line: &str) {
        let line = collapse_ws(line);
        if line.is_empty() {
            return;
        }
        let triggers = triggers();
        if line.contains('\u{1a}') || triggers.end.is_match(&line) {
            self.frames.clear();
            return;
        }
        if line.to_ascii_lowercase().starts_with("do ") {
            return;
        }
        if triggers.exit.is_match(&line) {
            self.frames.pop();
            return;
        }
        match self.kind() {
            ContextKind::Exec => {
                if triggers.configure.is_match(&line) {
                    self.frames.push(config_frame());
                }
            }
            ContextKind::Unknown => {}
            _ => self.enter_submode(&line),
        }
    }

    /// Sub-mode entries are legal from any depth and always land one level
    /// below global configuration.
    fn enter_submode(&mut self, line: &str) {
        let triggers = triggers();
        if let Some(captures) = triggers.interface.captures(line) {
            self.truncate_to_config();
            let name = captures[2].trim();
            let (arg, members, raw) = if captures.get(1).is_some() {
                (
                    None,
                    expand_interface_range(name),
                    format!("interface range {name}"),
                )
            } else if let Some(canonical) = normalize_interface(name) {
                (
                    Some(canonical.clone()),
                    Vec::new(),
                    format!("interface {canonical}"),
                )
            } else {
                (None, Vec::new(), format!("interface {name}"))
            };
            self.frames.push(ContextFrame {
                kind: ContextKind::Interface,
                arg,
                members,
                raw,
            });
        } else if let Some(captures) = triggers.router.captures(line) {
            self.push_named(ContextKind::Router, "router", captures[1].trim());
        } else if let Some(captures) = triggers.vlan.captures(line) {
            self.push_named(ContextKind::Vlan, "vlan", &captures[1]);
        } else if let Some(captures) = triggers.line.captures(line) {
            self.push_named(ContextKind::Line, "line", captures[1].trim());
        }
    }

    fn push_named(&mut self, kind: ContextKind, word: &str, arg: &str) {
        self.truncate_to_config();
        self.frames.push(ContextFrame {
            kind,
            members: Vec::new(),
            raw: format!("{word} {arg}"),
            arg: Some(arg.to_owned()),
        });
    }

    fn truncate_to_config(&mut self) {
        if let Some(position) = self
            .frames
            .iter()
            .position(|frame| frame.kind == ContextKind::Config)
        {
            self.frames.truncate(position + 1);
        } else {
            self.frames.clear();
            self.frames.push(config_frame());
        }
    }

    /// Classify a prompt by its suffix, or `None` if the text does not end in
    /// something prompt-shaped.
    #[must_use]
    pub fn classify_prompt(text: &str) -> Option<ContextKind> {
        let last_line = text.trim_end().rsplit('\n').next()?.trim();
        if last_line.is_empty() || last_line.contains(' ') {
            return None;
        }
        if !(last_line.ends_with('#') || last_line.ends_with('>')) {
            return None;
        }
        if let Some(mode) = last_line
            .strip_suffix(")#")
            .and_then(|head| head.rfind('(').map(|index| &head[index + 1..]))
        {
            return Some(match mode {
                "config" => ContextKind::Config,
                mode if mode.starts_with("config-if") => ContextKind::Interface,
                "config-router" => ContextKind::Router,
                "config-vlan" => ContextKind::Vlan,
                "config-line" => ContextKind::Line,
                _ => ContextKind::Unknown,
            });
        }
        Some(ContextKind::Exec)
    }

    /// Cross-check the stack against a prompt the device just printed.
    pub fn on_prompt(&mut self, text: &str) -> PromptCheck {
        let Some(observed) = Self::classify_prompt(text) else {
            return PromptCheck::NotAPrompt;
        };
        if observed == self.kind() {
            return PromptCheck::Agree;
        }
        // The device is the truth. Rebuild what the prompt alone shows.
        self.frames.clear();
        match observed {
            ContextKind::Exec => self.unknown = false,
            ContextKind::Config => {
                self.frames.push(config_frame());
                self.unknown = false;
            }
            // The mode is known, but not the object (which interface).
            _ => self.unknown = true,
        }
        PromptCheck::Reset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_config_interface_path() {
        let mut stack = ContextStack::new();
        stack.on_input_line("conf t");
        assert_eq!(stack.kind(), ContextKind::Config);
        stack.on_input_line("int gi1/0/24");
        assert_eq!(stack.kind(), ContextKind::Interface);
        assert_eq!(
            stack.top().and_then(|frame| frame.arg.as_deref()),
            Some("GigabitEthernet1/0/24")
        );
        assert_eq!(
            stack.path(),
            vec!["configure terminal", "interface GigabitEthernet1/0/24"]
        );
        stack.on_input_line("exit");
        assert_eq!(stack.kind(), ContextKind::Config);
        stack.on_input_line("end");
        assert_eq!(stack.kind(), ContextKind::Exec);
    }

    #[test]
    fn submode_from_submode_lands_at_config_depth() {
        let mut stack = ContextStack::new();
        stack.on_input_line("configure terminal");
        stack.on_input_line("interface Gi1/0/1");
        stack.on_input_line("interface Gi1/0/2");
        assert_eq!(
            stack.path(),
            vec!["configure terminal", "interface GigabitEthernet1/0/2"]
        );
        stack.on_input_line("router ospf 1");
        assert_eq!(stack.path(), vec!["configure terminal", "router ospf 1"]);
    }

    #[test]
    fn do_and_ctrl_z_behave() {
        let mut stack = ContextStack::new();
        stack.on_input_line("conf t");
        stack.on_input_line("do show ip int brief");
        assert_eq!(stack.kind(), ContextKind::Config);
        stack.on_input_line("\u{1a}");
        assert_eq!(stack.kind(), ContextKind::Exec);
    }

    #[test]
    fn prompt_classification() {
        let kind = ContextStack::classify_prompt;
        assert_eq!(kind("switch#"), Some(ContextKind::Exec));
        assert_eq!(kind("switch>"), Some(ContextKind::Exec));
        assert_eq!(kind("sw-01(config)#"), Some(ContextKind::Config));
        assert_eq!(kind("sw-01(config-if)#"), Some(ContextKind::Interface));
        assert_eq!(
            kind("sw-01(config-if-range)#"),
            Some(ContextKind::Interface)
        );
        assert_eq!(kind("sw-01(config-router)#"), Some(ContextKind::Router));
        assert_eq!(kind("sw-01(config-line)#"), Some(ContextKind::Line));
        assert_eq!(kind("sw-01(config-pmap-c)#"), Some(ContextKind::Unknown));
        assert_eq!(kind("Building configuration..."), None);
        assert_eq!(kind("Hardware version: 1#"), None);
        assert_eq!(kind("output\nsw-01(config)#"), Some(ContextKind::Config));
    }

    #[test]
    fn prompt_disagreement_resets_and_marks_unknown() {
        let mut stack = ContextStack::new();
        stack.on_input_line("conf t");
        stack.on_input_line("int gi1/0/24");
        // The device says config: maybe the interface line was rejected.
        assert_eq!(stack.on_prompt("sw(config)#"), PromptCheck::Reset);
        assert_eq!(stack.kind(), ContextKind::Config);
        // The device says config-if but the stack cannot know which interface.
        assert_eq!(stack.on_prompt("sw(config-if)#"), PromptCheck::Reset);
        assert_eq!(stack.kind(), ContextKind::Unknown);
        // Back at exec it re-syncs.
        assert_eq!(stack.on_prompt("sw#"), PromptCheck::Reset);
        assert_eq!(stack.kind(), ContextKind::Exec);
    }

    #[test]
    fn prompt_agreement_changes_nothing() {
        let mut stack = ContextStack::new();
        stack.on_input_line("conf t");
        stack.on_input_line("int gi1/0/24");
        assert_eq!(stack.on_prompt("sw(config-if)#"), PromptCheck::Agree);
        assert_eq!(
            stack.top().and_then(|frame| frame.arg.as_deref()),
            Some("GigabitEthernet1/0/24")
        );
        assert_eq!(stack.on_prompt("some output line"), PromptCheck::NotAPrompt);
    }

    #[test]
    fn prompt_prefix_ignores_trailing_text() {
        assert_eq!(prompt_prefix_end("sw-01(config-if)#shut"), Some(17));
        assert_eq!(prompt_prefix_end("sw-01#"), Some(6));
        assert_eq!(prompt_prefix_end("sw-01>show ver"), Some(6));
        assert_eq!(prompt_prefix_end("Hardware version: 1#"), None);
        assert_eq!(
            prompt_prefix_end("%SYS-5-CONFIG_I: Configured from console"),
            None
        );
        assert_eq!(prompt_prefix_end(" --More-- "), None);
        assert_eq!(prompt_prefix_end("shut"), None);
    }

    #[test]
    fn interface_range_expands_to_members() {
        assert_eq!(
            expand_interface_range("gi1/0/1-4, gi1/0/24"),
            vec![
                "GigabitEthernet1/0/1",
                "GigabitEthernet1/0/2",
                "GigabitEthernet1/0/3",
                "GigabitEthernet1/0/4",
                "GigabitEthernet1/0/24"
            ]
        );
        assert_eq!(
            expand_interface_range("gi1/0/1 - 2"),
            vec!["GigabitEthernet1/0/1", "GigabitEthernet1/0/2"]
        );
        assert_eq!(
            expand_interface_range("te1/1/1-te1/1/2"),
            vec!["TenGigabitEthernet1/1/1", "TenGigabitEthernet1/1/2"]
        );
        assert_eq!(expand_interface_range("gi1/0/4-1").len(), 0);
        assert_eq!(
            expand_interface_range("gi1/0/1-999999").len(),
            MAX_RANGE_MEMBERS
        );
        let mut stack = ContextStack::new();
        stack.on_input_line("conf t");
        stack.on_input_line("interface range gi1/0/1-4, gi1/0/24");
        let top = stack.top().expect("a frame");
        assert_eq!(top.kind, ContextKind::Interface);
        assert_eq!(top.arg, None);
        assert_eq!(top.members.len(), 5);
        assert_eq!(top.raw, "interface range gi1/0/1-4, gi1/0/24");
    }

    #[test]
    fn interface_or_vlan_mentions() {
        for line in [
            "switchport access vlan 10",
            "switchport trunk allowed vlan add 20,30",
            "no interface Vlan10",
            "interface Gi1/0/24",
            "channel-group 1 mode active source-interface gi1/0/1",
        ] {
            assert!(mentions_interface_or_vlan(line), "{line}");
        }
        for line in [
            "description uplink1",
            "ip address 10.1.1.1 255.255.255.0",
            "encapsulation dot1q 10",
            "mtu 9000",
        ] {
            assert!(!mentions_interface_or_vlan(line), "{line}");
        }
    }
}
