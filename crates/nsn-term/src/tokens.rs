//! Network identifiers in a snapshot: IP addresses, MACs, CIDR blocks, ASNs,
//! hostnames, VLANs and interface names.
//!
//! Detection runs on demand, for the cell under the pointer, never over the
//! whole scrollback. A token that the terminal wrapped onto the next row is
//! one token across the rows. Each kind is found by a built-in [`Matcher`];
//! the application can switch any of them off with a [`Matchers`] set.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

use crate::CliFlavour;
use crate::links::Extent;
use crate::model::TerminalSnapshot;

/// What a detected token is.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TokenKind {
    /// An IPv4 address.
    Ipv4,
    /// An IPv6 address.
    Ipv6,
    /// A MAC address in any of the colon, dash and Cisco dotted forms.
    Mac,
    /// An IPv4 or IPv6 prefix, `address/length`.
    Cidr,
    /// An autonomous system number, `AS65000`.
    Asn,
    /// A fully qualified hostname.
    Hostname,
    /// A VLAN, `VLAN 10`.
    Vlan,
    /// An interface name.
    Interface,
}

impl TokenKind {
    /// A name for menus and element ids.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ipv4 => "IPv4 address",
            Self::Ipv6 => "IPv6 address",
            Self::Mac => "MAC address",
            Self::Cidr => "Network",
            Self::Asn => "AS number",
            Self::Hostname => "Hostname",
            Self::Vlan => "VLAN",
            Self::Interface => "Interface",
        }
    }

    /// Whether the token is an IP address of either family.
    #[must_use]
    pub const fn is_address(self) -> bool {
        matches!(self, Self::Ipv4 | Self::Ipv6)
    }
}

/// One built-in matcher: a pattern for one form of identifier.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Matcher {
    /// `10.1.1.1`.
    Ipv4,
    /// `2001:db8::1`.
    Ipv6,
    /// `00:11:22:aa:bb:cc`, `00-11-22-aa-bb-cc` and `0011.22aa.bbcc`.
    Mac,
    /// `10.0.0.0/24` and `2001:db8::/32`.
    Cidr,
    /// `AS65000`.
    Asn,
    /// `core-rtr-01.example.net`.
    Hostname,
    /// `VLAN 10`.
    Vlan,
    /// `Gi0/1`, `GigabitEthernet0/0/1`, `Vlan10` and the other Cisco and
    /// Arista forms.
    CiscoInterface,
    /// `ge-0/0/0`, `xe-0/1/0.100` and the other Junos forms.
    JunosInterface,
}

impl Matcher {
    /// Every matcher, in the order that decides which wins where two could
    /// match the same text.
    pub const ALL: [Self; 9] = [
        Self::Cidr,
        Self::Ipv4,
        Self::Mac,
        Self::Ipv6,
        Self::Asn,
        Self::Vlan,
        Self::JunosInterface,
        Self::CiscoInterface,
        Self::Hostname,
    ];

