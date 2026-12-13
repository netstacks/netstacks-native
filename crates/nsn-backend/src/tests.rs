use std::sync::{Arc, Mutex, MutexGuard};

use nsn_core::{
    BackendError, BackendIdentity, Capabilities, ConnectError, ConnectTarget, CredentialKind,
    CredentialProfile, CredentialRef, Folder, FolderPatch, HostKeyEndpoint, HostKeyRecord,
    HostKeySource, NewFolder, NewSavedSession, Osc52Policy, Patch, Placement, PresentedHostKey,
    ProfileSettings, RequiredPatch, SavedSession, SavedSessionPatch, Secret, SessionId,
    SessionProtocol, TermSize, TreeNode,
};
use nsn_term::TerminalModel;
use tokio::sync::{broadcast, mpsc, oneshot};

use super::*;

#[derive(Clone)]
pub(crate) struct FakeBackend {
    catalog: Arc<Mutex<SessionCatalogSnapshot>>,
    host_keys: Arc<Mutex<Vec<HostKeyRecord>>>,
    backend_events: broadcast::Sender<BackendEvent>,
}

impl FakeBackend {
    pub(crate) fn new() -> Self {
        let (backend_events, _) = broadcast::channel(8);
        Self {
            catalog: Arc::new(Mutex::new(SessionCatalogSnapshot::default())),
            host_keys: Arc::new(Mutex::new(Vec::new())),
            backend_events,
        }
    }

    fn catalog(&self) -> MutexGuard<'_, SessionCatalogSnapshot> {
        self.catalog
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn keys(&self) -> MutexGuard<'_, Vec<HostKeyRecord>> {
        self.host_keys
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn credential() -> CredentialProfile {
        CredentialProfile {
            id: "credential".into(),
            name: "Fake credential".into(),
            kind: CredentialKind::Password,
            username: Some("operator".into()),
            vault_record_id: Some("vault-record".into()),
            snmp_version: None,
            snmp_community_record_id: None,
            auto_commands: None,
            jump_host_id: None,
            jump_session_id: None,
            certificate_public_key: None,
            settings: ProfileSettings::default(),
            created_at: 0,
            updated_at: 0,
        }
    }
}

#[async_trait]
impl SessionCatalog for FakeBackend {
    async fn list(&self) -> Result<SessionCatalogSnapshot, BackendError> {
        Ok(self.catalog().clone())
    }

    async fn create_session(&self, new: NewSavedSession) -> Result<SavedSession, BackendError> {
        let mut catalog = self.catalog();
        if catalog.sessions.iter().any(|session| session.id == new.id) {
            return Err(BackendError::InvalidInput { field: "id".into() });
        }
        let session = SavedSession {
            id: new.id,
            name: new.name,
            folder_id: new.folder_id,
            position: new.position,
            protocol: new.protocol,
            host: new.host,
            port: new.port,
            credential_profile_id: new.credential_profile_id,
            credential_override_id: new.credential_override_id,
            jump_host_id: new.jump_host_id,
            jump_session_id: new.jump_session_id,
            jump_direct: new.jump_direct,
            cli_flavour: new.cli_flavour,
            sftp_start_path: new.sftp_start_path,
            terminal_theme_id: new.terminal_theme_id,
            font_family: new.font_family,
            font_size: new.font_size,
            scrollback_lines: new.scrollback_lines,
            local_echo: new.local_echo,
            auto_reconnect: new.auto_reconnect,
            reconnect_delay: new.reconnect_delay,
            console_host: new.console_host,
            console_port: new.console_port,
            console_wake_delay_ms: new.console_wake_delay_ms,
            console_protocol: new.console_protocol,
            console_profile_id: new.console_profile_id,
            console_legacy_algorithms: new.console_legacy_algorithms,
            telnet_auto_login: new.telnet_auto_login,
            serial_device: new.serial_device,
            serial_baud_rate: new.serial_baud_rate,
            serial_data_bits: new.serial_data_bits,
            serial_parity: new.serial_parity,
            serial_stop_bits: new.serial_stop_bits,
            serial_flow_control: new.serial_flow_control,
            legacy_algorithms: new.legacy_algorithms,
            keepalive_seconds: new.keepalive_seconds,
            auto_commands: new.auto_commands,
            osc52_policy: new.osc52_policy,
            log_to_file: new.log_to_file,
            record: new.record,
            agent_forwarding: new.agent_forwarding,
            favorite: false,
            created_at: new.created_at,
            updated_at: new.updated_at,
        };
        catalog.sessions.push(session.clone());
        Ok(session)
    }

