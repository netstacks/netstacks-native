//! `FileService` for the local backend: SFTP browsers and their transfer queues
//! (`docs/11` M2-T10, `docs/01` §3 M2-T10 decisions).
//!
//! A browser of a saved session rides on a connected terminal tab's connection
//! when there is one (one login); otherwise it logs in on its own through the
//! jump chain and prompts a terminal would use. Each browser has one transfer
//! queue: one transfer runs at a time, the rest wait their turn.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use nsn_backend::{
    ConflictAnswer, ConflictPolicy, ConflictPrompt, FileEvent, FileService, SessionCloseReason,
    SessionEvent, SftpHandle, TransferDirection, TransferId, TransferOutcome, TransferRequest,
};
use nsn_core::{
    BackendError, BackendIdentity, ConnectError, ConnectTarget, FileEntry, SessionId,
    SessionProtocol, TreeCount, UserFacing, join_remote, remote_name,
};
use nsn_log::{Instrument, info, warn};
use nsn_ssh::{Hop, SftpClient, SftpFailure, SftpOpener, TransferControl, connect_chain};
use nsn_term::CliFlavour;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::db::correlation_id;
use crate::ssh::{SessionHostKeys, SessionSecrets, SshPlan};
use crate::terminals::{LocalTerminals, unsupported_for_files};

/// Queued prompt events per browser.
const EVENT_BUFFER: usize = 32;
/// Progress is reported at most this often…
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// …or after this many bytes, whichever comes first.
const PROGRESS_BYTES: u64 = 64 * 1024;
/// How often a browser checks that its connection is still up.
const WATCH_INTERVAL: Duration = Duration::from_millis(500);
/// How long closing a browser waits for its running transfer to clean up.
const CLOSE_WAIT: Duration = Duration::from_secs(5);
/// A browser's connection state: up, lost, or closed by its tab.
const OPEN: u8 = 0;
const LOST: u8 = 1;
const CLOSED: u8 = 2;
/// Characters a local file name may not hold on some platform.
const UNSAFE_NAME: &[char] = &[':', '\\', '*', '?', '"', '<', '>', '|'];

/// Connected saved sessions' connections, offered to their file browsers.
#[derive(Clone, Default)]
pub(crate) struct SftpRegistry {
    inner: Arc<Mutex<RegistryInner>>,
}

#[derive(Default)]
struct RegistryInner {
    next: u64,
    entries: Vec<(u64, String, SftpOpener)>,
}

impl SftpRegistry {
    /// Offer the connection of a terminal to the saved session `saved` until
    /// [`SftpRegistry::unregister`] is called with the returned token.
    pub(crate) fn register(&self, saved: String, opener: SftpOpener) -> u64 {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.next += 1;
        let token = inner.next;
        inner.entries.push((token, saved, opener));
        token
    }

    /// Withdraw one offer.
    pub(crate) fn unregister(&self, token: u64) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entries
            .retain(|(entry, _, _)| *entry != token);
    }

    /// A live connection of the saved session `saved`, if a terminal has one.
    pub(crate) fn find(&self, saved: &str) -> Option<SftpOpener> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entries
            .iter()
            .find(|(_, id, opener)| id == saved && !opener.is_closed())
            .map(|(_, _, opener)| opener.clone())
    }
}

/// Opens SFTP browsers for the local backend.
#[derive(Clone)]
pub(crate) struct LocalFiles {
    inner: Arc<FilesInner>,
}

struct FilesInner {
    terminals: Arc<LocalTerminals>,
    edit_root: PathBuf,
    browsers: Mutex<HashMap<String, Arc<Browser>>>,
    next_browser: AtomicU64,
}

/// What a saved session says about where its browser starts.
#[derive(Clone, Default)]
struct Start {
    path: Option<String>,
    flavour: CliFlavour,
}