    /// A stable name, used in setting keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Ipv4 => "ipv4",
            Self::Ipv6 => "ipv6",
            Self::Mac => "mac",
            Self::Cidr => "cidr",
            Self::Asn => "asn",
            Self::Hostname => "hostname",
            Self::Vlan => "vlan",
            Self::CiscoInterface => "cisco_interface",
            Self::JunosInterface => "junos_interface",
        }
    }

    /// What the matcher is called in the settings.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ipv4 => "IPv4 addresses",
            Self::Ipv6 => "IPv6 addresses",
            Self::Mac => "MAC addresses",
            Self::Cidr => "Networks (CIDR)",
            Self::Asn => "AS numbers",
            Self::Hostname => "Hostnames",
            Self::Vlan => "VLANs",
            Self::CiscoInterface => "Cisco and Arista interfaces",
            Self::JunosInterface => "Juniper interfaces",
        }
    }

    /// One line on what the matcher finds.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Ipv4 => "Dotted-quad addresses such as 10.1.1.1.",
            Self::Ipv6 => "Addresses such as 2001:db8::1 and fe80::1.",
            Self::Mac => "Colon, dash and Cisco dotted forms: 00:11:22:aa:bb:cc, 0011.22aa.bbcc.",
            Self::Cidr => "Prefixes such as 10.0.0.0/24 and 2001:db8::/32.",
            Self::Asn => "Autonomous system numbers such as AS65000.",
            Self::Hostname => "Fully qualified names such as core-rtr-01.example.net.",
            Self::Vlan => "VLAN 10, VLAN_10 and VLAN-10.",
            Self::CiscoInterface => "Gi0/1, GigabitEthernet0/0/1, Po1, Vlan10, Tunnel0.",
            Self::JunosInterface => "ge-0/0/0, xe-0/1/0.100, ae0-style names with slots.",
        }
    }

    /// What a token found by this matcher is.
    #[must_use]
    pub const fn kind(self) -> TokenKind {
        match self {
            Self::Ipv4 => TokenKind::Ipv4,
            Self::Ipv6 => TokenKind::Ipv6,
            Self::Mac => TokenKind::Mac,
            Self::Cidr => TokenKind::Cidr,
            Self::Asn => TokenKind::Asn,
            Self::Hostname => TokenKind::Hostname,
            Self::Vlan => TokenKind::Vlan,
            Self::CiscoInterface | Self::JunosInterface => TokenKind::Interface,
        }
    }

    /// Whether the matcher applies to a device of `flavour`. The interface
    /// forms belong to their vendors: Cisco IOS, IOS-XR, NX-OS and Arista share
    /// one, Junos has the other, and a Linux, Palo Alto or Fortinet device has
    /// neither. A flavour that was not declared (`Auto`) rules nothing out.
    #[must_use]
    pub const fn allowed_for(self, flavour: CliFlavour) -> bool {
        match self {
            Self::CiscoInterface => matches!(
                flavour,
                CliFlavour::Auto
                    | CliFlavour::CiscoIos
                    | CliFlavour::CiscoIosXr
                    | CliFlavour::CiscoNxos
                    | CliFlavour::Arista
            ),
            Self::JunosInterface => matches!(flavour, CliFlavour::Auto | CliFlavour::Juniper),
            _ => true,
        }
    }

    const fn bit(self) -> u16 {
        1 << self as u16
    }
}

/// The matchers that are switched on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Matchers(u16);

impl Default for Matchers {
    /// Every matcher on.
    fn default() -> Self {
        Self::all()
    }
}

impl Matchers {
    /// Every matcher.
    #[must_use]
    pub fn all() -> Self {
        Self(
            Matcher::ALL
                .iter()
                .fold(0, |bits, matcher| bits | matcher.bit()),
        )
    }

    /// No matcher.
    #[must_use]
    pub const fn none() -> Self {
        Self(0)
    }

    /// This set with `matcher` switched on or off.
    #[must_use]
    pub const fn with(self, matcher: Matcher, on: bool) -> Self {
        if on {
            Self(self.0 | matcher.bit())
        } else {
            Self(self.0 & !matcher.bit())
        }
    }

    /// Whether `matcher` is on.
    #[must_use]
    pub const fn contains(self, matcher: Matcher) -> bool {
        self.0 & matcher.bit() != 0
    }

    /// The matchers of this set that apply to a device of `flavour`.
    #[must_use]
    pub fn for_flavour(self, flavour: CliFlavour) -> Self {
        Matcher::ALL
            .into_iter()
            .filter(|matcher| !matcher.allowed_for(flavour))
            .fold(self, |set, matcher| set.with(matcher, false))
    }
}

/// An identifier found in the text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Token {
    /// What it is.
    pub kind: TokenKind,
    /// The matcher that found it.
    pub matcher: Matcher,
    /// Its normalised value: the form a command or a lookup takes. Addresses
    /// are in their canonical form, MACs are lower-case with colons, ASNs are
    /// `AS` and the number, hostnames are lower-case, and a VLAN is its
    /// number.
    pub value: String,
    /// The cells it covers.
    pub extent: Extent,
}

impl TerminalSnapshot {
    /// The token at a visible cell, if any, found by the matchers that are on.
    #[must_use]
    pub fn token_at(&self, line: usize, column: usize, matchers: Matchers) -> Option<Token> {
        self.lines.get(line)?;
        let columns = self.columns.max(1);
        let (first, cells) = self.wrapped_cells(line);
        let at = (line - first) * columns + column;
        let found = spans(&cells, matchers)
            .into_iter()
            .find(|found| found.start <= at && at < found.end)?;
        Some(Token {
            kind: found.matcher.kind(),
            matcher: found.matcher,
            value: found.value,
            extent: Extent {
                line: first + found.start / columns,
                start: found.start % columns,
                end_line: first + (found.end - 1) / columns,
                end: (found.end - 1) % columns,
            },
        })
    }
}

/// Where a token is in a row of cells.
#[derive(Debug, Eq, PartialEq)]
struct Found {
    matcher: Matcher,
    start: usize,
    /// One past the last cell.
    end: usize,
    value: String,
}