    async fn update_session(
        &self,
        id: &str,
        patch: SavedSessionPatch,
        updated_at: i64,
    ) -> Result<SavedSession, BackendError> {
        let changed = patch != SavedSessionPatch::default();
        let mut catalog = self.catalog();
        let session = catalog
            .sessions
            .iter_mut()
            .find(|session| session.id == id)
            .ok_or_else(|| BackendError::NotFound {
                resource: format!("saved session {id}"),
            })?;
        macro_rules! required {
            ($field:ident) => {
                if let RequiredPatch::Set(value) = patch.$field {
                    session.$field = value;
                }
            };
        }
        macro_rules! nullable {
            ($field:ident) => {
                match patch.$field {
                    Patch::Set(value) => session.$field = Some(value),
                    Patch::Clear => session.$field = None,
                    Patch::Keep => {}
                }
            };
        }
        required!(name);
        nullable!(folder_id);
        required!(position);
        required!(protocol);
        nullable!(host);
        nullable!(port);
        nullable!(credential_profile_id);
        nullable!(credential_override_id);
        nullable!(jump_host_id);
        nullable!(cli_flavour);
        nullable!(sftp_start_path);
        nullable!(terminal_theme_id);
        nullable!(font_family);
        nullable!(font_size);
        nullable!(scrollback_lines);
        required!(local_echo);
        required!(auto_reconnect);
        nullable!(console_host);
        nullable!(console_port);
        nullable!(console_wake_delay_ms);
        nullable!(serial_device);
        nullable!(serial_baud_rate);
        nullable!(serial_parity);
        nullable!(serial_flow_control);
        required!(legacy_algorithms);
        nullable!(keepalive_seconds);
        nullable!(auto_commands);
        required!(osc52_policy);
        required!(log_to_file);
        required!(record);
        required!(agent_forwarding);
        required!(favorite);
        if changed {
            session.updated_at = updated_at;
        }
        Ok(session.clone())
    }

    async fn delete_session(&self, id: &str) -> Result<bool, BackendError> {
        let mut catalog = self.catalog();
        let previous_len = catalog.sessions.len();
        catalog.sessions.retain(|session| session.id != id);
        catalog
            .recents
            .retain(|recent| recent.saved_session_id.as_deref() != Some(id));
        Ok(catalog.sessions.len() != previous_len)
    }

    async fn create_folder(&self, new: NewFolder) -> Result<Folder, BackendError> {
        let mut catalog = self.catalog();
        if catalog.folders.iter().any(|folder| folder.id == new.id) {
            return Err(BackendError::InvalidInput { field: "id".into() });
        }
        let folder = Folder {
            id: new.id,
            name: new.name,
            parent_id: new.parent_id,
            position: new.position,
            created_at: new.created_at,
            updated_at: new.updated_at,
        };
        catalog.folders.push(folder.clone());
        Ok(folder)
    }

    async fn update_folder(
        &self,
        id: &str,
        patch: FolderPatch,
        updated_at: i64,
    ) -> Result<Folder, BackendError> {
        let changed = patch != FolderPatch::default();
        let mut catalog = self.catalog();
        let folder = catalog
            .folders
            .iter_mut()
            .find(|folder| folder.id == id)
            .ok_or_else(|| BackendError::NotFound {
                resource: format!("folder {id}"),
            })?;
        if let RequiredPatch::Set(name) = patch.name {
            folder.name = name;
        }
        match patch.parent_id {
            Patch::Set(parent) => folder.parent_id = Some(parent),
            Patch::Clear => folder.parent_id = None,
            Patch::Keep => {}
        }
        if let RequiredPatch::Set(position) = patch.position {
            folder.position = position;
        }
        if changed {
            folder.updated_at = updated_at;
        }
        Ok(folder.clone())
    }