/// One open browser.
struct Browser {
    id: SessionId,
    start: Mutex<Start>,
    client: Mutex<Option<Arc<SftpClient>>>,
    events: mpsc::UnboundedSender<FileEvent>,
    queue: mpsc::UnboundedSender<Work>,
    /// Taken by the worker once the channel is up.
    queue_rx: Mutex<Option<mpsc::UnboundedReceiver<Work>>>,
    cancels: Mutex<HashMap<TransferId, watch::Sender<bool>>>,
    next_transfer: AtomicU64,
    /// [`OPEN`], [`LOST`] or [`CLOSED`].
    state: AtomicU8,
    worker: Mutex<Option<JoinHandle<()>>>,
}

enum Work {
    Transfer(Job),
    /// The connection was lost: report it once the queue has drained.
    Lost(SessionCloseReason),
    /// The browser closed.
    Stop,
}

struct Job {
    id: TransferId,
    request: TransferRequest,
    cancel: watch::Receiver<bool>,
}

impl LocalFiles {
    pub(crate) fn new(terminals: Arc<LocalTerminals>, edit_root: PathBuf) -> Self {
        Self {
            inner: Arc::new(FilesInner {
                terminals,
                edit_root,
                browsers: Mutex::new(HashMap::new()),
                next_browser: AtomicU64::new(1),
            }),
        }
    }

    fn browser(&self, session: &SessionId) -> Result<Arc<Browser>, BackendError> {
        self.inner
            .browsers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(session.as_str())
            .cloned()
            .ok_or_else(|| BackendError::NotFound {
                resource: "the file browser".to_owned(),
            })
    }

    fn client(&self, session: &SessionId) -> Result<Arc<SftpClient>, BackendError> {
        let browser = self.browser(session)?;
        if browser.is_down() {
            return Err(lost());
        }
        browser
            .client
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(lost)
    }
}

/// The connection is gone, or not up yet.
fn lost() -> BackendError {
    BackendError::Unavailable {
        service: "The SFTP connection".to_owned(),
    }
}

/// What a failed operation on `path` means to the user.
fn refused(operation: &str, path: &str, failure: SftpFailure) -> BackendError {
    match failure {
        SftpFailure::NotFound => BackendError::NotFound {
            resource: path.to_owned(),
        },
        SftpFailure::ConnectionLost => lost(),
        other => BackendError::FileRefused {
            operation: operation.to_owned(),
            path: path.to_owned(),
            reason: other.to_string(),
        },
    }
}

