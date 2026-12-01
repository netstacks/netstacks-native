//! Canonical object identity.
//!
//! Every fact resolver and the intent parser emit [`ObjectRef`]s, so the
//! session-path check is a plain set-membership test. Interface names go
//! through one normaliser so `Gi1/0/24`, `gig 1/0/24` and
//! `GigabitEthernet1/0/24` are the same object. Ported from the old app's
//! `agent/src/guard/object.rs`.

use std::fmt;

/// A canonical reference to a network object, scoped to a device.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum ObjectRef {
    /// A physical or logical interface that is not an SVI.
    Interface {
        /// The device the object is on.
        device: String,
        /// The interface's canonical name.
        name: String,
    },
    /// A switched virtual interface.
    Svi {
        /// The device the object is on.
        device: String,
        /// The VLAN the interface routes.
        vlan: u16,
    },
    /// A VLAN.
    Vlan {
        /// The device the object is on.
        device: String,
        /// The VLAN's id.
        id: u16,
    },
    /// An access list.
    Acl {
        /// The device the object is on.
        device: String,
        /// The list's name or number.
        name: String,
    },
}

impl ObjectRef {
    /// Build an interface object from any accepted spelling. `VlanN` is
    /// classified as an SVI so it matches the routing-table view of it.
    #[must_use]
    pub fn interface(device: &str, raw_name: &str) -> Option<Self> {
        let name = normalize_interface(raw_name)?;
        if let Some(vlan) = name
            .strip_prefix("Vlan")
            .and_then(|vlan| vlan.parse::<u16>().ok())
        {
            return Some(Self::Svi {
                device: device.to_owned(),
                vlan,
            });
        }
        Some(Self::Interface {
            device: device.to_owned(),
            name,
        })
    }
}

impl fmt::Display for ObjectRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Interface { device, name } => write!(formatter, "iface:{device}:{name}"),
            Self::Svi { device, vlan } => write!(formatter, "svi:{device}:Vlan{vlan}"),
            Self::Vlan { device, id } => write!(formatter, "vlan:{device}:{id}"),
            Self::Acl { device, name } => write!(formatter, "acl:{device}:{name}"),
        }
    }
}

/// Short forms IOS-XE prints or accepts that are not plain prefixes of the
/// canonical name, or that would otherwise be ambiguous.
const INTERFACE_ALIASES: &[(&str, &str)] = &[
    ("gi", "GigabitEthernet"),
    ("gig", "GigabitEthernet"),
    ("te", "TenGigabitEthernet"),
    ("ten", "TenGigabitEthernet"),
    ("tw", "TwoGigabitEthernet"),
    ("twe", "TwentyFiveGigE"),
    ("fo", "FortyGigabitEthernet"),
    ("hu", "HundredGigE"),
    ("fa", "FastEthernet"),
    ("et", "Ethernet"),
    ("eth", "Ethernet"),
    ("po", "Port-channel"),
    ("vl", "Vlan"),
    ("lo", "Loopback"),
    ("tu", "Tunnel"),
    ("ap", "AppGigabitEthernet"),
    ("bd", "BDI"),
];

/// Canonical interface type names, as IOS-XE prints them in `show run`.
const CANONICAL_TYPES: &[&str] = &[
    "GigabitEthernet",
    "TenGigabitEthernet",
    "TwoGigabitEthernet",
    "TwentyFiveGigE",
    "FortyGigabitEthernet",
    "HundredGigE",
    "FastEthernet",
    "Ethernet",
    "Port-channel",
    "Vlan",
    "Loopback",
    "Tunnel",
    "AppGigabitEthernet",
    "BDI",
];