    async fn delete_folder(&self, id: &str) -> Result<bool, BackendError> {
        let mut catalog = self.catalog();
        let previous_len = catalog.folders.len();
        catalog.folders.retain(|folder| folder.id != id);
        if catalog.folders.len() == previous_len {
            return Ok(false);
        }
        for folder in &mut catalog.folders {
            if folder.parent_id.as_deref() == Some(id) {
                folder.parent_id = None;
            }
        }
        for session in &mut catalog.sessions {
            if session.folder_id.as_deref() == Some(id) {
                session.folder_id = None;
            }
        }
        Ok(true)
    }

    async fn arrange(
        &self,
        placements: Vec<Placement>,
        updated_at: i64,
    ) -> Result<(), BackendError> {
        let mut catalog = self.catalog();
        for placement in placements {
            match placement.node {
                TreeNode::Session(id) => {
                    if let Some(session) = catalog.sessions.iter_mut().find(|s| s.id == id) {
                        session.folder_id = placement.parent_id;
                        session.position = placement.position;
                        session.updated_at = updated_at;
                    }
                }
                TreeNode::Folder(id) => {
                    if let Some(folder) = catalog.folders.iter_mut().find(|f| f.id == id) {
                        folder.parent_id = placement.parent_id;
                        folder.position = placement.position;
                        folder.updated_at = updated_at;
                    }
                }
            }
        }
        Ok(())
    }

    async fn remove_recent(&self, key: &str) -> Result<bool, BackendError> {
        let mut catalog = self.catalog();
        let before = catalog.recents.len();
        catalog.recents.retain(|recent| recent.key != key);
        Ok(catalog.recents.len() != before)
    }
}

#[async_trait]
impl CredentialSource for FakeBackend {
    async fn list(&self) -> Result<Vec<CredentialProfile>, BackendError> {
        Ok(vec![Self::credential()])
    }

    async fn resolve(&self, reference: &CredentialRef) -> Result<Secret<String>, BackendError> {
        if reference.as_str() == "credential" {
            Ok(Secret::new("fake-test-password".to_owned()))
        } else {
            Err(BackendError::NotFound {
                resource: "credential profile".into(),
            })
        }
    }

    async fn save_profile(
        &self,
        draft: CredentialDraft,
    ) -> Result<CredentialProfile, BackendError> {
        Ok(CredentialProfile {
            id: draft.id,
            name: draft.name,
            kind: draft.kind,
            username: draft.username,
            auto_commands: draft.auto_commands,
            settings: draft.settings,
            ..Self::credential()
        })
    }

    async fn delete_profile(&self, id: &str) -> Result<bool, BackendError> {
        Ok(id == "credential")
    }
}

#[async_trait]
impl HostKeyStore for FakeBackend {
    async fn list(&self) -> Result<Vec<HostKeyRecord>, BackendError> {
        Ok(self.keys().clone())
    }

    async fn pin(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
    ) -> Result<HostKeyRecord, BackendError> {
        let mut keys = self.keys();
        if let Some(existing) = keys.iter().find(|key| {
            key.endpoint_host == endpoint.host()
                && key.endpoint_port == i64::from(endpoint.port())
                && key.key_type == presented.key_type
                && key.public_key == presented.public_key
        }) {
            return Ok(existing.clone());
        }
        let record = HostKeyRecord {
            endpoint_host: endpoint.host().to_owned(),
            endpoint_port: i64::from(endpoint.port()),
            key_type: presented.key_type,
            public_key: presented.public_key,
            fingerprint_sha256: presented.fingerprint,
            first_seen: 0,
            last_seen: 0,
            source: HostKeySource::FirstUse,
        };
        keys.push(record.clone());
        Ok(record)
    }