#[async_trait]
impl FileService for LocalFiles {
    async fn open(&self, target: ConnectTarget) -> Result<SftpHandle, ConnectError> {
        if *target.backend() != BackendIdentity::Local {
            return Err(ConnectError::InvalidTarget {
                target: "a target of another backend".to_owned(),
            });
        }
        match &target {
            ConnectTarget::Saved { .. } | ConnectTarget::Ssh { .. } => {}
            ConnectTarget::Telnet { .. } => {
                return Err(unsupported_for_files(SessionProtocol::Telnet));
            }
            ConnectTarget::Serial { .. } => {
                return Err(unsupported_for_files(SessionProtocol::Serial));
            }
            ConnectTarget::Console { .. } => {
                return Err(unsupported_for_files(SessionProtocol::Console));
            }
            ConnectTarget::LocalShell { .. } => {
                return Err(unsupported_for_files(SessionProtocol::Local));
            }
        }
        let id = SessionId::new(format!(
            "sftp-{}",
            self.inner.next_browser.fetch_add(1, Ordering::Relaxed)
        ));
        let (events, events_rx) = mpsc::unbounded_channel();
        let (queue, queue_rx) = mpsc::unbounded_channel();
        let (prompts, prompts_rx) = broadcast::channel(EVENT_BUFFER);
        let (completion, completion_rx) = oneshot::channel();
        let browser = Arc::new(Browser {
            id: id.clone(),
            start: Mutex::new(Start::default()),
            client: Mutex::new(None),
            events,
            queue,
            queue_rx: Mutex::new(Some(queue_rx)),
            cancels: Mutex::new(HashMap::new()),
            next_transfer: AtomicU64::new(1),
            state: AtomicU8::new(OPEN),
            worker: Mutex::new(None),
        });
        self.inner
            .browsers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.as_str().to_owned(), Arc::clone(&browser));
        let span = nsn_log::span!(session = %id, "sftp_browser");
        let terminals = Arc::clone(&self.inner.terminals);
        tokio::spawn(
            async move {
                let outcome = connect(&terminals, &browser, target, prompts).await;
                let reply = match outcome {
                    Ok(client) => {
                        if browser.is_down() {
                            // Closed while connecting: nothing will use it.
                            client.close().await;
                            Err(ConnectError::Cancelled {
                                target: client.target().to_owned(),
                            })
                        } else {
                            info!(endpoint = %client.target(), "SFTP browser open");
                            start_worker(&browser, client);
                            Ok(())
                        }
                    }
                    Err(error) => {
                        info!(code = error.code(), "SFTP browser did not open");
                        Err(error)
                    }
                };
                // The tab may already be gone.
                let _ = completion.send(reply);
            }
            .instrument(span),
        );
        Ok(SftpHandle {
            id,
            events: events_rx,
            session_events: prompts_rx,
            completion: completion_rx,
        })
    }

    async fn start_directory(&self, session: &SessionId) -> Result<String, BackendError> {
        let browser = self.browser(session)?;
        let start = browser
            .start
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(path) = start.path.filter(|path| !path.trim().is_empty()) {
            return Ok(path);
        }
        if let Some(path) = start.flavour.sftp_start_path() {
            return Ok(path.to_owned());
        }
        let client = self.client(session)?;
        Ok(client
            .realpath(".")
            .await
            .unwrap_or_else(|_| "/".to_owned()))
    }

    async fn list(&self, session: &SessionId, path: &str) -> Result<Vec<FileEntry>, BackendError> {
        self.client(session)?
            .list(path)
            .await
            .map_err(|failure| refused("Listing", path, failure))
    }

    async fn stat(&self, session: &SessionId, path: &str) -> Result<FileEntry, BackendError> {
        self.client(session)?
            .stat(path)
            .await
            .map_err(|failure| refused("Reading", path, failure))
    }

    async fn create_dir(&self, session: &SessionId, path: &str) -> Result<(), BackendError> {
        self.client(session)?
            .mkdir(path)
            .await
            .map_err(|failure| refused("Creating the folder", path, failure))
    }

    async fn measure(
        &self,
        session: &SessionId,
        paths: Vec<String>,
    ) -> Result<TreeCount, BackendError> {
        let label = paths.first().cloned().unwrap_or_default();
        self.client(session)?
            .measure(&paths)
            .await
            .map_err(|failure| refused("Counting", &label, failure))
    }

    async fn remove(&self, session: &SessionId, path: &str) -> Result<(), BackendError> {
        self.client(session)?
            .remove_recursive(path)
            .await
            .map_err(|failure| refused("Deleting", path, failure))
    }

    async fn rename(&self, session: &SessionId, from: &str, to: &str) -> Result<(), BackendError> {
        self.client(session)?
            .rename(from, to)
            .await
            .map_err(|failure| refused("Renaming", from, failure))
    }

    async fn transfer(
        &self,
        session: &SessionId,
        request: TransferRequest,
    ) -> Result<TransferId, BackendError> {
        let browser = self.browser(session)?;
        if browser.is_down() {
            return Err(lost());
        }
        let id = TransferId(browser.next_transfer.fetch_add(1, Ordering::Relaxed));
        let name = match request.direction {
            TransferDirection::Download => remote_name(&request.remote).to_owned(),
            TransferDirection::Upload => request.local.file_name().map_or_else(
                || request.local.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            ),
        };
        let (cancel, cancel_rx) = watch::channel(false);
        browser
            .cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, cancel);
        browser.emit(FileEvent::Queued {
            transfer: id,
            direction: request.direction,
            name,
            local: request.local.clone(),
            remote: request.remote.clone(),
        });
        let job = Job {
            id,
            request,
            cancel: cancel_rx,
        };
        if browser.queue.send(Work::Transfer(job)).is_err() {
            browser.finish(id, failed_outcome(SftpFailure::ConnectionLost));
        }
        Ok(id)
    }

    async fn cancel(&self, session: &SessionId, transfer: TransferId) -> Result<(), BackendError> {
        let browser = self.browser(session)?;
        if let Some(cancel) = browser
            .cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&transfer)
        {
            cancel.send_replace(true);
        }
        Ok(())
    }

    async fn edit_path(&self, session: &SessionId, remote: &str) -> Result<PathBuf, BackendError> {
        let browser = self.browser(session)?;
        let mut path = self.inner.edit_root.join(browser.id.as_str());
        let mut parts = 0;
        for part in remote.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    return Err(BackendError::InvalidInput {
                        field: "path".to_owned(),
                    });
                }
                other => {
                    let safe: String = other
                        .chars()
                        .map(|character| {
                            if character.is_control() || UNSAFE_NAME.contains(&character) {
                                '_'
                            } else {
                                character
                            }
                        })
                        .collect();
                    path.push(safe);
                    parts += 1;
                }
            }
        }
        if parts == 0 {
            return Err(BackendError::InvalidInput {
                field: "path".to_owned(),
            });
        }
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|_| {
                let correlation_id = correlation_id();
                warn!(correlation_id = %correlation_id, "the edit folder could not be created");
                BackendError::OperationFailed {
                    operation: "Preparing the local copy".to_owned(),
                    correlation_id,
                    acted: nsn_core::Acted::Nothing,
                }
            })?;
        }
        Ok(path)
    }

    async fn close(&self, session: &SessionId) -> Result<(), BackendError> {
        let browser = self
            .inner
            .browsers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(session.as_str());
        let Some(browser) = browser else {
            return Ok(());
        };
        browser.state.store(CLOSED, Ordering::SeqCst);
        browser.cancel_all();
        // A worker that never started has nothing queued to clean up.
        let _ = browser.queue.send(Work::Stop);
        let worker = browser
            .worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(worker) = worker {
            // A worker that does not finish in time is left to the runtime.
            let _ = tokio::time::timeout(CLOSE_WAIT, worker).await;
        }
        let client = browser
            .client
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(client) = client {
            client.close().await;
        }
        let copies = self.inner.edit_root.join(browser.id.as_str());
        if let Err(error) = tokio::fs::remove_dir_all(&copies).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            warn!(session = %browser.id, "the local edit copies could not be removed");
        }
        Ok(())
    }
}

