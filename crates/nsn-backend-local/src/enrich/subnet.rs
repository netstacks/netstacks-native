//! The facts of a prefix, worked out locally: no lookup, nothing sent.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

use nsn_backend::Fact;

/// The facts of `value`, a prefix as `address/length` (either family).
///
/// # Errors
///
/// A message when `value` is not an address and a length that fits it.
pub fn facts(value: &str) -> Result<Vec<Fact>, String> {
    let (address, length) = value
        .split_once('/')
        .ok_or_else(|| "Not a prefix".to_owned())?;
    let length: u8 = length
        .parse()
        .map_err(|_| "Not a prefix length".to_owned())?;
    if let Ok(address) = Ipv4Addr::from_str(address) {
        if length > 32 {
            return Err("An IPv4 prefix is at most 32 bits".to_owned());
        }
        Ok(v4(address, length))
    } else if let Ok(address) = Ipv6Addr::from_str(address) {
        if length > 128 {
            return Err("An IPv6 prefix is at most 128 bits".to_owned());
        }
        Ok(v6(address, length))
    } else {
        Err("Not an address".to_owned())
    }
}

fn v4(address: Ipv4Addr, length: u8) -> Vec<Fact> {
    let mask = u32::MAX.checked_shl(u32::from(32 - length)).unwrap_or(0);
    let wildcard = !mask;
    let bits = u32::from(address);
    let network = bits & mask;
    let broadcast = network | wildcard;
    let total = u64::from(wildcard) + 1;
    let usable = match length {
        32 => 1,
        31 => 2,
        _ => total - 2,
    };
    let mut facts = vec![Fact::new(
        "Network",
        format!("{}/{length}", Ipv4Addr::from(network)),
    )];
    if bits != network {
        facts.push(Fact::new("Address", address.to_string()));
    }
    facts.push(Fact::new("Netmask", Ipv4Addr::from(mask).to_string()));
    facts.push(Fact::new("Wildcard", Ipv4Addr::from(wildcard).to_string()));
    if length <= 30 {
        facts.push(Fact::new(
            "Broadcast",
            Ipv4Addr::from(broadcast).to_string(),
        ));
        facts.push(Fact::new(
            "First host",
            Ipv4Addr::from(network + 1).to_string(),
        ));
        facts.push(Fact::new(
            "Last host",
            Ipv4Addr::from(broadcast - 1).to_string(),
        ));
    } else if length == 31 {
        // A point-to-point link: both addresses are hosts (RFC 3021).
        facts.push(Fact::new("First host", Ipv4Addr::from(network).to_string()));
        facts.push(Fact::new(
            "Last host",
            Ipv4Addr::from(broadcast).to_string(),
        ));
    }
    facts.push(Fact::new("Usable hosts", usable.to_string()));
    facts
}

