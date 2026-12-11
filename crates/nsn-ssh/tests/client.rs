//! End-to-end tests of `nsn-ssh` against an in-process `russh` server.

mod fixture;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nsn_backend::{HOST_KEY_PROMPT_TIMEOUT, HostKeyAnswer, SecretPromptKind, SessionCloseReason};
use nsn_core::{ConnectError, HostKeyEndpoint, Secret, TermSize, UserFacing};
use nsn_ssh::{
    AgentLocation, AuthMethod, ConnectConfig, ForwardCounters, Hop, Keepalive, PtyRequest,
    ShellEvent, ShellSession, SshError, connect, connect_chain,
};
use russh::keys::ssh_key::LineEnding;
use russh::keys::ssh_key::certificate::{Builder as CertBuilder, CertType};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Instant, timeout};

#[cfg(unix)]
use fixture::HOME;
use fixture::{
    HostKeyBehaviour, Proxy, ScriptedHostKeys, ScriptedSecrets, ServerEvent, Spec, TempDir,
    TestServer, USER, capture_logs, log_lines, new_key,
};

fn config(addr: SocketAddr, auth: Vec<AuthMethod>) -> ConnectConfig {
    let mut config = ConnectConfig::new(
        HostKeyEndpoint::new(addr.ip().to_string(), addr.port()),
        USER,
        auth,
    );
    config.connect_timeout = Duration::from_secs(5);
    config
}

fn pty() -> PtyRequest {
    PtyRequest {
        term: "xterm-256color".to_owned(),
        size: TermSize {
            columns: 80,
            rows: 24,
        },
    }
}

fn trust() -> std::sync::Arc<ScriptedHostKeys> {
    ScriptedHostKeys::new(HostKeyBehaviour::Known)
}

fn key_auth(key: &russh::keys::PrivateKey) -> AuthMethod {
    let pem = key.to_openssh(LineEnding::LF).expect("encode key");
    AuthMethod::PrivateKey {
        key: Secret::new(pem.as_bytes().to_vec()),
    }
}

async fn connect_shell(
    config: ConnectConfig,
    secrets: ScriptedSecrets,
) -> Result<ShellSession, SshError> {
    let connection = connect(config, trust(), secrets.into_arc()).await?;
    connection.open_shell(pty()).await
}

async fn next_event(shell: &mut ShellSession) -> ShellEvent {
    timeout(Duration::from_secs(10), shell.recv())
        .await
        .expect("event in time")
        .expect("session still reporting")
}

fn code<T>(result: Result<T, SshError>) -> &'static str {
    result.err().expect("an error").code()
}

#[tokio::test]
async fn password_authentication_succeeds_and_streams_bytes() {
    let mut server = TestServer::start(Spec {
        password: Some("correct horse".to_owned()),
        ..Spec::new()
    })
    .await;
    let secrets = ScriptedSecrets::new().password("correct horse");
    let mut shell = connect_shell(config(server.addr, vec![AuthMethod::Password]), secrets)
        .await
        .expect("connect");

    assert_eq!(
        server.next_event().await,
        ServerEvent::Pty {
            term: "xterm-256color".to_owned(),
            columns: 80,
            rows: 24
        }
    );
    shell
        .write(b"show version\n".to_vec())
        .await
        .expect("write");
    assert_eq!(
        server.next_event().await,
        ServerEvent::Data(b"show version\n".to_vec())
    );
    assert_eq!(
        next_event(&mut shell).await,
        ShellEvent::Output(b"show version\n".to_vec())
    );
}

#[tokio::test]
async fn a_connection_reports_the_algorithms_it_negotiated() {
    let server = TestServer::start(Spec {
        password: Some("correct horse".to_owned()),
        ..Spec::new()
    })
    .await;
    let secrets = ScriptedSecrets::new().password("correct horse");
    let connection = connect(
        config(server.addr, vec![AuthMethod::Password]),
        trust(),
        secrets.into_arc(),
    )
    .await
    .expect("connect");

    let algorithms = connection.algorithms().expect("negotiated algorithms");
    assert!(!algorithms.cipher.is_empty(), "{algorithms:?}");
    assert!(!algorithms.kex.is_empty(), "{algorithms:?}");
    // The default preference is modern: no legacy CBC cipher, no SHA-1 group.
    assert!(!algorithms.cipher.contains("cbc"), "{algorithms:?}");
    assert!(!algorithms.kex.contains("sha1"), "{algorithms:?}");
}

#[tokio::test]
async fn wrong_password_is_rejected_with_a_stable_code() {
    let server = TestServer::start(Spec {
        password: Some("right".to_owned()),
        ..Spec::new()
    })
    .await;
    let secrets = ScriptedSecrets::new().password("wrong");
    let result = connect_shell(config(server.addr, vec![AuthMethod::Password]), secrets).await;
    assert_eq!(code(result), "ssh.auth.rejected");
}

#[tokio::test]
async fn a_rejected_password_then_a_rejected_keyboard_interactive_is_an_auth_rejection() {
    // The server offers only passwords, so the keyboard-interactive attempt is
    // refused as an unsupported method, not answered with prompts.
    let server = TestServer::start(Spec {
        password: Some("right".to_owned()),
        ..Spec::new()
    })
    .await;
    let result = connect_shell(
        config(
            server.addr,
            vec![AuthMethod::Password, AuthMethod::KeyboardInteractive],
        ),
        ScriptedSecrets::new().password("wrong"),
    )
    .await;
    assert_eq!(code(result), "ssh.auth.rejected");
}

#[tokio::test]
async fn cancelling_a_secret_prompt_cancels_authentication() {
    let server = TestServer::start(Spec {
        password: Some("right".to_owned()),
        ..Spec::new()
    })
    .await;
    let result = connect_shell(
        config(server.addr, vec![AuthMethod::Password]),
        ScriptedSecrets::new(),
    )
    .await;
    assert_eq!(code(result), "ssh.auth.cancelled");
}

#[tokio::test]
async fn private_key_authentication_succeeds_and_fails() {
    let key = new_key();
    let server = TestServer::start(Spec {
        authorized: vec![key.public_key().clone()],
        ..Spec::new()
    })
    .await;
    connect_shell(
        config(server.addr, vec![key_auth(&key)]),
        ScriptedSecrets::new(),
    )
    .await
    .expect("authorized key");

    let stranger = new_key();
    let result = connect_shell(
        config(server.addr, vec![key_auth(&stranger)]),
        ScriptedSecrets::new(),
    )
    .await;
    assert_eq!(code(result), "ssh.auth.rejected");
}

#[tokio::test]
async fn encrypted_private_key_asks_for_its_passphrase() {
    let key = new_key();
    let encrypted = key
        .encrypt(&mut rand::rng(), "open sesame")
        .expect("encrypt");
    let server = TestServer::start(Spec {
        authorized: vec![key.public_key().clone()],
        ..Spec::new()
    })
    .await;

    let secrets = ScriptedSecrets::new().passphrase("open sesame");
    let connection = connect(
        config(server.addr, vec![key_auth(&encrypted)]),
        trust(),
        secrets.into_arc(),
    )
    .await;
    assert!(connection.is_ok(), "right passphrase authenticates");

    let secrets = ScriptedSecrets::new().passphrase("not it");
    let result = connect_shell(config(server.addr, vec![key_auth(&encrypted)]), secrets).await;
    assert_eq!(code(result), "ssh.auth.rejected");

    let result = connect_shell(
        config(server.addr, vec![key_auth(&encrypted)]),
        ScriptedSecrets::new(),
    )
    .await;
    assert_eq!(code(result), "ssh.auth.cancelled");
}