/// Normalise an interface name to its canonical spelling.
///
/// Accepts the explicit aliases (`Gi`, `Te`, `Po`, ...) and any unambiguous
/// prefix of a canonical type (`gigabit1/0/24`), with or without a space
/// before the number. Returns `None` for ambiguous prefixes (`t1/0/1` could be
/// `Ten`, `Two`, `TwentyFive` or `Tunnel`) and for anything that does not look like
/// `<type><number-path>`.
#[must_use]
pub fn normalize_interface(raw: &str) -> Option<String> {
    let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    let digit_at = compact.find(|c: char| c.is_ascii_digit())?;
    let (prefix, rest) = compact.split_at(digit_at);
    if prefix.is_empty() || rest.is_empty() {
        return None;
    }
    if !rest
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '/' | '.' | ':'))
    {
        return None;
    }
    let prefix = prefix.to_ascii_lowercase();
    let canonical = if let Some((_, canonical)) =
        INTERFACE_ALIASES.iter().find(|(alias, _)| *alias == prefix)
    {
        *canonical
    } else {
        let mut matches = CANONICAL_TYPES
            .iter()
            .filter(|canonical| canonical.to_ascii_lowercase().starts_with(&prefix));
        let first = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        first
    };
    Some(format!("{canonical}{rest}"))
}

/// Expand an IOS VLAN list (`1,10,20-25`) into individual ids. Non-numeric
/// tokens (`none`, `all`) are skipped.
#[must_use]
pub fn parse_vlan_list(spec: &str) -> Vec<u16> {
    let mut out = Vec::new();
    for token in spec.split(',') {
        let token = token.trim();
        if let Some((first, last)) = token.split_once('-') {
            if let (Ok(first), Ok(last)) = (first.trim().parse::<u16>(), last.trim().parse::<u16>())
                && first <= last
            {
                out.extend(first..=last);
            }
        } else if let Ok(id) = token.parse::<u16>() {
            out.push(id);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_common_spellings() {
        for raw in [
            "Gi1/0/24",
            "gi1/0/24",
            "gig 1/0/24",
            "GigabitEthernet1/0/24",
            "gigabit1/0/24",
        ] {
            assert_eq!(
                normalize_interface(raw).as_deref(),
                Some("GigabitEthernet1/0/24"),
                "{raw}"
            );
        }
        assert_eq!(
            normalize_interface("Te1/1/1").as_deref(),
            Some("TenGigabitEthernet1/1/1")
        );
        assert_eq!(
            normalize_interface("Twe1/0/1").as_deref(),
            Some("TwentyFiveGigE1/0/1")
        );
        assert_eq!(
            normalize_interface("Tw1/0/1").as_deref(),
            Some("TwoGigabitEthernet1/0/1")
        );
        assert_eq!(
            normalize_interface("Po10").as_deref(),
            Some("Port-channel10")
        );
        assert_eq!(normalize_interface("vlan 10").as_deref(), Some("Vlan10"));
        assert_eq!(normalize_interface("Lo0").as_deref(), Some("Loopback0"));
    }

    #[test]
    fn rejects_ambiguous_or_malformed() {
        for raw in [
            "t1/0/1",
            "f0/1",
            "Gi",
            "1/0/24",
            "Gi1/0/24 shutdown",
            "Xy1/1",
        ] {
            assert_eq!(normalize_interface(raw), None, "{raw}");
        }
    }

    #[test]
    fn svi_is_classified_from_interface_name() {
        assert_eq!(
            ObjectRef::interface("sw1", "vl10"),
            Some(ObjectRef::Svi {
                device: "sw1".into(),
                vlan: 10
            })
        );
        assert_eq!(
            ObjectRef::interface("sw1", "Gi1/0/24")
                .expect("an interface")
                .to_string(),
            "iface:sw1:GigabitEthernet1/0/24"
        );
        assert_eq!(
            ObjectRef::interface("sw1", "vl10")
                .expect("an SVI")
                .to_string(),
            "svi:sw1:Vlan10"
        );
    }

    #[test]
    fn vlan_lists_expand() {
        assert_eq!(parse_vlan_list("1,10,20-22"), vec![1, 10, 20, 21, 22]);
        assert_eq!(parse_vlan_list("none"), Vec::<u16>::new());
        assert_eq!(parse_vlan_list("1-4094").len(), 4094);
    }
}