/// Open the SFTP channel: on a terminal's connection when one is up, else on a
/// login of its own.
async fn connect(
    terminals: &LocalTerminals,
    browser: &Browser,
    target: ConnectTarget,
    prompts: broadcast::Sender<SessionEvent>,
) -> Result<Arc<SftpClient>, ConnectError> {
    let plan = match target {
        ConnectTarget::Saved { id, .. } => {
            let saved = terminals.saved_session(&id).await?;
            *browser.start.lock().unwrap_or_else(PoisonError::into_inner) = Start {
                path: saved.sftp_start_path.clone(),
                flavour: CliFlavour::from_id(saved.cli_flavour.as_deref()),
            };
            if saved.protocol == SessionProtocol::Ssh
                && let Some(opener) = terminals.shared_connection(&id)
            {
                match opener.open().await {
                    Ok(client) => return Ok(Arc::new(client)),
                    // The terminal's connection went away meanwhile: log in instead.
                    Err(error) => {
                        info!(code = error.code(), "the shared connection refused SFTP");
                    }
                }
            }
            terminals.files_plan_saved(saved).await?
        }
        ConnectTarget::Ssh {
            host,
            port,
            user,
            credential,
            ..
        } => {
            terminals
                .files_plan_direct(
                    host,
                    port,
                    user,
                    credential.map(|credential| credential.as_str().to_owned()),
                )
                .await?
        }
        ConnectTarget::Telnet { .. }
        | ConnectTarget::Serial { .. }
        | ConnectTarget::Console { .. }
        | ConnectTarget::LocalShell { .. } => {
            return Err(ConnectError::InvalidTarget {
                target: "this target has no file browser".to_owned(),
            });
        }
    };
    let hops = hops(plan, &prompts);
    let connection = connect_chain(hops).await.map_err(ConnectError::from)?;
    let client = connection.open_sftp().await.map_err(ConnectError::from)?;
    Ok(Arc::new(client))
}