#[tokio::test]
async fn keyboard_interactive_surfaces_prompts_through_the_callback() {
    let server = TestServer::start(Spec {
        interactive: Some(("Token: ".to_owned(), "123456".to_owned())),
        ..Spec::new()
    })
    .await;
    let secrets = std::sync::Arc::new(ScriptedSecrets::new().interactive(&["123456"]));
    connect(
        config(server.addr, vec![AuthMethod::KeyboardInteractive]),
        trust(),
        secrets.clone(),
    )
    .await
    .expect("keyboard-interactive");
    assert_eq!(
        *secrets.asked.lock().expect("lock"),
        vec![(SecretPromptKind::KeyboardInteractive, "Token: ".to_owned())]
    );

    let result = connect_shell(
        config(server.addr, vec![AuthMethod::KeyboardInteractive]),
        ScriptedSecrets::new().interactive(&["000000"]),
    )
    .await;
    assert_eq!(code(result), "ssh.auth.rejected");
}

#[tokio::test]
async fn the_chain_falls_through_to_the_next_method() {
    let server = TestServer::start(Spec {
        password: Some("right".to_owned()),
        ..Spec::new()
    })
    .await;
    let stranger = new_key();
    connect_shell(
        config(server.addr, vec![key_auth(&stranger), AuthMethod::Password]),
        ScriptedSecrets::new().password("right"),
    )
    .await
    .expect("password after rejected key");
}

#[cfg(unix)]
mod agent {
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use russh::keys::agent::client::AgentClient;

    use super::*;

    /// A temporary `ssh-agent` process.
    struct TempAgent {
        child: Child,
        dir: PathBuf,
    }

    impl TempAgent {
        async fn start() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "nsn-ssh-agent-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&dir).expect("temp dir");
            let child = Command::new("ssh-agent")
                .arg("-D")
                .arg("-a")
                .arg(dir.join("agent.sock"))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("ssh-agent is installed");
            let agent = Self { child, dir };
            for _ in 0..200 {
                if agent.socket().exists() {
                    return agent;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            panic!("ssh-agent did not create its socket");
        }

        fn socket(&self) -> PathBuf {
            self.dir.join("agent.sock")
        }

        fn location(&self) -> nsn_ssh::AgentLocation {
            nsn_ssh::AgentLocation::Path(self.socket())
        }

        async fn add(&self, key: &russh::keys::PrivateKey) {
            let mut client = AgentClient::connect_uds(self.socket())
                .await
                .expect("connect to agent");
            client.add_identity(key, &[]).await.expect("add identity");
        }
    }

    impl Drop for TempAgent {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[tokio::test]
    async fn agent_signing_authenticates() {
        let key = new_key();
        let agent = TempAgent::start().await;
        agent.add(&key).await;
        let server = TestServer::start(Spec {
            authorized: vec![key.public_key().clone()],
            ..Spec::new()
        })
        .await;
        connect_shell(
            config(server.addr, vec![AuthMethod::Agent(agent.location())]),
            ScriptedSecrets::new(),
        )
        .await
        .expect("agent authentication");
    }

    #[tokio::test]
    async fn agent_without_the_key_is_rejected() {
        let agent = TempAgent::start().await;
        agent.add(&new_key()).await;
        let server = TestServer::start(Spec {
            authorized: vec![new_key().public_key().clone()],
            ..Spec::new()
        })
        .await;
        let result = connect_shell(
            config(server.addr, vec![AuthMethod::Agent(agent.location())]),
            ScriptedSecrets::new(),
        )
        .await;
        assert_eq!(code(result), "ssh.auth.rejected");
    }

