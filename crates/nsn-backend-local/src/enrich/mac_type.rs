//! What kind of address a MAC is, from its own bits and a few well-known
//! prefixes (the old app's `mac_address_type`, `pipeline.rs:411`).

/// A MAC address that is not an ordinary vendor-assigned unicast address.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacType {
    /// What it is.
    pub kind: &'static str,
    /// What that means on a network.
    pub notes: &'static str,
}

const fn kind(kind: &'static str, notes: &'static str) -> MacType {
    MacType { kind, notes }
}

/// The type of `mac` (any form with twelve hex digits), or `None` for a
/// vendor-assigned unicast address, whose section would only repeat the
/// vendor's.
pub fn classify(mac: &str) -> Option<MacType> {
    let digits: String = mac
        .chars()
        .filter(char::is_ascii_hexdigit)
        .map(|digit| digit.to_ascii_uppercase())
        .collect();
    if digits.len() != 12 {
        return None;
    }
    let first = u8::from_str_radix(&digits[..2], 16).ok()?;
    let multicast = first & 0x01 != 0;
    let local = first & 0x02 != 0;
    let (long, short) = (&digits[..6], &digits[..4]);
    let found = if digits == "FFFFFFFFFFFF" {
        kind("Broadcast", "All hosts on the local link")
    } else if long == "01005E" {
        kind("IPv4 multicast", "Maps to a 224.0.0.0/4 multicast group")
    } else if short == "3333" {
        kind("IPv6 multicast", "IPv6 neighbor and link-local multicast")
    } else if long == "0180C2" {
        kind(
            "IEEE 802.1 multicast",
            "Bridge, spanning-tree and LLDP frames",
        )
    } else if long == "00005E" {
        kind(
            "VRRP virtual",
            "Virtual Router Redundancy Protocol: a gateway address, not a real device",
        )
    } else if long == "525400" {
        kind(
            "QEMU/KVM virtual",
            "A virtio NIC on a KVM or QEMU virtual machine",
        )
    } else if short == "0242" {
        kind("Docker virtual", "A Docker container or bridge interface")
    } else if local {
        kind(
            "Locally administered",
            "Software-generated (randomized, VXLAN VTEP, VM, container or bond): no IEEE OUI to look up",
        )
    } else if multicast {
        kind("Multicast", "A group address")
    } else {
        return None;
    };
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind_of(mac: &str) -> Option<&'static str> {
        classify(mac).map(|found| found.kind)
    }

    #[test]
    fn well_known_addresses_are_named() {
        assert_eq!(kind_of("ff:ff:ff:ff:ff:ff"), Some("Broadcast"));
        assert_eq!(kind_of("01:00:5e:00:00:05"), Some("IPv4 multicast"));
        assert_eq!(kind_of("33:33:00:00:00:01"), Some("IPv6 multicast"));
        assert_eq!(kind_of("01:80:c2:00:00:0e"), Some("IEEE 802.1 multicast"));
        assert_eq!(kind_of("00:00:5e:00:01:0a"), Some("VRRP virtual"));
        assert_eq!(kind_of("52:54:00:12:34:56"), Some("QEMU/KVM virtual"));
        assert_eq!(kind_of("02:42:ac:11:00:02"), Some("Docker virtual"));
    }

    #[test]
    fn the_local_and_group_bits_decide_the_rest() {
        assert_eq!(kind_of("0a:11:22:33:44:55"), Some("Locally administered"));
        assert_eq!(kind_of("03:00:00:00:00:01"), Some("Locally administered"));
        assert_eq!(kind_of("09:11:22:33:44:55"), Some("Multicast"));
    }

    #[test]
    fn a_vendor_assigned_unicast_address_has_no_type() {
        assert_eq!(kind_of("00:00:0c:12:34:56"), None);
        assert_eq!(kind_of("0000.0c12.3456"), None);
        assert_eq!(kind_of("00:11:22"), None);
    }
}