/// What a matcher saw at the start of the cells: how many it covers and the
/// normalised value.
type Hit = (usize, String);

/// Every token in `cells`, left to right, without overlaps.
fn spans(cells: &[char], matchers: Matchers) -> Vec<Found> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < cells.len() {
        let hit = Matcher::ALL
            .into_iter()
            .filter(|matcher| matchers.contains(*matcher))
            .find_map(|matcher| {
                let (length, value) = match_at(matcher, cells, at)?;
                (left_ok(matcher, cells, at) && right_ok(matcher, cells, at + length)).then_some(
                    Found {
                        matcher,
                        start: at,
                        end: at + length,
                        value,
                    },
                )
            });
        match hit {
            Some(hit) => {
                at = hit.end;
                found.push(hit);
            }
            None => at += 1,
        }
    }
    found
}

fn match_at(matcher: Matcher, cells: &[char], at: usize) -> Option<Hit> {
    let rest = &cells[at..];
    match matcher {
        Matcher::Ipv4 => ipv4(rest).map(|(length, address)| (length, address.to_string())),
        Matcher::Ipv6 => ipv6(rest).map(|(length, address)| (length, address.to_string())),
        Matcher::Mac => mac(rest),
        Matcher::Cidr => cidr(rest),
        Matcher::Asn => asn(rest),
        Matcher::Hostname => hostname(rest),
        Matcher::Vlan => vlan(rest),
        Matcher::CiscoInterface => cisco_interface(rest),
        Matcher::JunosInterface => junos_interface(rest),
    }
}

fn is_word(glyph: char) -> bool {
    glyph.is_ascii_alphanumeric() || glyph == '_'
}

/// Whether a token may start at `at`: not in the middle of a word, a path or
/// a longer run of address characters.
fn left_ok(matcher: Matcher, cells: &[char], at: usize) -> bool {
    let Some(previous) = at.checked_sub(1).map(|index| cells[index]) else {
        return true;
    };
    if is_word(previous) || matches!(previous, '.' | '-' | '/' | '%') {
        return false;
    }
    // A MAC or an IPv6 address after a colon is the tail of a longer run.
    !(previous == ':' && matches!(matcher, Matcher::Mac | Matcher::Ipv6))
}

/// Whether a token may end before `end`.
fn right_ok(matcher: Matcher, cells: &[char], end: usize) -> bool {
    let Some(&next) = cells.get(end) else {
        return true;
    };
    let after = cells.get(end + 1).copied();
    if is_word(next) {
        return false;
    }
    match next {
        // "1.2.3.4.5" and "name.example" are longer than what matched.
        '.' | '-' => !after.is_some_and(|glyph| glyph.is_ascii_alphanumeric()),
        ':' => match matcher {
            // A seventh group of a MAC, or a longer IPv6 address.
            Matcher::Mac | Matcher::Ipv6 => !after.is_some_and(|glyph| glyph.is_ascii_hexdigit()),
            // "10.0.0.1:179": a port.
            _ => true,
        },
        // A prefix length that did not fit: "10.0.0.1/33".
        '/' => {
            !(matches!(matcher, Matcher::Ipv4 | Matcher::Ipv6 | Matcher::Cidr)
                && after.is_some_and(|glyph| glyph.is_ascii_digit()))
        }
        _ => true,
    }
}

// ----- IP addresses ----------------------------------------------------------------

/// A dotted quad at the start of `cells`: octets of one to three digits, no
/// leading zeros.
fn ipv4(cells: &[char]) -> Option<(usize, Ipv4Addr)> {
    let mut at = 0;
    let mut octets = [0u8; 4];
    for (index, octet) in octets.iter_mut().enumerate() {
        if index > 0 {
            if cells.get(at) != Some(&'.') {
                return None;
            }
            at += 1;
        }
        let digits = cells[at..]
            .iter()
            .take_while(|glyph| glyph.is_ascii_digit())
            .count();
        if digits == 0 || digits > 3 || (digits > 1 && cells[at] == '0') {
            return None;
        }
        let text: String = cells[at..at + digits].iter().collect();
        *octet = text.parse().ok()?;
        at += digits;
    }
    Some((at, Ipv4Addr::from(octets)))
}

