//! AS lookups through Team Cymru's IP-to-ASN DNS service.
//!
//! `d.c.b.a.origin.asn.cymru.com` (and `origin6` for IPv6) answers with the
//! origin AS and its prefix; `AS<n>.asn.cymru.com` answers with the AS's
//! name. The service is a third party that sees the address looked up, so
//! the source is opt-in, and an address that is not on the public Internet
//! is never sent.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use nsn_backend::{Fact, Outcome};

use super::resolver::{ResolveError, Resolver};

/// The record name that answers for the origin of `address`.
pub fn origin_name(address: IpAddr) -> String {
    match address {
        IpAddr::V4(address) => {
            let [a, b, c, d] = address.octets();
            format!("{d}.{c}.{b}.{a}.origin.asn.cymru.com")
        }
        IpAddr::V6(address) => {
            let nibbles: Vec<String> = address
                .octets()
                .iter()
                .flat_map(|byte| [byte >> 4, byte & 0x0f])
                .rev()
                .map(|nibble| format!("{nibble:x}"))
                .collect();
            format!("{}.origin6.asn.cymru.com", nibbles.join("."))
        }
    }
}

/// The record name that answers for the name of AS `number`.
pub fn name_name(number: u32) -> String {
    format!("AS{number}.asn.cymru.com")
}

/// The fields of a TXT answer, split at `|` and trimmed.
fn fields(txt: &str) -> Vec<&str> {
    txt.split('|').map(str::trim).collect()
}

/// An origin answer: `15169 | 8.8.8.0/24 | US | arin | 2023-12-28`.
#[derive(Debug, Eq, PartialEq)]
pub struct Origin {
    /// The origin AS numbers; a prefix may have several.
    pub asns: Vec<u32>,
    /// The announced prefix.
    pub prefix: String,
    /// The country code.
    pub country: String,
    /// The regional registry.
    pub registry: String,
    /// The allocation date.
    pub allocated: String,
}

/// Parse an origin answer.
pub fn parse_origin(txt: &str) -> Option<Origin> {
    let [asns, prefix, country, registry, allocated] = fields(txt).try_into().ok()?;
    let asns: Vec<u32> = asns
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    (!asns.is_empty()).then(|| Origin {
        asns,
        prefix: prefix.to_owned(),
        country: country.to_owned(),
        registry: registry.to_owned(),
        allocated: allocated.to_owned(),
    })
}

/// A name answer: `15169 | US | arin | 2000-03-30 | GOOGLE, US`.
#[derive(Debug, Eq, PartialEq)]
pub struct AsName {
    /// The AS number.
    pub number: u32,
    /// The country code.
    pub country: String,
    /// The regional registry.
    pub registry: String,
    /// The allocation date.
    pub allocated: String,
    /// The AS's name.
    pub name: String,
}

/// Parse a name answer.
pub fn parse_name(txt: &str) -> Option<AsName> {
    let [number, country, registry, allocated, name] = fields(txt).try_into().ok()?;
    Some(AsName {
        number: number.parse().ok()?,
        country: country.to_owned(),
        registry: registry.to_owned(),
        allocated: allocated.to_owned(),
        name: name.to_owned(),
    })
}

/// Whether `address` is routed on the public Internet. Anything else is
/// not worth asking about, and is never sent to the service.
pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => is_public_v6(address),
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_broadcast()
        || address.is_unspecified()
        || address.is_multicast()
        || a == 0
        // Shared address space (RFC 6598), the IETF protocol block and the
        // documentation ranges, then everything reserved from 240.
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 0 && c == 2)
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
        || a >= 240)
}

fn is_public_v6(address: Ipv6Addr) -> bool {
    let first = address.segments()[0];
    !(address.is_loopback()
        || address.is_unspecified()
        || address.is_multicast()
        // Unique local fc00::/7, link-local fe80::/10 and documentation 2001:db8::/32.
        || first & 0xfe00 == 0xfc00
        || first & 0xffc0 == 0xfe80
        || (first == 0x2001 && address.segments()[1] == 0x0db8))
}

