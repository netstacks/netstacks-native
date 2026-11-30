//! End-to-end tests of `nsn-ssh` against an in-process `russh` server.

mod fixture;

use std::net::SocketAddr;
use std::time::Duration;

use nsn_backend::{HOST_KEY_PROMPT_TIMEOUT, HostKeyAnswer, SecretPromptKind, SessionCloseReason};
use nsn_core::{ConnectError, HostKeyEndpoint, Secret, TermSize, UserFacing};
use nsn_ssh::{
    AuthMethod, ConnectConfig, Keepalive, PtyRequest, ShellEvent, ShellSession, SshError, connect,
};
use russh::keys::ssh_key::LineEnding;
use tokio::time::{Instant, timeout};

use fixture::{
    HostKeyBehaviour, Proxy, ScriptedHostKeys, ScriptedSecrets, ServerEvent, Spec, TestServer,
    USER, capture_logs, log_lines, new_key,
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
}