/// An IPv6 address at the start of `cells`: the longest run of address
/// characters that parses, with at least a `::` or all eight groups.
fn ipv6(cells: &[char]) -> Option<(usize, Ipv6Addr)> {
    let run = cells
        .iter()
        .take_while(|glyph| glyph.is_ascii_hexdigit() || matches!(glyph, ':' | '.'))
        .count();
    (2..=run).rev().find_map(|length| {
        let text: String = cells[..length].iter().collect();
        let colons = text.matches(':').count();
        let has_hex = text.chars().any(|glyph| glyph.is_ascii_hexdigit());
        if colons < 2 || !has_hex || text.ends_with(':') && !text.ends_with("::") {
            return None;
        }
        let address = Ipv6Addr::from_str(&text).ok()?;
        Some((length, address))
    })
}

/// `address/length` for either family.
fn cidr(cells: &[char]) -> Option<Hit> {
    let (length, address, maximum) = if let Some((length, address)) = ipv4(cells) {
        (length, address.to_string(), 32)
    } else {
        let (length, address) = ipv6(cells)?;
        (length, address.to_string(), 128)
    };
    if cells.get(length) != Some(&'/') {
        return None;
    }
    let digits = cells[length + 1..]
        .iter()
        .take_while(|glyph| glyph.is_ascii_digit())
        .count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let text: String = cells[length + 1..=length + digits].iter().collect();
    let prefix: u8 = text.parse().ok().filter(|prefix| *prefix <= maximum)?;
    Some((length + 1 + digits, format!("{address}/{prefix}")))
}

// ----- MAC addresses ------------------------------------------------------------------

/// A MAC in the colon, dash or Cisco dotted form, as lower-case colon pairs.
fn mac(cells: &[char]) -> Option<Hit> {
    let hex = |at: usize, count: usize| -> Option<String> {
        let part = cells.get(at..at + count)?;
        part.iter()
            .all(char::is_ascii_hexdigit)
            .then(|| part.iter().collect::<String>().to_ascii_lowercase())
    };
    let separator = *cells.get(2)?;
    let (groups, width, joiner, length) = if separator == ':' || separator == '-' {
        (6, 2, separator, 17)
    } else {
        (3, 4, '.', 14)
    };
    let mut digits = String::new();
    for group in 0..groups {
        let at = group * (width + 1);
        if group > 0 && cells.get(at - 1) != Some(&joiner) {
            return None;
        }
        digits.push_str(&hex(at, width)?);
    }
    let pairs: Vec<&str> = (0..6).map(|pair| &digits[pair * 2..pair * 2 + 2]).collect();
    Some((length, pairs.join(":")))
}

// ----- AS numbers and VLANs ------------------------------------------------------------

/// `AS` and up to ten digits that fit a 32-bit AS number.
fn asn(cells: &[char]) -> Option<Hit> {
    if cells.get(..2)? != ['A', 'S'] {
        return None;
    }
    let digits = cells[2..]
        .iter()
        .take_while(|glyph| glyph.is_ascii_digit())
        .count();
    if digits == 0 || digits > 10 {
        return None;
    }
    let text: String = cells[2..2 + digits].iter().collect();
    let number: u32 = text.parse().ok()?;
    Some((2 + digits, format!("AS{number}")))
}

/// `vlan`, a space, underscore or dash, and an ID from 1 to 4094. The
/// separator keeps it apart from the interface `Vlan10`.
fn vlan(cells: &[char]) -> Option<Hit> {
    let name: String = cells.get(..4)?.iter().collect();
    if !name.eq_ignore_ascii_case("vlan") || !matches!(cells.get(4), Some(' ' | '_' | '-')) {
        return None;
    }
    let digits = cells[5..]
        .iter()
        .take_while(|glyph| glyph.is_ascii_digit())
        .count();
    if digits == 0 || digits > 4 {
        return None;
    }
    let text: String = cells[5..5 + digits].iter().collect();
    let id: u16 = text.parse().ok().filter(|id| (1..=4094).contains(id))?;
    Some((5 + digits, id.to_string()))
}

// ----- interfaces ------------------------------------------------------------------------

/// The Cisco, Arista and NX-OS interface types, longest spelling of a prefix
/// first so `Ethernet1/1` is not read as `Eth` and then trailing letters.
const CISCO_TYPES: [&str; 19] = [
    "gigabitethernet",
    "fastethernet",
    "port-channel",
    "management",
    "loopback",
    "ethernet",
    "tengige",
    "tunnel",
    "mgmt",
    "vlan",
    "tun",
    "eth",
    "gi",
    "te",
    "fa",
    "lo",
    "vl",
    "po",
    "ma",
];

/// The Junos interface types.
const JUNOS_TYPES: [&str; 9] = ["ge", "xe", "et", "ae", "lo", "irb", "em", "fxp", "vme"];