/// The origin AS of `address` and its name.
pub async fn lookup_address(resolver: &dyn Resolver, address: IpAddr) -> Outcome {
    if !is_public(address) {
        return Outcome::NotFound("Not a public address, so it was not sent".to_owned());
    }
    let answers = match resolver.txt(&origin_name(address)).await {
        Ok(answers) => answers,
        Err(ResolveError::NotFound) => return Outcome::NotFound("No origin AS".to_owned()),
        Err(ResolveError::Failed(reason)) => return Outcome::Failed(reason),
    };
    let Some(origin) = answers.iter().find_map(|txt| parse_origin(txt)) else {
        return Outcome::Failed("The service's answer was not understood".to_owned());
    };
    let mut facts = vec![
        Fact::new(
            "Origin",
            origin
                .asns
                .iter()
                .map(|number| format!("AS{number}"))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        Fact::new("Prefix", origin.prefix),
    ];
    // The first origin's name; failing to get it leaves the rest.
    if let Ok(names) = resolver.txt(&name_name(origin.asns[0])).await
        && let Some(name) = names.iter().find_map(|txt| parse_name(txt))
    {
        facts.push(Fact::new("Name", name.name));
    }
    facts.push(Fact::new("Country", origin.country));
    facts.push(Fact::new("Registry", origin.registry));
    facts.push(Fact::new("Allocated", origin.allocated));
    Outcome::Facts(facts)
}

/// The name of AS `number`.
pub async fn lookup_number(resolver: &dyn Resolver, number: u32) -> Outcome {
    match resolver.txt(&name_name(number)).await {
        Ok(answers) => match answers.iter().find_map(|txt| parse_name(txt)) {
            Some(found) => Outcome::Facts(vec![
                Fact::new("AS", format!("AS{}", found.number)),
                Fact::new("Name", found.name),
                Fact::new("Country", found.country),
                Fact::new("Registry", found.registry),
                Fact::new("Allocated", found.allocated),
            ]),
            None => Outcome::Failed("The service's answer was not understood".to_owned()),
        },
        Err(ResolveError::NotFound) => Outcome::NotFound("No such AS".to_owned()),
        Err(ResolveError::Failed(reason)) => Outcome::Failed(reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enrich::resolver::fake::FakeResolver;

    fn answer(text: &str) -> Vec<String> {
        vec![text.to_owned()]
    }

    #[test]
    fn record_names_reverse_the_address() {
        assert_eq!(
            origin_name("8.8.4.1".parse().expect("ip")),
            "1.4.8.8.origin.asn.cymru.com"
        );
        assert_eq!(
            origin_name("2001:db8::1".parse().expect("ip")),
            "1.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.8.b.d.0.1.0.0.2.origin6.asn.cymru.com"
        );
        assert_eq!(name_name(15169), "AS15169.asn.cymru.com");
    }

    #[test]
    fn origin_and_name_answers_parse() {
        assert_eq!(
            parse_origin("15169 | 8.8.8.0/24 | US | arin | 2023-12-28"),
            Some(Origin {
                asns: vec![15169],
                prefix: "8.8.8.0/24".to_owned(),
                country: "US".to_owned(),
                registry: "arin".to_owned(),
                allocated: "2023-12-28".to_owned(),
            })
        );
        assert_eq!(
            parse_origin("1 2 | 10.0.0.0/8 | | ripencc |").map(|origin| origin.asns),
            Some(vec![1, 2])
        );
        assert_eq!(
            parse_name("15169 | US | arin | 2000-03-30 | GOOGLE, US"),
            Some(AsName {
                number: 15169,
                country: "US".to_owned(),
                registry: "arin".to_owned(),
                allocated: "2000-03-30".to_owned(),
                name: "GOOGLE, US".to_owned(),
            })
        );
    }

    #[test]
    fn answers_that_are_not_the_service_format_do_not_parse() {
        assert_eq!(parse_origin("15169 | 8.8.8.0/24"), None);
        assert_eq!(parse_origin("x | 8.8.8.0/24 | US | arin | d"), None);
        assert_eq!(parse_origin(" | 8.8.8.0/24 | US | arin | d"), None);
        assert_eq!(parse_name("x | US | arin | d | NAME"), None);
        assert_eq!(parse_name(""), None);
    }

    #[test]
    fn only_public_addresses_are_sent() {
        for private in [
            "10.1.1.1",
            "172.16.0.1",
            "192.168.0.1",
            "127.0.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.1.2.3",
            "224.0.0.5",
            "255.255.255.255",
            "192.0.2.1",
            "198.51.100.7",
            "203.0.113.9",
            "240.0.0.1",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "ff02::1",
            "2001:db8::1",
        ] {
            assert!(!is_public(private.parse().expect("ip")), "{private}");
        }
        for public in [
            "8.8.8.8",
            "1.1.1.1",
            "100.128.0.1",
            "172.32.0.1",
            "2606:4700::1111",
        ] {
            assert!(is_public(public.parse().expect("ip")), "{public}");
        }
    }

    #[tokio::test]
    async fn an_address_gets_its_origin_and_the_name_of_the_as() {
        let mut resolver = FakeResolver::default();
        resolver.txt.insert(
            "8.8.8.8.origin.asn.cymru.com".to_owned(),
            Ok(answer("15169 | 8.8.8.0/24 | US | arin | 2023-12-28")),
        );
        resolver.txt.insert(
            "AS15169.asn.cymru.com".to_owned(),
            Ok(answer("15169 | US | arin | 2000-03-30 | GOOGLE, US")),
        );
        let outcome = lookup_address(&resolver, "8.8.8.8".parse().expect("ip")).await;
        let Outcome::Facts(facts) = outcome else {
            panic!("{outcome:?}");
        };
        let shown: Vec<(&str, &str)> = facts
            .iter()
            .map(|fact| (fact.label.as_str(), fact.value.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Origin", "AS15169"),
                ("Prefix", "8.8.8.0/24"),
                ("Name", "GOOGLE, US"),
                ("Country", "US"),
                ("Registry", "arin"),
                ("Allocated", "2023-12-28"),
            ]
        );
    }

    #[tokio::test]
    async fn the_origin_stands_when_the_name_lookup_fails() {
        let mut resolver = FakeResolver::default();
        resolver.txt.insert(
            "8.8.8.8.origin.asn.cymru.com".to_owned(),
            Ok(answer("15169 | 8.8.8.0/24 | US | arin | 2023-12-28")),
        );
        let outcome = lookup_address(&resolver, "8.8.8.8".parse().expect("ip")).await;
        let Outcome::Facts(facts) = outcome else {
            panic!("{outcome:?}");
        };
        assert!(facts.iter().all(|fact| fact.label != "Name"));
        assert_eq!(facts[0].value, "AS15169");
    }

    #[tokio::test]
    async fn a_private_address_is_never_sent() {
        let resolver = FakeResolver::default();
        let outcome = lookup_address(&resolver, "10.1.1.1".parse().expect("ip")).await;
        assert!(matches!(outcome, Outcome::NotFound(_)), "{outcome:?}");
        assert_eq!(resolver.queries().len(), 0);
    }

    #[tokio::test]
    async fn missing_and_broken_answers_are_told_apart() {
        let mut resolver = FakeResolver::default();
        let address: IpAddr = "8.8.8.8".parse().expect("ip");
        assert_eq!(
            lookup_address(&resolver, address).await,
            Outcome::NotFound("No origin AS".to_owned())
        );
        resolver.txt.insert(
            "8.8.8.8.origin.asn.cymru.com".to_owned(),
            Err(ResolveError::Failed("timed out".to_owned())),
        );
        assert_eq!(
            lookup_address(&resolver, address).await,
            Outcome::Failed("timed out".to_owned())
        );
        resolver.txt.insert(
            "8.8.8.8.origin.asn.cymru.com".to_owned(),
            Ok(answer("garbage")),
        );
        assert!(matches!(
            lookup_address(&resolver, address).await,
            Outcome::Failed(_)
        ));
    }

    #[tokio::test]
    async fn an_as_number_gets_its_name() {
        let mut resolver = FakeResolver::default();
        resolver.txt.insert(
            "AS64500.asn.cymru.com".to_owned(),
            Ok(answer("64500 | ZZ | lacnic | 2010-01-01 | EXAMPLE-AS")),
        );
        let Outcome::Facts(facts) = lookup_number(&resolver, 64500).await else {
            panic!("facts");
        };
        assert_eq!(facts[0], Fact::new("AS", "AS64500"));
        assert_eq!(facts[1], Fact::new("Name", "EXAMPLE-AS"));
        assert_eq!(
            lookup_number(&resolver, 1).await,
            Outcome::NotFound("No such AS".to_owned())
        );
    }
}
