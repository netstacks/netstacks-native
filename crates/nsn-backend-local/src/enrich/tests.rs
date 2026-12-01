use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nsn_backend::{EnrichRequest, EnrichSource, Enrichment, Outcome, SourceAnswer};
use nsn_term::TokenKind;

use super::resolver::fake::FakeResolver;
use super::resolver::{ResolveError, Resolver};
use super::{LocalEnrichment, SOURCE_TIMEOUT};

fn enrichment(resolver: FakeResolver) -> (LocalEnrichment, Arc<FakeResolver>) {
    let resolver = Arc::new(resolver);
    (LocalEnrichment::with_resolver(resolver.clone()), resolver)
}

async fn ask(
    enrichment: &LocalEnrichment,
    kind: TokenKind,
    value: &str,
    sources: &[EnrichSource],
) -> HashMap<EnrichSource, Outcome> {
    let mut answers = enrichment
        .lookup(EnrichRequest {
            kind,
            value: value.to_owned(),
            sources: sources.to_vec(),
        })
        .await;
    let mut found = HashMap::new();
    while let Some(SourceAnswer { source, outcome }) = answers.recv().await {
        found.insert(source, outcome);
    }
    found
}

fn facts(outcome: &Outcome) -> Vec<(&str, &str)> {
    let Outcome::Facts(facts) = outcome else {
        panic!("{outcome:?}");
    };
    facts
        .iter()
        .map(|fact| (fact.label.as_str(), fact.value.as_str()))
        .collect()
}

#[tokio::test]
async fn a_mac_gets_its_vendor_and_its_type() {
    let (enrichment, resolver) = enrichment(FakeResolver::default());
    let answers = ask(
        &enrichment,
        TokenKind::Mac,
        "00:00:0c:12:34:56",
        &EnrichSource::ALL,
    )
    .await;
    // Only the sources that apply to a MAC answer, and none uses DNS.
    assert_eq!(answers.len(), 2);
    let vendor = facts(&answers[&EnrichSource::OuiVendor]);
    assert_eq!(vendor[0].0, "Vendor");
    assert!(vendor[0].1.contains("Cisco"), "{vendor:?}");
    assert_eq!(vendor[1], ("Registry", "MA-L 00000C"));
    assert_eq!(answers[&EnrichSource::MacType], Outcome::Nothing);
    assert_eq!(resolver.queries().len(), 0);
}

#[tokio::test]
async fn a_locally_administered_mac_has_a_type_and_no_vendor() {
    let (enrichment, _) = enrichment(FakeResolver::default());
    let answers = ask(
        &enrichment,
        TokenKind::Mac,
        "02:00:00:00:00:01",
        &[EnrichSource::OuiVendor, EnrichSource::MacType],
    )
    .await;
    assert!(matches!(
        answers[&EnrichSource::OuiVendor],
        Outcome::NotFound(_)
    ));
    assert_eq!(
        facts(&answers[&EnrichSource::MacType])[0].1,
        "Locally administered"
    );
}

#[tokio::test]
async fn an_address_gets_its_ptr_records() {
    let mut fake = FakeResolver::default();
    let address: IpAddr = "10.1.1.1".parse().expect("ip");
    fake.reverse
        .insert(address, Ok(vec!["gw.lab.example".to_owned()]));
    let (enrichment, _) = enrichment(fake);
    let answers = ask(
        &enrichment,
        TokenKind::Ipv4,
        "10.1.1.1",
        &[EnrichSource::Dns],
    )
    .await;
    assert_eq!(
        facts(&answers[&EnrichSource::Dns]),
        [("PTR", "gw.lab.example")]
    );
}

#[tokio::test]
async fn a_hostname_gets_its_addresses() {
    let mut fake = FakeResolver::default();
    fake.forward.insert(
        "core.example.net".to_owned(),
        Ok(vec![
            "192.0.2.1".parse().expect("ip"),
            "2001:db8::1".parse().expect("ip"),
        ]),
    );
    let (enrichment, _) = enrichment(fake);
    let answers = ask(
        &enrichment,
        TokenKind::Hostname,
        "core.example.net",
        &[EnrichSource::Dns, EnrichSource::Asn],
    )
    .await;
    // The AS source has nothing to say about a name.
    assert_eq!(answers.len(), 1);
    assert_eq!(
        facts(&answers[&EnrichSource::Dns]),
        [("A", "192.0.2.1"), ("AAAA", "2001:db8::1")]
    );
}

#[tokio::test]
async fn missing_and_failed_dns_are_told_apart() {
    let mut fake = FakeResolver::default();
    fake.forward.insert(
        "down.example.net".to_owned(),
        Err(ResolveError::Failed("no servers".to_owned())),
    );
    let (enrichment, _) = enrichment(fake);
    let gone = ask(
        &enrichment,
        TokenKind::Hostname,
        "gone.example.net",
        &[EnrichSource::Dns],
    )
    .await;
    assert!(matches!(gone[&EnrichSource::Dns], Outcome::NotFound(_)));
    let down = ask(
        &enrichment,
        TokenKind::Hostname,
        "down.example.net",
        &[EnrichSource::Dns],
    )
    .await;
    assert_eq!(
        down[&EnrichSource::Dns],
        Outcome::Failed("no servers".to_owned())
    );
}