fn starts_with_ignore_case(cells: &[char], prefix: &str) -> bool {
    let length = prefix.chars().count();
    cells.len() >= length
        && cells
            .iter()
            .zip(prefix.chars())
            .all(|(glyph, expected)| glyph.to_ascii_lowercase() == expected)
}

fn digits_at(cells: &[char], at: usize) -> usize {
    cells.get(at..).map_or(0, |rest| {
        rest.iter()
            .take_while(|glyph| glyph.is_ascii_digit())
            .count()
    })
}

/// A type, a slot path such as `0/0/1` and an optional `.unit`.
fn cisco_interface(cells: &[char]) -> Option<Hit> {
    CISCO_TYPES.iter().find_map(|prefix| {
        if !starts_with_ignore_case(cells, prefix) {
            return None;
        }
        let mut at = prefix.chars().count();
        let first = digits_at(cells, at);
        if first == 0 {
            return None;
        }
        at += first;
        while cells.get(at) == Some(&'/') && digits_at(cells, at + 1) > 0 {
            at += 1 + digits_at(cells, at + 1);
        }
        if cells.get(at) == Some(&'.') && digits_at(cells, at + 1) > 0 {
            at += 1 + digits_at(cells, at + 1);
        }
        Some((at, cells[..at].iter().collect()))
    })
}

/// A Junos type, `-`, `fpc/pic/port` and an optional `.unit`.
fn junos_interface(cells: &[char]) -> Option<Hit> {
    JUNOS_TYPES.iter().find_map(|prefix| {
        let length = prefix.len();
        if cells.get(..length)?.iter().collect::<String>() != *prefix
            || cells.get(length) != Some(&'-')
        {
            return None;
        }
        let mut at = length + 1;
        for slot in 0..3 {
            if slot > 0 {
                if cells.get(at) != Some(&'/') {
                    return None;
                }
                at += 1;
            }
            let digits = digits_at(cells, at);
            if digits == 0 {
                return None;
            }
            at += digits;
        }
        if cells.get(at) == Some(&'.') && digits_at(cells, at + 1) > 0 {
            at += 1 + digits_at(cells, at + 1);
        }
        Some((at, cells[..at].iter().collect()))
    })
}

// ----- hostnames ---------------------------------------------------------------------------

/// Last labels that are file extensions far more often than top-level
/// domains in a terminal: `config.txt`, `main.rs`, `backup.tar.gz`.
const FILE_EXTENSIONS: [&str; 62] = [
    "txt", "log", "conf", "cfg", "rs", "py", "sh", "js", "ts", "json", "md", "yaml", "yml", "xml",
    "html", "htm", "css", "c", "h", "cpp", "hpp", "java", "class", "jar", "zip", "tar", "gz",
    "bz2", "xz", "tgz", "bin", "img", "iso", "pdf", "png", "jpg", "jpeg", "gif", "svg", "csv",
    "tsv", "ini", "toml", "lock", "rb", "pl", "go", "so", "dll", "exe", "bat", "cmd", "diff",
    "patch", "tmp", "bak", "old", "pid", "sock", "service", "rpm", "deb",
];

/// A name of at least two labels whose last label is letters only, which
/// keeps version numbers and file names apart from hostnames.
fn hostname(cells: &[char]) -> Option<Hit> {
    let is_label = |glyph: &char| glyph.is_ascii_alphanumeric() || *glyph == '-';
    let (mut at, mut labels, mut end, mut last) = (0, 0, 0, (0, 0));
    loop {
        let start = at;
        at += cells[start..]
            .iter()
            .take_while(|glyph| is_label(glyph))
            .count();
        if at == start || at - start > 63 || cells[start] == '-' || cells[at - 1] == '-' {
            break;
        }
        labels += 1;
        (end, last) = (at, (start, at));
        if cells.get(at) == Some(&'.') && cells.get(at + 1).is_some_and(char::is_ascii_alphanumeric)
        {
            at += 1;
        } else {
            break;
        }
    }
    if labels < 2 || end > 253 {
        return None;
    }
    let top: String = cells[last.0..last.1]
        .iter()
        .collect::<String>()
        .to_ascii_lowercase();
    let valid_top = (2..=24).contains(&top.len())
        && top.chars().all(|glyph| glyph.is_ascii_alphabetic())
        && !FILE_EXTENSIONS.contains(&top.as_str());
    let name: String = cells[..end].iter().collect();
    valid_top.then(|| (end, name.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests;