    async fn unpin(&self, key: &HostKeyRecord) -> Result<bool, BackendError> {
        let mut keys = self.keys();
        let previous_len = keys.len();
        keys.retain(|candidate| candidate != key);
        Ok(keys.len() != previous_len)
    }

    async fn import_known_hosts(
        &self,
        keys: Vec<crate::KnownHostKey>,
    ) -> Result<crate::KnownHostsImport, BackendError> {
        Ok(crate::KnownHostsImport {
            added: keys.len(),
            ..crate::KnownHostsImport::default()
        })
    }

    async fn clear(&self) -> Result<(), BackendError> {
        self.keys().clear();
        Ok(())
    }

    async fn decide(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
        events: broadcast::Sender<SessionEvent>,
    ) -> Result<HostKeyDecision, BackendError> {
        let kind = {
            let keys = self.keys();
            if keys.iter().any(|key| {
                key.endpoint_host == endpoint.host()
                    && key.endpoint_port == i64::from(endpoint.port())
                    && key.key_type == presented.key_type
                    && key.public_key == presented.public_key
            }) {
                return Ok(HostKeyDecision::Known);
            }
            keys.iter()
                .find(|key| {
                    key.endpoint_host == endpoint.host()
                        && key.endpoint_port == i64::from(endpoint.port())
                        && key.key_type == presented.key_type
                })
                .cloned()
                .map_or(HostKeyPromptKind::Unknown, |previous| {
                    HostKeyPromptKind::Changed { previous }
                })
        };
        let (respond, receiver) = mpsc::channel(1);
        let prompt = HostKeyPrompt {
            endpoint,
            presented,
            kind,
            hop: None,
            respond,
        };
        let _ = events.send(SessionEvent::Prompt(SessionPrompt::HostKey(prompt)));
        Ok(HostKeyDecision::Prompt(receiver))
    }
}

impl FakeBackend {
    async fn connect(
        &self,
        endpoint: HostKeyEndpoint,
        presented: PresentedHostKey,
        events: broadcast::Sender<SessionEvent>,
    ) -> Result<(), ConnectError> {
        let decision = self
            .host_keys()
            .decide(endpoint.clone(), presented.clone(), events)
            .await
            .map_err(|_| ConnectError::Internal {
                target: endpoint.to_string(),
                correlation_id: "fake-decision".into(),
            })?;
        if let HostKeyDecision::Prompt(mut answer) = decision {
            match tokio::time::timeout(HOST_KEY_PROMPT_TIMEOUT, answer.recv()).await {
                Ok(Some(HostKeyAnswer::Trust)) => {
                    self.host_keys()
                        .pin(endpoint.clone(), presented)
                        .await
                        .map_err(|_| ConnectError::Internal {
                            target: endpoint.to_string(),
                            correlation_id: "fake-pin".into(),
                        })?;
                }
                Ok(Some(HostKeyAnswer::Cancel) | None) => {
                    return Err(ConnectError::HostKeyDeclined {
                        target: endpoint.to_string(),
                    });
                }
                Err(_) => {
                    return Err(ConnectError::HostKeyUnanswered {
                        target: endpoint.to_string(),
                    });
                }
            }
        }
        Ok(())
    }
}