#[tokio::test]
async fn the_asn_source_asks_only_when_it_is_listed() {
    let mut fake = FakeResolver::default();
    fake.txt.insert(
        "8.8.8.8.origin.asn.cymru.com".to_owned(),
        Ok(vec![
            "15169 | 8.8.8.0/24 | US | arin | 2023-12-28".to_owned(),
        ]),
    );
    let (enrichment, resolver) = enrichment(fake);
    // The default card: no AS source, so nothing leaves for Team Cymru.
    ask(
        &enrichment,
        TokenKind::Ipv4,
        "8.8.8.8",
        &[EnrichSource::Dns],
    )
    .await;
    assert!(
        resolver
            .queries()
            .iter()
            .all(|query| !query.contains("cymru"))
    );
    let answers = ask(
        &enrichment,
        TokenKind::Ipv4,
        "8.8.8.8",
        &[EnrichSource::Asn],
    )
    .await;
    assert_eq!(
        facts(&answers[&EnrichSource::Asn])[0],
        ("Origin", "AS15169")
    );
}

#[tokio::test]
async fn a_prefix_gets_its_subnet_facts_with_no_query() {
    let (enrichment, resolver) = enrichment(FakeResolver::default());
    let answers = ask(
        &enrichment,
        TokenKind::Cidr,
        "10.0.0.0/30",
        &EnrichSource::ALL,
    )
    .await;
    assert_eq!(answers.len(), 1);
    let subnet = facts(&answers[&EnrichSource::Subnet]);
    assert!(subnet.contains(&("Usable hosts", "2")), "{subnet:?}");
    assert_eq!(resolver.queries().len(), 0);
}

#[tokio::test]
async fn an_as_number_gets_its_name() {
    let mut fake = FakeResolver::default();
    fake.txt.insert(
        "AS64500.asn.cymru.com".to_owned(),
        Ok(vec![
            "64500 | ZZ | lacnic | 2010-01-01 | EXAMPLE-AS".to_owned(),
        ]),
    );
    let (enrichment, _) = enrichment(fake);
    let answers = ask(&enrichment, TokenKind::Asn, "AS64500", &[EnrichSource::Asn]).await;
    assert!(facts(&answers[&EnrichSource::Asn]).contains(&("Name", "EXAMPLE-AS")));
}

#[tokio::test(start_paused = true)]
async fn an_answer_is_cached_for_300_seconds_and_a_failure_is_not() {
    let mut fake = FakeResolver::default();
    let address: IpAddr = "10.1.1.1".parse().expect("ip");
    fake.reverse.insert(address, Ok(vec!["gw".to_owned()]));
    fake.forward.insert(
        "down.example.net".to_owned(),
        Err(ResolveError::Failed("no servers".to_owned())),
    );
    let (enrichment, resolver) = enrichment(fake);
    for _ in 0..2 {
        ask(
            &enrichment,
            TokenKind::Ipv4,
            "10.1.1.1",
            &[EnrichSource::Dns],
        )
        .await;
        ask(
            &enrichment,
            TokenKind::Hostname,
            "down.example.net",
            &[EnrichSource::Dns],
        )
        .await;
    }
    assert_eq!(
        resolver.queries(),
        ["ptr 10.1.1.1", "ip down.example.net", "ip down.example.net"]
    );
    tokio::time::advance(Duration::from_secs(301)).await;
    ask(
        &enrichment,
        TokenKind::Ipv4,
        "10.1.1.1",
        &[EnrichSource::Dns],
    )
    .await;
    assert_eq!(resolver.queries().len(), 4);
}

/// A resolver whose servers never answer.
struct Silent;

#[async_trait]
impl Resolver for Silent {
    async fn reverse(&self, _address: IpAddr) -> Result<Vec<String>, ResolveError> {
        std::future::pending().await
    }

    async fn forward(&self, _name: &str) -> Result<Vec<IpAddr>, ResolveError> {
        std::future::pending().await
    }

    async fn txt(&self, _name: &str) -> Result<Vec<String>, ResolveError> {
        std::future::pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn a_slow_source_does_not_hold_back_the_others_and_then_times_out() {
    let enrichment = LocalEnrichment::with_resolver(Arc::new(Silent));
    let mut answers = enrichment
        .lookup(EnrichRequest {
            kind: TokenKind::Mac,
            value: "00:00:0c:00:00:01".to_owned(),
            sources: vec![EnrichSource::OuiVendor],
        })
        .await;
    assert!(matches!(
        answers.recv().await.map(|answer| answer.outcome),
        Some(Outcome::Facts(_))
    ));
    assert!(answers.recv().await.is_none());

    let mut answers = enrichment
        .lookup(EnrichRequest {
            kind: TokenKind::Ipv4,
            value: "10.0.0.1".to_owned(),
            sources: vec![EnrichSource::Dns, EnrichSource::Subnet],
        })
        .await;
    let started = tokio::time::Instant::now();
    let answer = answers.recv().await.expect("answer");
    assert_eq!(answer.source, EnrichSource::Dns);
    assert!(matches!(answer.outcome, Outcome::Failed(_)));
    assert!(started.elapsed() >= SOURCE_TIMEOUT);
    assert!(answers.recv().await.is_none());
}