/// The plan's hops with prompts published on the browser's own channel.
fn hops(plan: SshPlan, prompts: &broadcast::Sender<SessionEvent>) -> Vec<Hop> {
    plan.hops
        .into_iter()
        .map(|prepared| Hop {
            config: prepared.config,
            host_keys: Arc::new(SessionHostKeys {
                store: plan.host_keys.clone(),
                events: prompts.clone(),
                hop: prepared.hop_label,
            }),
            secrets: Arc::new(SessionSecrets::new(
                prepared.stored_password,
                prompts.clone(),
            )),
        })
        .collect()
}

/// Keep the client, and start the transfer worker and the connection watch.
fn start_worker(browser: &Arc<Browser>, client: Arc<SftpClient>) {
    *browser
        .client
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&client));
    let Some(queue) = browser
        .queue_rx
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    else {
        return;
    };
    let worker = tokio::spawn(run_queue(Arc::clone(browser), Arc::clone(&client), queue));
    *browser
        .worker
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(worker);
    tokio::spawn(watch_connection(Arc::downgrade(browser), client));
}

/// Notice a lost connection: stop what runs, fail what waits, then report it.
async fn watch_connection(browser: Weak<Browser>, client: Arc<SftpClient>) {
    let mut ticker = tokio::time::interval(WATCH_INTERVAL);
    loop {
        ticker.tick().await;
        let Some(browser) = browser.upgrade() else {
            return;
        };
        if browser.is_down() {
            return;
        }
        if client.is_closed()
            && browser
                .state
                .compare_exchange(OPEN, LOST, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        {
            browser.cancel_all();
            let _ = browser
                .queue
                .send(Work::Lost(SessionCloseReason::ConnectionLost));
            return;
        }
    }
}

/// Run queued transfers one at a time.
async fn run_queue(
    browser: Arc<Browser>,
    client: Arc<SftpClient>,
    mut queue: mpsc::UnboundedReceiver<Work>,
) {
    while let Some(work) = queue.recv().await {
        match work {
            Work::Transfer(job) => {
                let id = job.id;
                let outcome = if browser.is_down() {
                    cancelled_or_lost(&browser)
                } else {
                    run_job(&browser, &client, job).await
                };
                browser.finish(id, outcome);
            }
            Work::Lost(reason) => {
                // Anything queued behind the notice fails too.
                while let Ok(Work::Transfer(job)) = queue.try_recv() {
                    browser.finish(job.id, failed_outcome(SftpFailure::ConnectionLost));
                }
                browser.emit(FileEvent::Closed(reason));
                return;
            }
            Work::Stop => return,
        }
    }
}

impl Browser {
    fn is_down(&self) -> bool {
        self.state.load(Ordering::SeqCst) != OPEN
    }

    fn emit(&self, event: FileEvent) {
        // The tab may already be gone.
        let _ = self.events.send(event);
    }

    fn finish(&self, transfer: TransferId, outcome: TransferOutcome) {
        self.cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&transfer);
        self.emit(FileEvent::Finished { transfer, outcome });
    }

    fn cancel_all(&self) {
        for cancel in self
            .cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
        {
            cancel.send_replace(true);
        }
    }
}

fn failed_outcome(failure: SftpFailure) -> TransferOutcome {
    TransferOutcome::Failed {
        title: "Transfer failed".to_owned(),
        detail: format!("The transfer stopped: {failure}."),
    }
}

