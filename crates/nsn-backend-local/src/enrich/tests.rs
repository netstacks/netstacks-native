use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nsn_backend::{EnrichRequest, EnrichSource, Enrichment, Fact, Outcome, SourceAnswer};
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
        .lookup(EnrichRequest::local(
            kind,
            value.to_owned(),
            sources.to_vec(),
        ))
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
        .lookup(EnrichRequest::local(
            TokenKind::Mac,
            "00:00:0c:00:00:01",
            vec![EnrichSource::OuiVendor],
        ))
        .await;
    assert!(matches!(
        answers.recv().await.map(|answer| answer.outcome),
        Some(Outcome::Facts(_))
    ));
    assert!(answers.recv().await.is_none());

    let mut answers = enrichment
        .lookup(EnrichRequest::local(
            TokenKind::Ipv4,
            "10.0.0.1",
            vec![EnrichSource::Dns, EnrichSource::Subnet],
        ))
        .await;
    let started = tokio::time::Instant::now();
    let answer = answers.recv().await.expect("answer");
    assert_eq!(answer.source, EnrichSource::Dns);
    assert!(matches!(answer.outcome, Outcome::Failed(_)));
    assert!(started.elapsed() >= SOURCE_TIMEOUT);
    assert!(answers.recv().await.is_none());
}

// ─── integrations ──────────────────────────────────────────────────────────

/// A transport that answers from one canned result, recording every request
/// it served (URL and auth) so tests can assert what was asked.
#[derive(Default)]
struct FakeTransport {
    replies: std::sync::Mutex<Vec<(String, Option<String>)>>,
    answer: Option<Result<serde_json::Value, String>>,
}

#[async_trait]
impl super::integrations::Transport for FakeTransport {
    async fn get(
        &self,
        url: &str,
        auth: Option<&str>,
    ) -> Result<Option<serde_json::Value>, String> {
        self.replies
            .lock()
            .expect("unpoisoned")
            .push((url.to_owned(), auth.map(str::to_owned)));
        match self.answer.clone() {
            Some(Ok(value)) => Ok(Some(value)),
            Some(Err(reason)) => Err(reason),
            None => Ok(None),
        }
    }
}

/// What the enrichment asked of the "network", in order: URL and auth.
type CallLog = Arc<std::sync::Mutex<Vec<(String, Option<String>)>>>;

fn integration_enrichment(transport: FakeTransport) -> (LocalEnrichment, CallLog) {
    // The recorder is handed back separately so tests can inspect what the
    // enrichment asked of the "network".
    let recorder = Arc::new(std::sync::Mutex::new(Vec::new()));
    let resolver = Arc::new(FakeResolver::default());
    let transport: Arc<dyn super::integrations::Transport> = Arc::new(RecordingTransport {
        answer: transport.answer,
        log: Arc::clone(&recorder),
    });
    (LocalEnrichment::with_all(resolver, transport), recorder)
}

/// The transport that serves the canned answer while logging to a shared
/// list, which [`FakeTransport`] alone cannot do once moved into an `Arc`.
struct RecordingTransport {
    answer: Option<Result<serde_json::Value, String>>,
    log: CallLog,
}

#[async_trait]
impl super::integrations::Transport for RecordingTransport {
    async fn get(
        &self,
        url: &str,
        auth: Option<&str>,
    ) -> Result<Option<serde_json::Value>, String> {
        self.log
            .lock()
            .expect("unpoisoned")
            .push((url.to_owned(), auth.map(str::to_owned)));
        match self.answer.clone() {
            Some(Ok(value)) => Ok(Some(value)),
            Some(Err(reason)) => Err(reason),
            None => Ok(None),
        }
    }
}

fn integrations_with_urls() -> nsn_backend::Integrations {
    nsn_backend::Integrations {
        crawler_base_url: "https://crawler.example".to_owned(),
        netbox_base_url: "https://netbox.example".to_owned(),
        netbox_api_token: "tok".to_owned(),
    }
}

fn session() -> nsn_backend::SessionInfo {
    nsn_backend::SessionInfo {
        host: "sw1.example".to_owned(),
        name: "core switch".to_owned(),
    }
}