#[async_trait]
impl TerminalService for FakeBackend {
    async fn open(
        &self,
        target: ConnectTarget,
        size: TermSize,
    ) -> Result<TerminalHandle, ConnectError> {
        let ConnectTarget::Ssh { host, port, .. } = target else {
            return Err(ConnectError::InvalidTarget {
                target: "non-SSH fake target".into(),
            });
        };
        if size.columns < 2 || size.rows == 0 {
            return Err(ConnectError::InvalidTarget {
                target: format!("{host}:{port}"),
            });
        }
        let endpoint = HostKeyEndpoint::new(host, port);
        let presented = PresentedHostKey {
            key_type: "ssh-ed25519".into(),
            public_key: vec![1, 2, 3, 4],
            fingerprint: "SHA256:fake".into(),
        };
        let (session_events, events) = broadcast::channel(8);
        let (outcome, completion) = oneshot::channel();
        let connector = self.clone();
        tokio::spawn(async move {
            let result = connector
                .connect(endpoint, presented, session_events.clone())
                .await;
            if result.is_ok() {
                let _ = session_events.send(SessionEvent::Connected);
            }
            let _ = outcome.send(result);
        });

        let (input, mut input_receiver) = mpsc::channel(16);
        let model = Arc::new(alacritty_terminal::sync::FairMutex::new(
            TerminalModel::new(usize::from(size.columns), usize::from(size.rows), 1_000),
        ));
        let task_model = Arc::clone(&model);
        tokio::spawn(async move {
            while let Some(input) = input_receiver.recv().await {
                if let TermInput::Resize(size) = input {
                    task_model
                        .lock()
                        .resize(usize::from(size.columns), usize::from(size.rows));
                }
            }
        });
        Ok(TerminalHandle {
            id: SessionId::new("fake-session"),
            input,
            model,
            events,
            completion,
            stats: Arc::default(),
        })
    }
}

#[async_trait]
impl Backend for FakeBackend {
    fn identity(&self) -> BackendIdentity {
        BackendIdentity::Local
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::HOST_KEY_PIN
    }

    fn sessions(&self) -> &dyn SessionCatalog {
        self
    }

    fn credentials(&self) -> &dyn CredentialSource {
        self
    }

    fn host_keys(&self) -> &dyn HostKeyStore {
        self
    }

    fn terminals(&self) -> &dyn TerminalService {
        self
    }

    fn files(&self) -> Option<&dyn FileService> {
        None
    }

    fn topology(&self) -> Option<&dyn TopologyService> {
        None
    }

    fn assistant(&self) -> Option<&dyn Assistant> {
        None
    }

    fn recordings(&self) -> Option<&dyn RecordingStore> {
        None
    }

    fn vault(&self) -> Option<&dyn VaultService> {
        None
    }

    fn events(&self) -> broadcast::Receiver<BackendEvent> {
        self.backend_events.subscribe()
    }
}

fn target() -> ConnectTarget {
    target_for("Core.Example.com")
}

fn target_for(host: &str) -> ConnectTarget {
    ConnectTarget::Ssh {
        backend: BackendIdentity::Local,
        host: host.into(),
        port: 22,
        user: None,
        credential: Some(CredentialRef::new("credential")),
    }
}

fn size() -> TermSize {
    TermSize {
        columns: 80,
        rows: 24,
    }
}

fn new_saved_session(id: &str) -> NewSavedSession {
    NewSavedSession {
        id: id.into(),
        name: "Core router".into(),
        folder_id: None,
        position: 0,
        protocol: SessionProtocol::Ssh,
        host: Some("core.example.com".into()),
        port: Some(22),
        credential_profile_id: Some("credential".into()),
        credential_override_id: None,
        jump_host_id: None,
        jump_session_id: None,
        jump_direct: false,
        cli_flavour: Some("ios-xe".into()),
        sftp_start_path: None,
        terminal_theme_id: None,
        font_family: None,
        font_size: None,
        scrollback_lines: Some(1_000),
        local_echo: false,
        auto_reconnect: false,
        reconnect_delay: None,
        console_host: None,
        console_port: None,
        console_wake_delay_ms: None,
        console_protocol: None,
        console_profile_id: None,
        console_legacy_algorithms: false,
        telnet_auto_login: false,
        serial_device: None,
        serial_baud_rate: None,
        serial_data_bits: None,
        serial_parity: None,
        serial_stop_bits: None,
        serial_flow_control: None,
        legacy_algorithms: false,
        keepalive_seconds: Some(30),
        auto_commands: None,
        osc52_policy: Osc52Policy::Disabled,
        log_to_file: false,
        record: false,
        agent_forwarding: false,
        created_at: 1,
        updated_at: 1,
    }
}