/// Run one transfer to its outcome.
async fn run_job(browser: &Browser, client: &SftpClient, job: Job) -> TransferOutcome {
    let Job {
        id,
        request,
        mut cancel,
    } = job;
    if *cancel.borrow() {
        return TransferOutcome::Cancelled;
    }
    let plan = match plan_transfer(client, &request).await {
        Ok(plan) => plan,
        Err(failure) => return failed_outcome(failure),
    };
    browser.emit(FileEvent::Started {
        transfer: id,
        total_bytes: plan.total,
    });
    if plan.exists {
        let answer = match request.conflict {
            ConflictPolicy::Replace => ConflictAnswer::Replace,
            ConflictPolicy::Skip => ConflictAnswer::Skip,
            ConflictPolicy::Ask => {
                let (answer, mut answers) = mpsc::channel(1);
                browser.emit(FileEvent::Conflict(ConflictPrompt {
                    transfer: id,
                    direction: request.direction,
                    destination: match request.direction {
                        TransferDirection::Upload => request.remote.clone(),
                        TransferDirection::Download => request.local.display().to_string(),
                    },
                    answer,
                }));
                tokio::select! {
                    answer = answers.recv() => answer.unwrap_or(ConflictAnswer::Skip),
                    _ = cancel.wait_for(|cancelled| *cancelled) => {
                        return cancelled_or_lost(browser);
                    }
                }
            }
        };
        if answer == ConflictAnswer::Skip {
            return TransferOutcome::Skipped;
        }
    }
    let mut reporter = Reporter::new(browser, id);
    let moved = match (request.direction, plan.folder) {
        (TransferDirection::Download, _) => {
            client
                .download(
                    &request.remote,
                    &request.local,
                    TransferControl {
                        progress: &mut |bytes| reporter.report(bytes),
                        cancel: cancel.clone(),
                    },
                )
                .await
        }
        (TransferDirection::Upload, None) => {
            client
                .upload(
                    &request.local,
                    &request.remote,
                    TransferControl {
                        progress: &mut |bytes| reporter.report(bytes),
                        cancel: cancel.clone(),
                    },
                )
                .await
        }
        (TransferDirection::Upload, Some(files)) => {
            upload_folder(
                client,
                &request,
                &files,
                plan.exists,
                &mut reporter,
                &cancel,
            )
            .await
        }
    };
    match moved {
        Ok(bytes) => {
            reporter.flush(bytes);
            TransferOutcome::Completed
        }
        Err(SftpFailure::Cancelled) => cancelled_or_lost(browser),
        Err(failure) => failed_outcome(failure),
    }
}

/// A cancellation is the user's, unless the connection went away.
fn cancelled_or_lost(browser: &Browser) -> TransferOutcome {
    if browser.state.load(Ordering::SeqCst) == LOST {
        failed_outcome(SftpFailure::ConnectionLost)
    } else {
        TransferOutcome::Cancelled
    }
}

/// What a transfer will move, learned before it starts.
struct TransferPlan {
    total: Option<u64>,
    exists: bool,
    /// For a folder upload: every file and folder under it, relative, in order.
    folder: Option<Vec<LocalItem>>,
}

enum LocalItem {
    Folder(PathBuf),
    File(PathBuf),
}

async fn plan_transfer(
    client: &SftpClient,
    request: &TransferRequest,
) -> Result<TransferPlan, SftpFailure> {
    match request.direction {
        TransferDirection::Download => {
            let source = client.stat(&request.remote).await?;
            if source.is_dir() {
                return Err(SftpFailure::Unsupported);
            }
            let exists = tokio::fs::try_exists(&request.local)
                .await
                .map_err(|_| SftpFailure::Local)?;
            Ok(TransferPlan {
                total: source.size_bytes,
                exists,
                folder: None,
            })
        }
        TransferDirection::Upload => {
            let metadata = tokio::fs::metadata(&request.local)
                .await
                .map_err(|_| SftpFailure::Local)?;
            let exists = client.exists(&request.remote).await?;
            if metadata.is_dir() {
                let (items, total) = walk(&request.local).await?;
                Ok(TransferPlan {
                    total: Some(total),
                    exists,
                    folder: Some(items),
                })
            } else {
                Ok(TransferPlan {
                    total: Some(metadata.len()),
                    exists,
                    folder: None,
                })
            }
        }
    }
}