async fn ask_integrations(
    enrichment: &LocalEnrichment,
    kind: TokenKind,
    value: &str,
    sources: &[EnrichSource],
    integrations: nsn_backend::Integrations,
    session: Option<nsn_backend::SessionInfo>,
) -> HashMap<EnrichSource, Outcome> {
    let mut request = EnrichRequest::local(kind, value.to_owned(), sources.to_vec());
    request.integrations = integrations;
    request.session = session;
    let mut answers = enrichment.lookup(request).await;
    let mut found = HashMap::new();
    while let Some(SourceAnswer { source, outcome }) = answers.recv().await {
        found.insert(source, outcome);
    }
    found
}

#[tokio::test]
async fn a_crawler_device_question_becomes_facts_from_the_search_answer() {
    let (enrichment, log) = integration_enrichment(FakeTransport {
        answer: Some(Ok(serde_json::json!([{
            "name": "sw1.example",
            "vendor": "Arista",
            "model": "7050X3",
            "os": "EOS 4.34F",
            "uptime": 172_800
        }]))),
        ..FakeTransport::default()
    });
    let answers = ask_integrations(
        &enrichment,
        TokenKind::Ipv4,
        "10.0.0.1",
        &[EnrichSource::CrawlerDevice],
        integrations_with_urls(),
        None,
    )
    .await;
    let Outcome::Record { facts: found, raw } = &answers[&EnrichSource::CrawlerDevice] else {
        panic!("{:?}", answers[&EnrichSource::CrawlerDevice]);
    };
    assert_eq!(
        found
            .iter()
            .map(|fact| (fact.label.as_str(), fact.value.as_str()))
            .collect::<Vec<_>>(),
        [
            ("Name", "sw1.example"),
            ("Vendor", "Arista"),
            ("Model", "7050X3"),
            ("OS", "EOS 4.34F"),
            ("Uptime", "2d")
        ]
    );
    assert!(raw.contains("sw1.example"), "the answering body is kept");
    // The token went out encoded in the search query; a device question
    // needs no session.
    let asked = log.lock().expect("unpoisoned");
    assert_eq!(
        asked[0].0,
        "https://crawler.example/api/v1/search/device?q=10.0.0.1"
    );
    assert_eq!(asked[0].1, None);
}

#[tokio::test]
async fn a_netbox_question_carries_its_token_and_unwraps_results() {
    let (enrichment, log) = integration_enrichment(FakeTransport {
        answer: Some(Ok(serde_json::json!({"results": [{
            "assigned_object": {"device": {"name": "r1"}},
            "vrf": {"name": "mgmt"},
            "status": {"label": "Active"}
        }]}))),
        ..FakeTransport::default()
    });
    let answers = ask_integrations(
        &enrichment,
        TokenKind::Ipv4,
        "10.0.0.1",
        &[EnrichSource::NetboxIp],
        integrations_with_urls(),
        None,
    )
    .await;
    let Outcome::Record { facts: found, raw } = &answers[&EnrichSource::NetboxIp] else {
        panic!("{:?}", answers[&EnrichSource::NetboxIp]);
    };
    assert_eq!(found[0], Fact::new("Device", "r1"));
    assert!(raw.contains("\"r1\""), "the answering body is kept");
    assert_eq!(found[2].tone, Some(nsn_backend::FactTone::Success));
    let asked = log.lock().expect("unpoisoned");
    assert_eq!(
        asked[0].0,
        "https://netbox.example/api/ipam/ip-addresses/?address=10.0.0.1"
    );
    assert_eq!(asked[0].1.as_deref(), Some("tok"));
}