#[test]
fn boxed_and_shared_backends_are_dyn_compatible_and_hide_absent_services() {
    let boxed: Box<dyn Backend> = Box::new(FakeBackend::new());
    assert_eq!(boxed.identity(), BackendIdentity::Local);
    assert!(boxed.files().is_none());
    assert!(boxed.topology().is_none());
    assert!(boxed.assistant().is_none());
    assert!(boxed.recordings().is_none());

    let shared: Arc<dyn Backend> = Arc::new(FakeBackend::new());
    let cloned = Arc::clone(&shared);
    assert_eq!(cloned.capabilities(), Capabilities::HOST_KEY_PIN);
    assert!(cloned.files().is_none());
    assert!(cloned.topology().is_none());
    assert!(cloned.assistant().is_none());
    assert!(cloned.recordings().is_none());
}

#[tokio::test]
async fn all_keep_catalog_patches_preserve_rows_and_timestamps() {
    let backend = FakeBackend::new();
    let session = backend
        .create_session(new_saved_session("session"))
        .await
        .unwrap();
    let folder = backend
        .create_folder(NewFolder {
            id: "folder".into(),
            name: "Routers".into(),
            parent_id: None,
            position: 0,
            created_at: 1,
            updated_at: 1,
        })
        .await
        .unwrap();

    assert_eq!(
        backend
            .update_session("session", SavedSessionPatch::default(), 99)
            .await
            .unwrap(),
        session
    );
    assert_eq!(
        backend
            .update_folder("folder", FolderPatch::default(), 99)
            .await
            .unwrap(),
        folder
    );
}

#[tokio::test]
async fn host_key_decision_publishes_prompt_and_trust_answer_completes_open() {
    let backend = FakeBackend::new();
    let handle = backend.terminals().open(target(), size()).await.unwrap();
    let TerminalHandle {
        id,
        input: _input,
        model,
        mut events,
        completion,
        stats: _,
    } = handle;
    let SessionEvent::Prompt(SessionPrompt::HostKey(prompt)) = events.recv().await.unwrap() else {
        panic!("first event must be the host-key prompt");
    };
    assert_eq!(prompt.endpoint.host(), "core.example.com");
    assert!(matches!(prompt.kind, HostKeyPromptKind::Unknown));
    prompt.respond.send(HostKeyAnswer::Trust).await.unwrap();

    assert_eq!(completion.await.unwrap(), Ok(()));
    assert_eq!(id.as_str(), "fake-session");
    assert_eq!(model.lock().size().columns, 80);
    assert_eq!(backend.host_keys().list().await.unwrap().len(), 1);

    let second = backend.terminals().open(target(), size()).await.unwrap();
    assert_eq!(second.completion.await.unwrap(), Ok(()));
    assert_eq!(second.id.as_str(), "fake-session");
}