fn v6(address: Ipv6Addr, length: u8) -> Vec<Fact> {
    let mask = u128::MAX.checked_shl(u32::from(128 - length)).unwrap_or(0);
    let bits = u128::from(address);
    let network = bits & mask;
    let last = network | !mask;
    let mut facts = vec![Fact::new(
        "Network",
        format!("{}/{length}", Ipv6Addr::from(network)),
    )];
    if bits != network {
        facts.push(Fact::new("Address", address.to_string()));
    }
    facts.push(Fact::new(
        "First address",
        Ipv6Addr::from(network).to_string(),
    ));
    facts.push(Fact::new("Last address", Ipv6Addr::from(last).to_string()));
    facts.push(Fact::new(
        "Addresses",
        match 128 - length {
            128 => "2^128".to_owned(),
            host_bits => (1u128 << host_bits).to_string(),
        },
    ));
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(value: &str) -> Vec<(String, String)> {
        facts(value)
            .expect("facts")
            .into_iter()
            .map(|fact| (fact.label, fact.value))
            .collect()
    }

    fn get(value: &str, label: &str) -> Option<String> {
        pairs(value)
            .into_iter()
            .find(|(name, _)| name == label)
            .map(|(_, value)| value)
    }

    #[test]
    fn a_v4_prefix_has_its_network_masks_and_hosts() {
        assert_eq!(
            pairs("10.1.2.0/24"),
            [
                ("Network", "10.1.2.0/24"),
                ("Netmask", "255.255.255.0"),
                ("Wildcard", "0.0.0.255"),
                ("Broadcast", "10.1.2.255"),
                ("First host", "10.1.2.1"),
                ("Last host", "10.1.2.254"),
                ("Usable hosts", "254"),
            ]
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
        );
    }

    #[test]
    fn host_bits_in_the_address_show_as_the_address() {
        assert_eq!(
            get("192.168.1.77/26", "Network").as_deref(),
            Some("192.168.1.64/26")
        );
        assert_eq!(
            get("192.168.1.77/26", "Address").as_deref(),
            Some("192.168.1.77")
        );
        assert_eq!(
            get("192.168.1.77/26", "Broadcast").as_deref(),
            Some("192.168.1.127")
        );
        assert_eq!(
            get("192.168.1.77/26", "Usable hosts").as_deref(),
            Some("62")
        );
        assert_eq!(get("192.168.1.0/26", "Address"), None);
    }

    #[test]
    fn the_smallest_and_largest_v4_prefixes() {
        assert_eq!(get("10.0.0.0/8", "Netmask").as_deref(), Some("255.0.0.0"));
        assert_eq!(
            get("10.0.0.0/8", "Usable hosts").as_deref(),
            Some("16777214")
        );
        assert_eq!(get("0.0.0.0/0", "Netmask").as_deref(), Some("0.0.0.0"));
        assert_eq!(
            get("0.0.0.0/0", "Wildcard").as_deref(),
            Some("255.255.255.255")
        );
        assert_eq!(
            get("0.0.0.0/0", "Usable hosts").as_deref(),
            Some("4294967294")
        );
        assert_eq!(get("10.0.0.1/32", "Usable hosts").as_deref(), Some("1"));
        assert_eq!(get("10.0.0.1/32", "Broadcast"), None);
    }

    #[test]
    fn a_v4_31_is_a_point_to_point_link_with_two_hosts() {
        assert_eq!(get("10.0.0.4/31", "Usable hosts").as_deref(), Some("2"));
        assert_eq!(
            get("10.0.0.4/31", "First host").as_deref(),
            Some("10.0.0.4")
        );
        assert_eq!(get("10.0.0.4/31", "Last host").as_deref(), Some("10.0.0.5"));
        assert_eq!(get("10.0.0.4/31", "Broadcast"), None);
    }

    #[test]
    fn a_v6_prefix_has_its_range_and_size() {
        assert_eq!(
            get("2001:db8::/32", "Network").as_deref(),
            Some("2001:db8::/32")
        );
        assert_eq!(
            get("2001:db8::/32", "First address").as_deref(),
            Some("2001:db8::")
        );
        assert_eq!(
            get("2001:db8::/32", "Last address").as_deref(),
            Some("2001:db8:ffff:ffff:ffff:ffff:ffff:ffff")
        );
        assert_eq!(
            get("2001:db8::/32", "Addresses").as_deref(),
            Some("79228162514264337593543950336")
        );
        assert_eq!(
            get("2001:db8::5/64", "Address").as_deref(),
            Some("2001:db8::5")
        );
        assert_eq!(
            get("2001:db8::5/64", "Network").as_deref(),
            Some("2001:db8::/64")
        );
        assert_eq!(get("2001:db8::1/128", "Addresses").as_deref(), Some("1"));
        assert_eq!(get("::/0", "Addresses").as_deref(), Some("2^128"));
        assert_eq!(
            get("::/0", "Last address").as_deref(),
            Some("ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff")
        );
        assert_eq!(
            get("2001:db8::/1", "Addresses").as_deref(),
            Some("170141183460469231731687303715884105728")
        );
    }

    #[test]
    fn anything_else_is_an_error() {
        assert!(facts("10.0.0.0").is_err());
        assert!(facts("10.0.0.0/33").is_err());
        assert!(facts("2001:db8::/129").is_err());
        assert!(facts("10.0.0.0/x").is_err());
        assert!(facts("example.com/24").is_err());
    }
}