#[tokio::test]
async fn a_port_question_goes_to_the_sessions_neighbours() {
    let (enrichment, log) = integration_enrichment(FakeTransport {
        answer: Some(Ok(serde_json::json!([
            {"port": "Gi0/1", "remote_dns": "spine1", "remote_port": "Eth1"}
        ]))),
        ..FakeTransport::default()
    });
    let answers = ask_integrations(
        &enrichment,
        TokenKind::Interface,
        "Gi0/1",
        &[EnrichSource::CrawlerPort],
        integrations_with_urls(),
        Some(session()),
    )
    .await;
    assert!(matches!(
        answers[&EnrichSource::CrawlerPort],
        Outcome::Record { .. }
    ));
    let asked = log.lock().expect("unpoisoned");
    assert_eq!(
        asked[0].0,
        "https://crawler.example/api/v1/device/sw1.example/neighbors"
    );
}

#[tokio::test]
async fn a_missing_record_is_not_found_and_an_error_says_so() {
    let (missing, _log) = integration_enrichment(FakeTransport::default());
    let answers = ask_integrations(
        &missing,
        TokenKind::Ipv4,
        "10.0.0.1",
        &[EnrichSource::CrawlerDevice],
        integrations_with_urls(),
        None,
    )
    .await;
    assert!(matches!(
        answers[&EnrichSource::CrawlerDevice],
        Outcome::NotFound(_)
    ));

    let (broken, _log) = integration_enrichment(FakeTransport {
        answer: Some(Err("HTTP 500 Internal Server Error".to_owned())),
        ..FakeTransport::default()
    });
    let answers = ask_integrations(
        &broken,
        TokenKind::Ipv4,
        "10.0.0.1",
        &[EnrichSource::CrawlerDevice],
        integrations_with_urls(),
        None,
    )
    .await;
    assert!(matches!(
        answers[&EnrichSource::CrawlerDevice],
        Outcome::Failed(_)
    ));
}

#[tokio::test]
async fn unconfigured_integrations_and_contextless_port_questions_are_never_asked() {
    let (enrichment, log) = integration_enrichment(FakeTransport::default());
    // Every source of an address with no URLs configured: only the local
    // ones answer, silently — no request leaves at all.
    let answers = ask_integrations(
        &enrichment,
        TokenKind::Ipv4,
        "10.0.0.1",
        &EnrichSource::ALL,
        nsn_backend::Integrations::default(),
        None,
    )
    .await;
    assert!(answers.contains_key(&EnrichSource::Dns));
    assert!(!answers.contains_key(&EnrichSource::CrawlerDevice));
    assert!(!answers.contains_key(&EnrichSource::NetboxIp));
    assert!(log.lock().expect("unpoisoned").is_empty());

    // Configured, but the port questions still have no device to ask about.
    let answers = ask_integrations(
        &enrichment,
        TokenKind::Interface,
        "Gi0/1",
        &[EnrichSource::CrawlerPort, EnrichSource::NetboxInterface],
        integrations_with_urls(),
        None,
    )
    .await;
    assert!(!answers.contains_key(&EnrichSource::CrawlerPort));
    // The NetBox interface question needs no session, so it is asked.
    assert!(answers.contains_key(&EnrichSource::NetboxInterface));
}

#[tokio::test]
async fn integration_answers_are_cached_per_base_url() {
    let (enrichment, log) = integration_enrichment(FakeTransport {
        answer: Some(Ok(serde_json::json!([]))),
        ..FakeTransport::default()
    });
    let mut first = integrations_with_urls();
    ask_integrations(
        &enrichment,
        TokenKind::Ipv4,
        "10.0.0.1",
        &[EnrichSource::CrawlerDevice],
        first.clone(),
        None,
    )
    .await;
    ask_integrations(
        &enrichment,
        TokenKind::Ipv4,
        "10.0.0.1",
        &[EnrichSource::CrawlerDevice],
        first.clone(),
        None,
    )
    .await;
    // The second hover of the same token at the same service is answered
    // from the cache...
    assert_eq!(log.lock().expect("unpoisoned").len(), 1);
    // ...while a different base URL asks again: keys never cross services.
    first.crawler_base_url = "https://other.example".to_owned();
    ask_integrations(
        &enrichment,
        TokenKind::Ipv4,
        "10.0.0.1",
        &[EnrichSource::CrawlerDevice],
        first,
        None,
    )
    .await;
    assert_eq!(log.lock().expect("unpoisoned").len(), 2);
}