#[tokio::test]
async fn concurrent_host_key_prompts_stay_scoped_to_their_public_handles() {
    let backend = FakeBackend::new();
    let first = backend
        .terminals()
        .open(target_for("one.example.com"), size())
        .await
        .unwrap();
    let second = backend
        .terminals()
        .open(target_for("two.example.com"), size())
        .await
        .unwrap();
    let mut first_events = first.events;
    let mut second_events = second.events;
    let _first_input = first.input;
    let _second_input = second.input;

    let SessionEvent::Prompt(SessionPrompt::HostKey(first_prompt)) =
        first_events.recv().await.unwrap()
    else {
        panic!("first handle must receive its own prompt");
    };
    let SessionEvent::Prompt(SessionPrompt::HostKey(second_prompt)) =
        second_events.recv().await.unwrap()
    else {
        panic!("second handle must receive its own prompt");
    };
    assert_eq!(first_prompt.endpoint.host(), "one.example.com");
    assert_eq!(second_prompt.endpoint.host(), "two.example.com");

    second_prompt
        .respond
        .send(HostKeyAnswer::Trust)
        .await
        .unwrap();
    first_prompt
        .respond
        .send(HostKeyAnswer::Trust)
        .await
        .unwrap();
    assert_eq!(second.completion.await.unwrap(), Ok(()));
    assert_eq!(first.completion.await.unwrap(), Ok(()));
    assert_eq!(backend.host_keys().list().await.unwrap().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn unanswered_host_key_times_out_after_120_seconds() {
    let backend = FakeBackend::new();
    let handle = backend.terminals().open(target(), size()).await.unwrap();
    let completion = handle.completion;
    let task = tokio::spawn(async move { completion.await.unwrap() });
    tokio::task::yield_now().await;

    tokio::time::advance(std::time::Duration::from_secs(119)).await;
    tokio::task::yield_now().await;
    assert!(
        !task.is_finished(),
        "the prompt must remain pending before 120 seconds"
    );

    tokio::time::advance(std::time::Duration::from_secs(1)).await;
    tokio::task::yield_now().await;
    assert!(
        task.is_finished(),
        "the prompt must time out at exactly 120 seconds"
    );
    let Err(error) = task.await.unwrap() else {
        panic!("an unanswered prompt must time out");
    };
    assert!(matches!(error, ConnectError::HostKeyUnanswered { .. }));
    assert_eq!(backend.host_keys().list().await.unwrap(), Vec::new());
}

#[test]
fn secret_changes_never_print_their_contents() {
    let password = SecretChange::Password(Secret::new("nsn-canary-password".to_owned()));
    let shown = format!("{password:?}");
    assert_eq!(shown, "SecretChange::Password");
    let draft = CredentialDraft {
        id: "p".into(),
        name: "Core".into(),
        kind: CredentialKind::Password,
        username: Some("admin".into()),
        auto_commands: None,
        jump_host_id: None,
        jump_session_id: None,
        certificate_public_key: None,
        settings: ProfileSettings::default(),
        secret: password,
    };
    assert!(!format!("{draft:?}").contains("nsn-canary"));
    assert_eq!(
        format!("{:?}", SecretChange::KeyFile("/home/a/id".into())),
        "SecretChange::KeyFile"
    );
}

#[tokio::test]
async fn the_fake_saves_and_deletes_profiles() {
    let backend = FakeBackend::new();
    let saved = backend
        .credentials()
        .save_profile(CredentialDraft {
            id: "new".into(),
            name: "Edge".into(),
            kind: CredentialKind::Agent,
            auto_commands: None,
            jump_host_id: None,
            jump_session_id: None,
            certificate_public_key: None,
            settings: ProfileSettings::default(),
            username: None,
            secret: SecretChange::Keep,
        })
        .await
        .unwrap();
    assert_eq!((saved.id.as_str(), saved.name.as_str()), ("new", "Edge"));
    assert!(
        backend
            .credentials()
            .delete_profile("credential")
            .await
            .unwrap()
    );
    assert!(!backend.credentials().delete_profile("other").await.unwrap());
}

#[test]
fn session_stats_count_bytes_and_keep_what_was_negotiated() {
    let stats = SessionStats::default();
    assert_eq!((stats.received(), stats.sent()), (0, 0));
    assert_eq!(stats.connection(), None);
    stats.record_received(1_000);
    stats.record_received(24);
    stats.record_sent(7);
    assert_eq!((stats.received(), stats.sent()), (1_024, 7));
    let connection = SessionConnection {
        user: "admin".to_owned(),
        cipher: "chacha20-poly1305@openssh.com".to_owned(),
        kex: "curve25519-sha256".to_owned(),
        jump_chain: vec!["bastion-1".to_owned()],
    };
    stats.set_connection(connection.clone());
    assert_eq!(stats.connection(), Some(connection));
}

#[test]
fn a_backend_keeps_no_layout_unless_it_says_so() {
    assert!(FakeBackend::new().layouts().is_none());
}

#[test]
fn a_backend_keeps_no_settings_unless_it_says_so() {
    assert!(FakeBackend::new().settings().is_none());
}