/// Every folder and file under `root`, parents before children, and the
/// files' total size. Links are not followed.
async fn walk(root: &Path) -> Result<(Vec<LocalItem>, u64), SftpFailure> {
    let mut items = Vec::new();
    let mut total = 0_u64;
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        let mut entries = tokio::fs::read_dir(root.join(&relative))
            .await
            .map_err(|_| SftpFailure::Local)?;
        let mut found = Vec::new();
        while let Some(entry) = entries.next_entry().await.map_err(|_| SftpFailure::Local)? {
            found.push(entry);
        }
        found.sort_by_key(tokio::fs::DirEntry::file_name);
        for entry in found {
            let kind = entry.file_type().await.map_err(|_| SftpFailure::Local)?;
            let child = relative.join(entry.file_name());
            if kind.is_dir() {
                items.push(LocalItem::Folder(child.clone()));
                pending.push(child);
            } else if kind.is_file() {
                total += entry
                    .metadata()
                    .await
                    .map_err(|_| SftpFailure::Local)?
                    .len();
                items.push(LocalItem::File(child));
            }
        }
    }
    Ok((items, total))
}

/// The remote path of a local item relative to the uploaded folder.
fn remote_of(base: &str, relative: &Path) -> String {
    relative.components().fold(base.to_owned(), |path, part| {
        join_remote(&path, &part.as_os_str().to_string_lossy())
    })
}

/// Upload a folder and what is in it. A folder that did not exist is removed
/// again when the upload does not finish; one merged into keeps what it had.
async fn upload_folder(
    client: &SftpClient,
    request: &TransferRequest,
    items: &[LocalItem],
    merging: bool,
    reporter: &mut Reporter<'_>,
    cancel: &watch::Receiver<bool>,
) -> Result<u64, SftpFailure> {
    let outcome = async {
        if !merging {
            client.mkdir(&request.remote).await?;
        }
        let mut moved = 0_u64;
        for item in items {
            if *cancel.borrow() {
                return Err(SftpFailure::Cancelled);
            }
            match item {
                LocalItem::Folder(relative) => {
                    let remote = remote_of(&request.remote, relative);
                    if !client.exists(&remote).await? {
                        client.mkdir(&remote).await?;
                    }
                }
                LocalItem::File(relative) => {
                    let base = moved;
                    moved += client
                        .upload(
                            &request.local.join(relative),
                            &remote_of(&request.remote, relative),
                            TransferControl {
                                progress: &mut |bytes| reporter.report(base + bytes),
                                cancel: cancel.clone(),
                            },
                        )
                        .await?;
                }
            }
        }
        Ok(moved)
    }
    .await;
    if outcome.is_err() && !merging {
        // Best effort: the connection may be what failed.
        let _ = client.remove_recursive(&request.remote).await;
    }
    outcome
}

/// Turns per-chunk byte counts into throttled progress events.
struct Reporter<'browser> {
    browser: &'browser Browser,
    transfer: TransferId,
    reported: u64,
    at: Instant,
}

impl<'browser> Reporter<'browser> {
    fn new(browser: &'browser Browser, transfer: TransferId) -> Self {
        Self {
            browser,
            transfer,
            reported: 0,
            at: Instant::now(),
        }
    }

    fn report(&mut self, bytes: u64) {
        if bytes.saturating_sub(self.reported) >= PROGRESS_BYTES
            || self.at.elapsed() >= PROGRESS_INTERVAL
        {
            self.send(bytes);
        }
    }

    fn flush(&mut self, bytes: u64) {
        if bytes != self.reported || bytes == 0 {
            self.send(bytes);
        }
    }

    fn send(&mut self, bytes: u64) {
        self.reported = bytes;
        self.at = Instant::now();
        self.browser.emit(FileEvent::Progress {
            transfer: self.transfer,
            bytes_transferred: bytes,
        });
    }
}
