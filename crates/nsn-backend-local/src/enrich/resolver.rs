//! DNS behind a trait, so the pipeline's tests never touch the network.

use std::net::IpAddr;

use async_trait::async_trait;
use hickory_resolver::TokioResolver;
use hickory_resolver::net::NetError;
use hickory_resolver::proto::rr::RData;
use tokio::sync::OnceCell;

/// Why a lookup gave no records.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ResolveError {
    /// The name or address has no such records.
    NotFound,
    /// The lookup itself failed: no resolver configuration, no server
    /// answered, a malformed name.
    Failed(String),
}

impl From<NetError> for ResolveError {
    fn from(error: NetError) -> Self {
        if error.is_nx_domain() || error.is_no_records_found() {
            Self::NotFound
        } else {
            Self::Failed(error.to_string())
        }
    }
}

/// The DNS lookups the enrichment sources need.
#[async_trait]
pub trait Resolver: Send + Sync {
    /// The names of the PTR records of `address`.
    async fn reverse(&self, address: IpAddr) -> Result<Vec<String>, ResolveError>;

    /// The A and AAAA records of `name`.
    async fn forward(&self, name: &str) -> Result<Vec<IpAddr>, ResolveError>;

    /// The TXT records of `name`, each with its strings joined.
    async fn txt(&self, name: &str) -> Result<Vec<String>, ResolveError>;
}

/// The resolver of this computer: its configured servers and search list.
///
/// The configuration is read on the first lookup, and again on the next one
/// if reading it failed.
#[derive(Default)]
pub struct SystemResolver {
    inner: OnceCell<TokioResolver>,
}

impl SystemResolver {
    async fn resolver(&self) -> Result<&TokioResolver, ResolveError> {
        self.inner
            .get_or_try_init(|| async {
                TokioResolver::builder_tokio()
                    .and_then(hickory_resolver::ResolverBuilder::build)
                    .map_err(|error| ResolveError::Failed(error.to_string()))
            })
            .await
    }
}

#[async_trait]
impl Resolver for SystemResolver {
    async fn reverse(&self, address: IpAddr) -> Result<Vec<String>, ResolveError> {
        let lookup = self.resolver().await?.reverse_lookup(address).await?;
        Ok(lookup
            .answers()
            .iter()
            .filter_map(|record| match &record.data {
                RData::PTR(name) => Some(name.0.to_utf8().trim_end_matches('.').to_owned()),
                _ => None,
            })
            .collect())
    }

    async fn forward(&self, name: &str) -> Result<Vec<IpAddr>, ResolveError> {
        let lookup = self.resolver().await?.lookup_ip(name).await?;
        Ok(lookup.iter().collect())
    }

    async fn txt(&self, name: &str) -> Result<Vec<String>, ResolveError> {
        let lookup = self.resolver().await?.txt_lookup(name).await?;
        Ok(lookup
            .answers()
            .iter()
            .filter_map(|record| match &record.data {
                RData::TXT(txt) => Some(
                    txt.txt_data
                        .iter()
                        .map(|part| String::from_utf8_lossy(part))
                        .collect::<String>(),
                ),
                _ => None,
            })
            .collect())
    }
}

/// A resolver that answers from tables and remembers what it was asked, for
/// tests: nothing here touches the network.
#[cfg(test)]
pub(crate) mod fake {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::{IpAddr, ResolveError, Resolver, async_trait};

    /// Answers by table; a name or address not in a table is `NotFound`.
    #[derive(Default)]
    pub struct FakeResolver {
        pub reverse: HashMap<IpAddr, Result<Vec<String>, ResolveError>>,
        pub forward: HashMap<String, Result<Vec<IpAddr>, ResolveError>>,
        pub txt: HashMap<String, Result<Vec<String>, ResolveError>>,
        /// Every query, as `kind name`, in order.
        pub asked: Mutex<Vec<String>>,
    }

    impl FakeResolver {
        fn note(&self, query: String) {
            self.asked.lock().expect("asked").push(query);
        }

        pub fn queries(&self) -> Vec<String> {
            self.asked.lock().expect("asked").clone()
        }
    }

    #[async_trait]
    impl Resolver for FakeResolver {
        async fn reverse(&self, address: IpAddr) -> Result<Vec<String>, ResolveError> {
            self.note(format!("ptr {address}"));
            self.reverse
                .get(&address)
                .cloned()
                .unwrap_or(Err(ResolveError::NotFound))
        }

        async fn forward(&self, name: &str) -> Result<Vec<IpAddr>, ResolveError> {
            self.note(format!("ip {name}"));
            self.forward
                .get(name)
                .cloned()
                .unwrap_or(Err(ResolveError::NotFound))
        }

        async fn txt(&self, name: &str) -> Result<Vec<String>, ResolveError> {
            self.note(format!("txt {name}"));
            self.txt
                .get(name)
                .cloned()
                .unwrap_or(Err(ResolveError::NotFound))
        }
    }
}