    #[tokio::test]
    async fn missing_agent_is_a_rejected_method_not_a_crash() {
        let server = TestServer::start(Spec {
            authorized: vec![new_key().public_key().clone()],
            ..Spec::new()
        })
        .await;
        let missing =
            nsn_ssh::AgentLocation::Path(std::env::temp_dir().join("nsn-ssh-no-such-agent.sock"));
        let result = connect_shell(
            config(server.addr, vec![AuthMethod::Agent(missing)]),
            ScriptedSecrets::new(),
        )
        .await;
        assert_eq!(code(result), "ssh.auth.rejected");
    }
}

#[tokio::test]
async fn a_rejected_host_key_aborts_before_authentication() {
    let server = TestServer::start(Spec {
        password: Some("pw".to_owned()),
        ..Spec::new()
    })
    .await;
    let hook = ScriptedHostKeys::new(HostKeyBehaviour::Answer(HostKeyAnswer::Cancel));
    let secrets = std::sync::Arc::new(ScriptedSecrets::new().password("pw"));
    let result = connect(
        config(server.addr, vec![AuthMethod::Password]),
        hook,
        secrets.clone(),
    )
    .await;
    assert_eq!(code(result), "ssh.host_key.declined");
    assert_eq!(server.attempts(), 0, "no authentication request was sent");
    assert!(secrets.asked.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn a_trusted_prompt_continues_and_presents_the_key() {
    let server = TestServer::start(Spec {
        password: Some("pw".to_owned()),
        ..Spec::new()
    })
    .await;
    let hook = ScriptedHostKeys::new(HostKeyBehaviour::Answer(HostKeyAnswer::Trust));
    let config = config(server.addr, vec![AuthMethod::Password]);
    let endpoint = config.endpoint.clone();
    connect(
        config,
        hook.clone(),
        ScriptedSecrets::new().password("pw").into_arc(),
    )
    .await
    .expect("trusted");

    let presented = hook.presented.lock().expect("lock");
    assert_eq!(presented.len(), 1);
    let (seen_endpoint, key) = &presented[0];
    assert_eq!(*seen_endpoint, endpoint);
    assert_eq!(key.key_type, "ssh-ed25519");
    assert_eq!(
        key.public_key,
        server.host_key.to_bytes().expect("encode host key")
    );
    assert_eq!(
        key.fingerprint.as_str(),
        server
            .host_key
            .fingerprint(russh::keys::HashAlg::Sha256)
            .to_string()
    );
}

#[tokio::test]
async fn an_unanswered_host_key_prompt_times_out_at_120_seconds() {
    let server = TestServer::start(Spec {
        password: Some("pw".to_owned()),
        ..Spec::new()
    })
    .await;
    let hook = ScriptedHostKeys::new(HostKeyBehaviour::Silent);
    let started = Instant::now();
    let result = connect(
        config(server.addr, vec![AuthMethod::Password]),
        hook,
        ScriptedSecrets::new().password("pw").into_arc(),
    )
    .await;
    let elapsed = started.elapsed();

    assert_eq!(
        result.err().expect("timeout").code(),
        "ssh.host_key.unanswered"
    );
    assert_eq!(HOST_KEY_PROMPT_TIMEOUT, Duration::from_secs(120));
    assert!(elapsed >= HOST_KEY_PROMPT_TIMEOUT, "waited {elapsed:?}");
    assert!(elapsed < HOST_KEY_PROMPT_TIMEOUT + Duration::from_secs(1));
    assert_eq!(server.attempts(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_peer_that_never_speaks_times_out() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let _hold = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });
    let mut config = config(addr, vec![AuthMethod::Password]);
    config.connect_timeout = Duration::from_secs(10);
    let result = connect(config, trust(), ScriptedSecrets::new().into_arc()).await;
    assert_eq!(code(result), "ssh.timeout");
}

#[tokio::test]
async fn a_closed_port_is_reported_as_refused() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(listener);
    let result = connect(
        config(addr, vec![AuthMethod::Password]),
        trust(),
        ScriptedSecrets::new().into_arc(),
    )
    .await;
    assert_eq!(code(result), "ssh.connect.refused");
}

#[tokio::test]
async fn resize_reaches_the_server_as_window_change() {
    let mut server = TestServer::start(Spec {
        password: Some("pw".to_owned()),
        ..Spec::new()
    })
    .await;
    let shell = connect_shell(
        config(server.addr, vec![AuthMethod::Password]),
        ScriptedSecrets::new().password("pw"),
    )
    .await
    .expect("connect");
    assert!(matches!(server.next_event().await, ServerEvent::Pty { .. }));

    shell
        .resize(TermSize {
            columns: 132,
            rows: 43,
        })
        .await
        .expect("resize");
    assert_eq!(
        server.next_event().await,
        ServerEvent::WindowChange {
            columns: 132,
            rows: 43
        }
    );
}

#[tokio::test]
async fn closing_reports_user_closed_and_remote_exit_reports_remote_closed() {
    let server = TestServer::start(Spec {
        password: Some("pw".to_owned()),
        ..Spec::new()
    })
    .await;
    let auth = || vec![AuthMethod::Password];

    let mut shell = connect_shell(
        config(server.addr, auth()),
        ScriptedSecrets::new().password("pw"),
    )
    .await
    .expect("connect");
    shell.close().await;
    assert_eq!(
        next_event(&mut shell).await,
        ShellEvent::Closed(SessionCloseReason::UserClosed)
    );
    assert!(shell.recv().await.is_none(), "Closed is the last event");
    assert_eq!(
        shell.write(b"x".to_vec()).await.err().map(|e| e.code()),
        Some("ssh.session.closed")
    );

    let mut shell = connect_shell(
        config(server.addr, auth()),
        ScriptedSecrets::new().password("pw"),
    )
    .await
    .expect("connect");
    shell.write(b"exit\n".to_vec()).await.expect("write");
    assert_eq!(
        next_event(&mut shell).await,
        ShellEvent::Closed(SessionCloseReason::RemoteClosed)
    );
}

#[tokio::test]
async fn a_refused_shell_is_a_channel_error() {
    let server = TestServer::start(Spec {
        password: Some("pw".to_owned()),
        refuse_shell: true,
        ..Spec::new()
    })
    .await;
    let result = connect_shell(
        config(server.addr, vec![AuthMethod::Password]),
        ScriptedSecrets::new().password("pw"),
    )
    .await;
    assert_eq!(code(result), "ssh.channel.refused");
}

#[tokio::test]
async fn keepalive_closes_a_silent_peer_after_three_misses() {
    let server = TestServer::start(Spec {
        password: Some("pw".to_owned()),
        ..Spec::new()
    })
    .await;
    let proxy = Proxy::start(server.addr).await;
    let interval = Duration::from_millis(100);
    let open = || {
        let mut config = config(proxy.addr, vec![AuthMethod::Password]);
        config.keepalive = Keepalive {
            interval,
            max_misses: 3,
        };
        connect_shell(config, ScriptedSecrets::new().password("pw"))
    };

    // A live peer answers keepalives, so the session survives several intervals.
    let mut healthy = open().await.expect("connect");
    assert!(
        timeout(interval * 8, healthy.recv()).await.is_err(),
        "a responsive peer stays connected"
    );
    healthy.close().await;

    let mut shell = open().await.expect("connect");
    proxy.mute.store(true, std::sync::atomic::Ordering::SeqCst);
    let muted_at = Instant::now();
    assert_eq!(
        timeout(Duration::from_secs(10), shell.recv())
            .await
            .expect("closed in time"),
        Some(ShellEvent::Closed(SessionCloseReason::ConnectionLost))
    );
    assert!(
        muted_at.elapsed() >= interval * 3,
        "closed after {:?}, before three misses",
        muted_at.elapsed()
    );
}

#[tokio::test]
async fn legacy_only_server_needs_the_switch() {
    let server = TestServer::start(
        Spec {
            password: Some("pw".to_owned()),
            ..Spec::new()
        }
        .legacy_only(),
    )
    .await;
    let secrets = || ScriptedSecrets::new().password("pw");

    let result = connect_shell(config(server.addr, vec![AuthMethod::Password]), secrets()).await;
    let error = result.err().expect("modern defaults cannot talk to it");
    assert_eq!(error.code(), "ssh.algorithms.mismatch");
    assert!(error.detail().contains("Legacy algorithms"));

    capture_logs();
    let mut legacy = config(server.addr, vec![AuthMethod::Password]);
    legacy.legacy_algorithms = true;
    let endpoint = legacy.endpoint.to_string();
    connect_shell(legacy, secrets())
        .await
        .expect("legacy works");
    assert!(
        log_lines()
            .iter()
            .any(|line| line.contains("legacy") && line.contains(&endpoint)),
        "the switch is logged on the session"
    );
}

#[tokio::test]
async fn legacy_switch_does_not_weaken_a_modern_connection() {
    let server = TestServer::start(Spec {
        password: Some("pw".to_owned()),
        ..Spec::new()
    })
    .await;
    let mut config = config(server.addr, vec![AuthMethod::Password]);
    config.legacy_algorithms = true;
    connect_shell(config, ScriptedSecrets::new().password("pw"))
        .await
        .expect("modern algorithms still preferred and available");
}

#[tokio::test]
async fn no_secret_reaches_an_error_or_a_log() {
    const PASSWORD: &str = "canary-password-8d1f";
    const PASSPHRASE: &str = "canary-passphrase-3c9a";
    const ANSWER: &str = "canary-answer-51be";
    const KEY_TEXT: &str = "canary-key-material-77aa";
    capture_logs();

    let key = new_key();
    let encrypted = key
        .encrypt(&mut rand::rng(), "the real passphrase")
        .expect("encrypt");
    let server = TestServer::start(Spec {
        password: Some("the real password".to_owned()),
        authorized: vec![key.public_key().clone()],
        interactive: Some(("Token: ".to_owned(), "the real answer".to_owned())),
        ..Spec::new()
    })
    .await;

    let garbage = AuthMethod::PrivateKey {
        key: Secret::new(format!("-----BEGIN {KEY_TEXT}-----").into_bytes()),
    };
    let debug_of_config = format!("{:?}", config(server.addr, vec![key_auth(&key)]));
    assert!(!debug_of_config.contains("BEGIN OPENSSH"));
    assert!(debug_of_config.contains("[REDACTED]"));

    let attempts: Vec<(Vec<AuthMethod>, ScriptedSecrets)> = vec![
        (
            vec![AuthMethod::Password],
            ScriptedSecrets::new().password(PASSWORD),
        ),
        (
            vec![key_auth(&encrypted)],
            ScriptedSecrets::new().passphrase(PASSPHRASE),
        ),
        (
            vec![AuthMethod::KeyboardInteractive],
            ScriptedSecrets::new().interactive(&[ANSWER]),
        ),
        (vec![garbage], ScriptedSecrets::new()),
    ];
    let mut texts = Vec::new();
    for (auth, secrets) in attempts {
        let error = connect_shell(config(server.addr, auth), secrets)
            .await
            .err()
            .expect("all of these are wrong");
        assert_eq!(error.code(), "ssh.auth.rejected");
        let converted = ConnectError::from(error.clone());
        for text in [
            error.to_string(),
            format!("{error:?}"),
            error.detail(),
            error.title().to_owned(),
            converted.to_string(),
            format!("{converted:?}"),
            converted.detail(),
        ] {
            texts.push(text);
        }
    }
    let logs = log_lines();
    for canary in [PASSWORD, PASSPHRASE, ANSWER, KEY_TEXT, "the real"] {
        assert!(
            texts.iter().chain(logs.iter()).all(|t| !t.contains(canary)),
            "{canary} leaked"
        );
    }
}

#[test]
fn every_error_has_a_distinct_dotted_code_and_a_connect_error_mapping() {
    let target = || "device:22".to_owned();
    let errors = [
        SshError::ConnectRefused { target: target() },
        SshError::Unreachable { target: target() },
        SshError::Timeout { target: target() },
        SshError::NoCommonAlgorithm {
            target: target(),
            legacy_enabled: false,
        },
        SshError::Protocol { target: target() },
        SshError::HostKeyRejected { target: target() },
        SshError::HostKeyUnanswered { target: target() },
        SshError::HostKeyUnavailable { target: target() },
        SshError::AuthRejected { target: target() },
        SshError::AuthCancelled { target: target() },
        SshError::ChannelRefused { target: target() },
        SshError::SessionClosed { target: target() },
        SshError::JumpForwardRefused {
            hop: "bastion:22".to_owned(),
            target: target(),
        },
        SshError::CertificateInvalid { target: target() },
        SshError::CertificateExpired { target: target() },
        SshError::CertificateRejected { target: target() },
        SshError::ForwardBindRefused { address: target() },
        SshError::ForwardRefused { target: target() },
        SshError::SftpUnavailable { target: target() },
    ];
    let mut codes: Vec<_> = errors.iter().map(UserFacing::code).collect();
    assert!(
        codes
            .iter()
            .all(|c| c.starts_with("ssh.") && c.matches('.').count() >= 1)
    );
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), errors.len());
    for error in errors {
        assert!(error.detail().contains("device:22"));
        let _ = ConnectError::from(error);
    }
    assert_eq!(
        ConnectError::from(SshError::HostKeyUnanswered { target: target() }).code(),
        "ssh.host_key.unanswered"
    );
    assert_eq!(
        ConnectError::from(SshError::AuthRejected { target: target() }).code(),
        "ssh.auth.rejected"
    );
    assert_eq!(
        ConnectError::from(SshError::JumpForwardRefused {
            hop: "bastion:22".to_owned(),
            target: target(),
        })
        .code(),
        "ssh.jump.forward_refused"
    );
}

struct OrderedHook {
    order: Arc<Mutex<Vec<u16>>>,
    answer: HostKeyAnswer,
}

#[async_trait::async_trait]
impl nsn_ssh::HostKeyHook for OrderedHook {
    async fn decide(
        &self,
        endpoint: HostKeyEndpoint,
        _presented: nsn_core::PresentedHostKey,
    ) -> Result<nsn_backend::HostKeyDecision, nsn_core::BackendError> {
        self.order.lock().unwrap().push(endpoint.port());
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let _ = tx.send(self.answer).await;
        Ok(nsn_backend::HostKeyDecision::Prompt(rx))
    }
}

#[tokio::test]
async fn three_server_jump_chain_verifies_host_keys_in_hop_order_with_per_hop_credentials() {
    let key1 = new_key();
    let mut spec1 = Spec::new();
    spec1.authorized.push(key1.public_key().clone());
    spec1.allow_direct_tcpip = true;
    let hop1 = TestServer::start(spec1).await;

    let mut spec2 = Spec::new();
    spec2.password = Some("hop2-secret".to_owned());
    spec2.allow_direct_tcpip = true;
    let hop2 = TestServer::start(spec2).await;

    let mut spec3 = Spec::new();
    spec3.password = Some("target-secret".to_owned());
    let mut target = TestServer::start(spec3).await;

    let order: Arc<Mutex<Vec<u16>>> = Arc::new(Mutex::new(Vec::new()));

    let key1_pem = key1.to_openssh(LineEnding::LF).unwrap().to_string();
    let chain = vec![
        Hop {
            config: config(
                hop1.addr,
                vec![AuthMethod::PrivateKey {
                    key: Secret::new(key1_pem.into_bytes()),
                }],
            ),
            host_keys: Arc::new(OrderedHook {
                order: Arc::clone(&order),
                answer: HostKeyAnswer::Trust,
            }),
            secrets: ScriptedSecrets::new().into_arc(),
        },
        Hop {
            config: config(hop2.addr, vec![AuthMethod::Password]),
            host_keys: Arc::new(OrderedHook {
                order: Arc::clone(&order),
                answer: HostKeyAnswer::Trust,
            }),
            secrets: ScriptedSecrets::new().password("hop2-secret").into_arc(),
        },
        Hop {
            config: config(target.addr, vec![AuthMethod::Password]),
            host_keys: Arc::new(OrderedHook {
                order: Arc::clone(&order),
                answer: HostKeyAnswer::Trust,
            }),
            secrets: ScriptedSecrets::new().password("target-secret").into_arc(),
        },
    ];

    let connection = connect_chain(chain).await.expect("3-hop chain connects");
    assert_eq!(
        *order.lock().unwrap(),
        vec![hop1.addr.port(), hop2.addr.port(), target.addr.port()],
        "host-key prompts must arrive in hop order"
    );

    let mut shell = connection.open_shell(pty()).await.expect("shell");
    shell.write(b"hello-chain\n".to_vec()).await.expect("write");
    assert_eq!(
        timeout(Duration::from_secs(5), shell.recv())
            .await
            .expect("output in time"),
        Some(ShellEvent::Output(b"hello-chain\n".to_vec()))
    );
    assert_eq!(
        target.next_event().await,
        ServerEvent::Pty {
            term: "xterm-256color".to_owned(),
            columns: 80,
            rows: 24,
        }
    );
    assert_eq!(
        target.next_event().await,
        ServerEvent::Data(b"hello-chain\n".to_vec())
    );
    shell.close().await;
}

#[tokio::test]
async fn cancelling_at_hop_two_closes_hop_one() {
    let mut spec1 = Spec::new();
    spec1.password = Some("hop1".to_owned());
    spec1.allow_direct_tcpip = true;
    let hop1 = TestServer::start(spec1).await;

    let mut spec2 = Spec::new();
    spec2.password = Some("hop2".to_owned());
    let hop2 = TestServer::start(spec2).await;

    let chain = vec![
        Hop {
            config: config(hop1.addr, vec![AuthMethod::Password]),
            host_keys: ScriptedHostKeys::new(HostKeyBehaviour::Known),
            secrets: ScriptedSecrets::new().password("hop1").into_arc(),
        },
        Hop {
            config: config(hop2.addr, vec![AuthMethod::Password]),
            host_keys: ScriptedHostKeys::new(HostKeyBehaviour::Answer(HostKeyAnswer::Cancel)),
            secrets: ScriptedSecrets::new().password("hop2").into_arc(),
        },
    ];

    let error = connect_chain(chain).await.err().expect("hop 2 declined");
    assert_eq!(error.code(), "ssh.host_key.declined");
    // Hop 1 must be closed once hop 2 fails.
    let closed = timeout(Duration::from_secs(5), async {
        while hop1.active_connections() > 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(closed.is_ok(), "hop 1 remained open after hop 2 cancelled");
}

#[tokio::test]
async fn refused_direct_tcpip_returns_jump_forward_refused() {
    let mut spec1 = Spec::new();
    spec1.password = Some("hop1".to_owned());
    spec1.allow_direct_tcpip = false;
    let hop1 = TestServer::start(spec1).await;

    let mut spec2 = Spec::new();
    spec2.password = Some("target".to_owned());
    let target = TestServer::start(spec2).await;

    let chain = vec![
        Hop {
            config: config(hop1.addr, vec![AuthMethod::Password]),
            host_keys: ScriptedHostKeys::new(HostKeyBehaviour::Known),
            secrets: ScriptedSecrets::new().password("hop1").into_arc(),
        },
        Hop {
            config: config(target.addr, vec![AuthMethod::Password]),
            host_keys: ScriptedHostKeys::new(HostKeyBehaviour::Known),
            secrets: ScriptedSecrets::new().password("target").into_arc(),
        },
    ];

    let error = connect_chain(chain)
        .await
        .err()
        .expect("forwarding refused");
    assert_eq!(error.code(), "ssh.jump.forward_refused");
    assert!(error.detail().contains("AllowTcpForwarding yes"));
}

fn build_user_cert(
    ca: &russh::keys::PrivateKey,
    user_key: &russh::keys::PrivateKey,
    valid_after: u64,
    valid_before: u64,
) -> String {
    let mut builder = CertBuilder::new_with_random_nonce(
        &mut rand::rng(),
        user_key.public_key(),
        valid_after,
        valid_before,
    )
    .expect("cert builder");
    builder.serial(1).expect("serial");
    builder.key_id("test-user-cert").expect("key_id");
    builder.cert_type(CertType::User).expect("cert_type");
    builder.valid_principal(USER).expect("principal");
    let cert = builder.sign(ca).expect("sign");
    cert.to_openssh().expect("to_openssh")
}

#[tokio::test]
async fn certificate_auth_succeeds_for_valid_cert_and_rejects_expired_or_untrusted_cert() {
    let ca = new_key();
    let other_ca = new_key();
    let user_key = new_key();
    let user_pem = user_key.to_openssh(LineEnding::LF).unwrap().to_string();

    let mut spec = Spec::new();
    spec.trusted_user_ca = Some(ca.public_key().clone());
    let server = TestServer::start(spec).await;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();

    // Valid certificate succeeds.
    let valid_cert = build_user_cert(&ca, &user_key, now - 60, now + 3600);
    let shell = connect_shell(
        config(
            server.addr,
            vec![AuthMethod::Certificate {
                key: Secret::new(user_pem.clone().into_bytes()),
                certificate: valid_cert,
            }],
        ),
        ScriptedSecrets::new(),
    )
    .await
    .expect("valid cert authenticates");
    shell.close().await;

    // Expired certificate fails locally with ssh.auth.certificate_expired.
    let expired_cert = build_user_cert(&ca, &user_key, now - 7200, now - 3600);
    let error = connect_shell(
        config(
            server.addr,
            vec![AuthMethod::Certificate {
                key: Secret::new(user_pem.clone().into_bytes()),
                certificate: expired_cert,
            }],
        ),
        ScriptedSecrets::new(),
    )
    .await
    .err()
    .expect("expired cert fails");
    assert_eq!(error.code(), "ssh.auth.certificate_expired");

    // Certificate signed by untrusted CA is rejected with ssh.auth.certificate_rejected.
    let untrusted_cert = build_user_cert(&other_ca, &user_key, now - 60, now + 3600);
    let error = connect_shell(
        config(
            server.addr,
            vec![AuthMethod::Certificate {
                key: Secret::new(user_pem.into_bytes()),
                certificate: untrusted_cert,
            }],
        ),
        ScriptedSecrets::new(),
    )
    .await
    .err()
    .expect("untrusted cert fails");
    assert_eq!(error.code(), "ssh.auth.certificate_rejected");
}

#[tokio::test]
async fn agent_forwarding_request_reaches_server_only_when_enabled() {
    let mut spec = Spec::new();
    spec.password = Some("pw".to_owned());
    let mut server = TestServer::start(spec).await;

    // Disabled by default: server sees Pty directly, no AgentForwardRequested.
    let off_shell = connect_shell(
        config(server.addr, vec![AuthMethod::Password]),
        ScriptedSecrets::new().password("pw"),
    )
    .await
    .expect("off shell");
    assert!(matches!(server.next_event().await, ServerEvent::Pty { .. }));
    off_shell.close().await;

    // Enabled: server receives AgentForwardRequested before Pty.
    let mut enabled_cfg = config(server.addr, vec![AuthMethod::Password]);
    enabled_cfg.agent_forwarding = Some(AgentLocation::Default);
    let on_shell = connect_shell(enabled_cfg, ScriptedSecrets::new().password("pw"))
        .await
        .expect("on shell");
    assert_eq!(
        server.next_event().await,
        ServerEvent::AgentForwardRequested
    );
    assert!(matches!(server.next_event().await, ServerEvent::Pty { .. }));
    on_shell.close().await;
}

async fn start_echo_server(bind: &str) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind(bind).await.expect("bind echo");
    let addr = listener.local_addr().expect("echo addr");
    let task = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0_u8; 4096];
                while let Ok(n) = socket.read(&mut buf).await {
                    if n == 0 || socket.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    (addr, task)
}

#[tokio::test]
async fn local_forward_echo_round_trip_and_non_loopback_bind_refused() {
    let (echo_addr, echo_task) = start_echo_server("127.0.0.1:0").await;
    let mut spec = Spec::new();
    spec.password = Some("pw".to_owned());
    spec.allow_direct_tcpip = true;
    let server = TestServer::start(spec).await;

    let conn = connect(
        config(server.addr, vec![AuthMethod::Password]),
        ScriptedHostKeys::new(HostKeyBehaviour::Known),
        ScriptedSecrets::new().password("pw").into_arc(),
    )
    .await
    .expect("ssh connect");

    // Non-loopback bind addresses must be refused.
    for bad in ["0.0.0.0", "::", "192.0.2.1"] {
        let err = conn
            .start_local_forward(
                bad,
                0,
                echo_addr.ip().to_string(),
                echo_addr.port(),
                ForwardCounters::default(),
            )
            .await
            .err()
            .expect("non-loopback refused");
        assert_eq!(err.code(), "ssh.forward.bind_refused", "{bad}");
    }

    let counters = ForwardCounters::default();
    let fwd = conn
        .start_local_forward(
            "127.0.0.1",
            0,
            echo_addr.ip().to_string(),
            echo_addr.port(),
            counters.clone(),
        )
        .await
        .expect("local forward starts");
    let local_addr = fwd.local_addr().expect("bound addr");

    let mut client = TcpStream::connect(local_addr).await.expect("connect");
    client.write_all(b"ping-local").await.expect("write");
    let mut reply = [0_u8; 10];
    client.read_exact(&mut reply).await.expect("read");
    assert_eq!(&reply, b"ping-local");
    assert!(counters.tx() >= 10 && counters.rx() >= 10);

    fwd.stop().await;
    conn.disconnect().await;
    echo_task.abort();
}

#[tokio::test]
async fn remote_forward_echo_round_trip_and_cancel_on_stop() {
    let (echo_addr, echo_task) = start_echo_server("127.0.0.1:0").await;
    let mut spec = Spec::new();
    spec.password = Some("pw".to_owned());
    spec.allow_remote_forward = true;
    let server = TestServer::start(spec).await;

    let conn = connect(
        config(server.addr, vec![AuthMethod::Password]),
        ScriptedHostKeys::new(HostKeyBehaviour::Known),
        ScriptedSecrets::new().password("pw").into_arc(),
    )
    .await
    .expect("ssh connect");

    let counters = ForwardCounters::default();
    let fwd = conn
        .start_remote_forward(
            "127.0.0.1",
            0,
            echo_addr.ip().to_string(),
            echo_addr.port(),
            counters.clone(),
        )
        .await
        .expect("remote forward starts");
    let remote_port = u16::try_from(fwd.remote_port().expect("remote port")).expect("u16");

    let mut client = TcpStream::connect(("127.0.0.1", remote_port))
        .await
        .expect("connect remote");
    client.write_all(b"ping-remote").await.expect("write");
    let mut reply = [0_u8; 11];
    client.read_exact(&mut reply).await.expect("read");
    assert_eq!(&reply, b"ping-remote");
    assert!(counters.tx() >= 11 && counters.rx() >= 11);

    fwd.stop().await;
    conn.disconnect().await;
    echo_task.abort();
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn socks5_dynamic_forward_connects_ipv4_ipv6_and_domain_and_refuses_other_methods_and_cmds() {
    let (v4_echo, v4_task) = start_echo_server("127.0.0.1:0").await;
    let v6_pair = TcpListener::bind("[::1]:0").await.ok().map(|listener| {
        let addr = listener.local_addr().expect("v6 addr");
        let task = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0_u8; 4096];
                    while let Ok(n) = socket.read(&mut buf).await {
                        if n == 0 || socket.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        (addr, task)
    });

    let mut spec = Spec::new();
    spec.password = Some("pw".to_owned());
    spec.allow_direct_tcpip = true;
    let server = TestServer::start(spec).await;

    let conn = connect(
        config(server.addr, vec![AuthMethod::Password]),
        ScriptedHostKeys::new(HostKeyBehaviour::Known),
        ScriptedSecrets::new().password("pw").into_arc(),
    )
    .await
    .expect("ssh connect");

    // Non-loopback refused for dynamic forward too.
    assert_eq!(
        conn.start_dynamic_forward("0.0.0.0", 0, ForwardCounters::default())
            .await
            .err()
            .expect("non-loopback refused")
            .code(),
        "ssh.forward.bind_refused"
    );

    let fwd = conn
        .start_dynamic_forward("127.0.0.1", 0, ForwardCounters::default())
        .await
        .expect("dynamic forward");
    let proxy = fwd.local_addr().expect("proxy addr");

    // 1. Auth method other than no-auth -> 0xFF.
    {
        let mut s = TcpStream::connect(proxy).await.expect("connect");
        s.write_all(&[0x05, 0x01, 0x02]).await.expect("greeting");
        let mut resp = [0_u8; 2];
        s.read_exact(&mut resp).await.expect("auth resp");
        assert_eq!(resp, [0x05, 0xFF]);
    }

    // 2. BIND (0x02) and UDP ASSOCIATE (0x03) -> command not supported (0x07).
    for cmd in [0x02_u8, 0x03] {
        let mut s = TcpStream::connect(proxy).await.expect("connect");
        s.write_all(&[0x05, 0x01, 0x00]).await.expect("greeting");
        let mut auth = [0_u8; 2];
        s.read_exact(&mut auth).await.expect("auth");
        assert_eq!(auth, [0x05, 0x00]);
        s.write_all(&[0x05, cmd, 0x00, 0x01, 127, 0, 0, 1, 0, 80])
            .await
            .expect("req");
        let mut rep = [0_u8; 10];
        s.read_exact(&mut rep).await.expect("rep");
        assert_eq!(rep[1], 0x07, "cmd {cmd} must be refused");
    }

    // 3. IPv4 CONNECT.
    {
        let mut s = TcpStream::connect(proxy).await.expect("connect");
        s.write_all(&[0x05, 0x01, 0x00]).await.expect("greeting");
        let mut auth = [0_u8; 2];
        s.read_exact(&mut auth).await.expect("auth");
        assert_eq!(auth, [0x05, 0x00]);
        let port = v4_echo.port().to_be_bytes();
        s.write_all(&[0x05, 0x01, 0x00, 0x01, 127, 0, 0, 1, port[0], port[1]])
            .await
            .expect("req");
        let mut rep = [0_u8; 10];
        s.read_exact(&mut rep).await.expect("rep");
        assert_eq!(rep[1], 0x00);
        s.write_all(b"v4-ok").await.expect("write");
        let mut out = [0_u8; 5];
        s.read_exact(&mut out).await.expect("read");
        assert_eq!(&out, b"v4-ok");
    }

    // 4. Domain CONNECT ("localhost").
    {
        let mut s = TcpStream::connect(proxy).await.expect("connect");
        s.write_all(&[0x05, 0x01, 0x00]).await.expect("greeting");
        let mut auth = [0_u8; 2];
        s.read_exact(&mut auth).await.expect("auth");
        let domain = b"localhost";
        let port = v4_echo.port().to_be_bytes();
        let mut req = vec![0x05, 0x01, 0x00, 0x03, u8::try_from(domain.len()).unwrap()];
        req.extend_from_slice(domain);
        req.extend_from_slice(&port);
        s.write_all(&req).await.expect("req");
        let mut rep = [0_u8; 10];
        s.read_exact(&mut rep).await.expect("rep");
        assert_eq!(rep[1], 0x00);
        s.write_all(b"dom-ok").await.expect("write");
        let mut out = [0_u8; 6];
        s.read_exact(&mut out).await.expect("read");
        assert_eq!(&out, b"dom-ok");
    }

    // 5. IPv6 CONNECT (when IPv6 loopback is available on host).
    if let Some((v6_addr, v6_task)) = v6_pair {
        let mut s = TcpStream::connect(proxy).await.expect("connect");
        s.write_all(&[0x05, 0x01, 0x00]).await.expect("greeting");
        let mut auth = [0_u8; 2];
        s.read_exact(&mut auth).await.expect("auth");
        let mut req = vec![0x05, 0x01, 0x00, 0x04];
        req.extend_from_slice(&std::net::Ipv6Addr::LOCALHOST.octets());
        req.extend_from_slice(&v6_addr.port().to_be_bytes());
        s.write_all(&req).await.expect("req");
        let mut rep = [0_u8; 10];
        s.read_exact(&mut rep).await.expect("rep");
        assert_eq!(rep[1], 0x00);
        s.write_all(b"v6-ok").await.expect("write");
        let mut out = [0_u8; 5];
        s.read_exact(&mut out).await.expect("read");
        assert_eq!(&out, b"v6-ok");
        v6_task.abort();
    }

    fwd.stop().await;
    conn.disconnect().await;
    v4_task.abort();
}

#[tokio::test]
async fn per_session_forward_rides_on_shell_connection_and_stops_on_close() {
    let (echo_addr, echo_task) = start_echo_server("127.0.0.1:0").await;
    let mut spec = Spec::new();
    spec.password = Some("pw".to_owned());
    spec.allow_direct_tcpip = true;
    let server = TestServer::start(spec).await;

    let conn = connect(
        config(server.addr, vec![AuthMethod::Password]),
        ScriptedHostKeys::new(HostKeyBehaviour::Known),
        ScriptedSecrets::new().password("pw").into_arc(),
    )
    .await
    .expect("ssh connect");

    let fwd = conn
        .start_local_forward(
            "127.0.0.1",
            0,
            echo_addr.ip().to_string(),
            echo_addr.port(),
            ForwardCounters::default(),
        )
        .await
        .expect("start forward");
    let local_addr = fwd.local_addr().expect("bound addr");
    let mut shell = conn
        .open_shell_with_forwards(pty(), vec![fwd])
        .await
        .expect("open shell");

    // Forward works while the shell is open.
    let mut client = TcpStream::connect(local_addr).await.expect("connect");
    client.write_all(b"sess-fwd").await.expect("write");
    let mut reply = [0_u8; 8];
    client.read_exact(&mut reply).await.expect("read");
    assert_eq!(&reply, b"sess-fwd");
    drop(client);

    // Closing the shell stops the forward listener too.
    shell.close().await;
    while let Some(ev) = shell.recv().await {
        if matches!(ev, ShellEvent::Closed(_)) {
            break;
        }
    }
    let stopped = timeout(Duration::from_secs(3), async {
        while TcpStream::connect(local_addr).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(stopped.is_ok(), "per-session forward stopped on disconnect");
    echo_task.abort();
}

mod sftp {
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::Ordering;

    #[cfg(unix)]
    use nsn_core::{FileKind, TreeCount};
    use nsn_ssh::{SftpClient, SftpFailure, TransferControl};
    use tokio::sync::watch;

    use super::*;

    async fn sftp_server(root: &Path) -> TestServer {
        TestServer::start(Spec {
            password: Some("correct horse".to_owned()),
            sftp_root: Some(root.to_path_buf()),
            ..Spec::new()
        })
        .await
    }

    async fn own_client(server: &TestServer) -> SftpClient {
        let secrets = ScriptedSecrets::new().password("correct horse");
        connect(
            config(server.addr, vec![AuthMethod::Password]),
            trust(),
            secrets.into_arc(),
        )
        .await
        .expect("connect")
        .open_sftp()
        .await
        .expect("sftp")
    }

    fn put(root: &Path, remote: &str, bytes: &[u8]) {
        let path = root.join(remote.trim_start_matches('/'));
        fs::create_dir_all(path.parent().expect("parent")).expect("folders");
        fs::write(path, bytes).expect("write");
    }

    fn pattern(length: usize) -> Vec<u8> {
        (0..length)
            .map(|index| u8::try_from(index % 251).expect("below 251"))
            .collect()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lists_kinds_links_and_permissions_and_resolves_home() {
        let root = TempDir::new();
        put(root.path(), "/data/a.txt", b"hello");
        put(root.path(), "/data/.hidden", b"");
        fs::create_dir_all(root.path().join("data/sub")).unwrap();
        std::os::unix::fs::symlink(
            root.path().join("data/sub"),
            root.path().join("data/to-sub"),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            root.path().join("data/none"),
            root.path().join("data/broken"),
        )
        .unwrap();
        let server = sftp_server(root.path()).await;
        let client = own_client(&server).await;

        assert_eq!(client.realpath(".").await.unwrap(), HOME);
        let mut entries = client.list("/data").await.expect("list");
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let names: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, [".hidden", "a.txt", "broken", "sub", "to-sub"]);
        let by_name = |name: &str| entries.iter().find(|entry| entry.name == name).unwrap();
        let file = by_name("a.txt");
        assert_eq!(
            (file.kind, file.size_bytes, file.path.as_str(), file.symlink),
            (FileKind::File, Some(5), "/data/a.txt", false)
        );
        assert!(file.permissions.is_some_and(|mode| mode <= 0o7777));
        assert!(file.modified_at.is_some());
        assert_eq!(by_name("sub").kind, FileKind::Directory);
        assert_eq!(
            (by_name("to-sub").kind, by_name("to-sub").symlink),
            (FileKind::Directory, true)
        );
        assert_eq!(
            (by_name("broken").kind, by_name("broken").symlink),
            (FileKind::Symlink, true)
        );
        assert_eq!(
            client.stat("/data/to-sub").await.unwrap().kind,
            FileKind::Directory
        );
        assert_eq!(
            client.list("/missing").await.err(),
            Some(SftpFailure::NotFound)
        );
        assert!(client.exists("/data/a.txt").await.unwrap());
        assert!(!client.exists("/data/nope").await.unwrap());
        client.close().await;
    }

    #[tokio::test]
    async fn download_and_upload_stream_with_progress() {
        let root = TempDir::new();
        let local = TempDir::new();
        let body = pattern(300 * 1024 + 17);
        put(root.path(), "/big.bin", &body);
        let server = sftp_server(root.path()).await;
        let client = own_client(&server).await;

        let (_cancel, cancel_rx) = watch::channel(false);
        let mut seen = Vec::new();
        let mut progress = |bytes| seen.push(bytes);
        let target = local.path().join("big.bin");
        let moved = client
            .download(
                "/big.bin",
                &target,
                TransferControl {
                    progress: &mut progress,
                    cancel: cancel_rx.clone(),
                },
            )
            .await
            .expect("download");
        assert_eq!(moved, body.len() as u64);
        assert_eq!(fs::read(&target).unwrap(), body);
        assert!(seen.len() > 1, "more than one progress report");
        assert!(seen.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(seen.last().copied(), Some(body.len() as u64));

        let mut uploaded = Vec::new();
        let mut progress = |bytes| uploaded.push(bytes);
        client
            .upload(
                &target,
                "/copy.bin",
                TransferControl {
                    progress: &mut progress,
                    cancel: cancel_rx,
                },
            )
            .await
            .expect("upload");
        assert_eq!(fs::read(root.path().join("copy.bin")).unwrap(), body);
        assert_eq!(uploaded.last().copied(), Some(body.len() as u64));
        assert!(server.sftp_written.load(Ordering::SeqCst) >= body.len());
    }

    #[tokio::test]
    async fn cancel_removes_the_partial_file_on_either_side() {
        let root = TempDir::new();
        let local = TempDir::new();
        let body = pattern(1024 * 1024);
        put(root.path(), "/big.bin", &body);
        let source = local.path().join("source.bin");
        fs::write(&source, &body).unwrap();
        let server = sftp_server(root.path()).await;
        let client = own_client(&server).await;

        // Cancel from inside the first progress report: the next chunk never moves.
        let (cancel, cancel_rx) = watch::channel(false);
        let mut progress = |_| {
            let _ = cancel.send(true);
        };
        let partial = local.path().join("partial.bin");
        let outcome = client
            .download(
                "/big.bin",
                &partial,
                TransferControl {
                    progress: &mut progress,
                    cancel: cancel_rx,
                },
            )
            .await;
        assert_eq!(outcome, Err(SftpFailure::Cancelled));
        assert!(!partial.exists(), "the partial download is removed");

        let (cancel, cancel_rx) = watch::channel(false);
        let mut progress = |_| {
            let _ = cancel.send(true);
        };
        let outcome = client
            .upload(
                &source,
                "/partial.bin",
                TransferControl {
                    progress: &mut progress,
                    cancel: cancel_rx,
                },
            )
            .await;
        assert_eq!(outcome, Err(SftpFailure::Cancelled));
        assert!(
            !root.path().join("partial.bin").exists(),
            "the partial upload is removed"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn recursive_delete_removes_everything_it_measured() {
        let root = TempDir::new();
        put(root.path(), "/tree/a.txt", b"a");
        put(root.path(), "/tree/sub/b.txt", b"b");
        put(root.path(), "/tree/sub/deeper/c.txt", b"c");
        put(root.path(), "/keep/target.txt", b"kept");
        fs::create_dir_all(root.path().join("tree/empty")).unwrap();
        // A link into another folder is removed, never followed.
        std::os::unix::fs::symlink(root.path().join("keep"), root.path().join("tree/link"))
            .unwrap();
        let server = sftp_server(root.path()).await;
        let client = own_client(&server).await;

        assert_eq!(
            client.measure(&["/tree".to_owned()]).await.unwrap(),
            TreeCount {
                files: 4,
                folders: 4
            }
        );
        assert_eq!(
            client
                .measure(&["/tree/a.txt".to_owned(), "/tree/sub".to_owned()])
                .await
                .unwrap(),
            TreeCount {
                files: 3,
                folders: 2
            }
        );
        client.remove_recursive("/tree").await.expect("remove");
        assert!(!root.path().join("tree").exists());
        assert_eq!(
            fs::read(root.path().join("keep/target.txt")).unwrap(),
            b"kept"
        );
        put(root.path(), "/single.txt", b"x");
        client.remove_recursive("/single.txt").await.expect("file");
        assert!(!root.path().join("single.txt").exists());
    }

    #[tokio::test]
    async fn rename_and_move_refuse_to_replace() {
        let root = TempDir::new();
        put(root.path(), "/a.txt", b"a");
        put(root.path(), "/b.txt", b"b");
        fs::create_dir_all(root.path().join("dest")).unwrap();
        let server = sftp_server(root.path()).await;
        let client = own_client(&server).await;

        client
            .rename("/a.txt", "/renamed.txt")
            .await
            .expect("rename");
        assert_eq!(fs::read(root.path().join("renamed.txt")).unwrap(), b"a");
        client
            .rename("/renamed.txt", "/dest/renamed.txt")
            .await
            .expect("move");
        assert!(root.path().join("dest/renamed.txt").exists());
        assert_eq!(
            client.rename("/b.txt", "/dest/renamed.txt").await,
            Err(SftpFailure::Exists)
        );
        assert_eq!(fs::read(root.path().join("b.txt")).unwrap(), b"b");
        client.mkdir("/made").await.expect("mkdir");
        assert!(root.path().join("made").is_dir());
        assert_eq!(client.mkdir("/made").await, Err(SftpFailure::Failed));
    }

    #[tokio::test]
    async fn sftp_rides_on_the_shell_connection_with_one_login() {
        let root = TempDir::new();
        put(root.path(), "/shared.txt", b"shared");
        let mut server = sftp_server(root.path()).await;
        let secrets = ScriptedSecrets::new().password("correct horse");
        let connection = connect(
            config(server.addr, vec![AuthMethod::Password]),
            trust(),
            secrets.into_arc(),
        )
        .await
        .expect("connect");
        let opener = connection.sftp_opener();
        let mut shell = connection.open_shell(pty()).await.expect("shell");
        assert!(matches!(server.next_event().await, ServerEvent::Pty { .. }));

        let client = opener.open().await.expect("sftp on the shell's connection");
        let names: Vec<_> = client
            .list("/")
            .await
            .unwrap()
            .into_iter()
            .map(|entry| entry.name)
            .collect();
        assert!(names.contains(&"shared.txt".to_owned()));
        assert_eq!(server.attempts(), 1, "one login");
        assert_eq!(server.active_connections(), 1, "one connection");

        // Closing the browser leaves the terminal working.
        client.close().await;
        shell.write(b"still here\n".to_vec()).await.expect("write");
        assert_eq!(
            next_event(&mut shell).await,
            ShellEvent::Output(b"still here\n".to_vec())
        );
        assert!(!opener.is_closed());
        shell.close().await;
        while shell.recv().await.is_some() {}
        tokio::time::timeout(Duration::from_secs(5), async {
            while !opener.is_closed() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the connection closes with the shell");
        assert!(opener.open().await.is_err());
    }

    #[tokio::test]
    async fn a_server_without_sftp_is_unavailable() {
        let server = TestServer::start(Spec {
            password: Some("correct horse".to_owned()),
            ..Spec::new()
        })
        .await;
        let secrets = ScriptedSecrets::new().password("correct horse");
        let connection = connect(
            config(server.addr, vec![AuthMethod::Password]),
            trust(),
            secrets.into_arc(),
        )
        .await
        .expect("connect");
        let outcome = connection.open_sftp().await;
        assert_eq!(code(outcome), "ssh.sftp.unavailable");
    }
}
