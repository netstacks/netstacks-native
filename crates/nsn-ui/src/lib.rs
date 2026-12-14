//! Widget set on GPUI, theme tokens, skins, views, modals, popovers, and keymaps.

#![forbid(unsafe_code)]

mod ago;
pub mod ai_source;
pub mod backend_source;
pub mod broadcast;
pub mod bulk_source;
mod catalog_tree;
pub mod clip_source;
mod command_safety;
pub mod cosmic_theme;
pub mod data_source;
pub mod desktop_glass;
pub mod dialogs;
pub mod enrichment_source;
pub mod files_source;
pub mod highlights_source;
pub mod host_key_source;
pub mod idle;
pub mod inbox;
pub mod layout;
pub mod layout_source;
pub mod mapped_keys_source;
pub mod palette;
pub mod panes;
pub mod paste_presets_source;
pub mod playback;
pub mod recordings_source;
pub mod serial_source;
pub mod session_logs_source;
pub mod session_settings;
pub mod sessions_source;
pub mod settings;
pub mod settings_source;
pub mod shell;
pub mod skin;
pub mod snippets_source;
pub mod terminal_settings;
mod titles;
pub mod tokens;
pub mod topology_source;
mod topology_tree;
pub mod tunnels_source;
pub mod vault_source;
pub mod views;
pub mod widgets;
pub mod workspace;
pub mod workspace_source;

use std::rc::Rc;
use std::time::Duration;

use gpui::App;

use ai_source::{AiSource, BackendAiSource};
use backend_source::BackendTabSource;
use bulk_source::{BackendBulkSource, BulkSource};
use clip_source::{BackendClipSource, ClipSource};
use data_source::{BackendDataSource, DataSource};
use enrichment_source::{BackendEnrichmentSource, EnrichmentSource};
use files_source::{BackendFilesSource, FilesSource};
use highlights_source::{BackendHighlightsSource, HighlightsSource};
use host_key_source::{BackendHostKeySource, HostKeySource};
use layout_source::{BackendLayoutSource, LayoutSource};
use mapped_keys_source::{BackendMappedKeysSource, MappedKeysSource};
use nsn_backend::AppCore;
use paste_presets_source::{BackendPastePresetsSource, PastePresetsSource};
use recordings_source::{BackendRecordingSource, RecordingSource};
use serial_source::{BackendSerialPortSource, SerialPortSource};
use session_logs_source::{BackendSessionLogSource, SessionLogSource};
use sessions_source::{BackendSessionsSource, SessionsSource};
use settings::keys;
use settings_source::{BackendSettingsSource, SettingsSource};
use skin::{ActionSet, install_chrome, window_options};
use snippets_source::{BackendSnippetsSource, SnippetsSource};
use tokens::{Skin, Theme, tokens};
use topology_source::{BackendTopologySource, TopologySource};
use tunnels_source::{BackendTunnelsSource, TunnelsSource};
use vault_source::{BackendVaultSource, VaultSource};
use widgets::Assets;
use workspace::{Services, Workspace};
use workspace_source::{BackendWorkspaceSource, WorkspaceSource};

/// How long the start-up waits for the stored layout skin before giving up.
const SKIN_READ_TIMEOUT: Duration = Duration::from_millis(500);

/// The skin windows take at start: the one picked under **Settings →
/// Appearance → Window layout**, or the computer's own.
///
/// The one stored key is read before the first window opens, so the chrome
/// installs in the picked skin. The read runs on the application runtime and
/// the wait is bounded — a local store answers in microseconds — and every
/// surprise (no backend keeping settings, no stored value, an unknown name)
/// falls back to [`Skin::current`]: start-up never fails over a preference.
fn saved_layout_skin(
    runtime: &tokio::runtime::Handle,
    settings: Option<&Rc<dyn SettingsSource>>,
) -> Skin {
    let Some(source) = settings else {
        return Skin::current();
    };
    let receiver = source.with_prefix(keys::APP_SKIN);
    let stored = runtime.block_on(async move {
        // Three layers peel off: the wait's own deadline, the receiver's
        // closed-channel error, and the store's failure — anything odd falls
        // through to the computer's own skin.
        match tokio::time::timeout(SKIN_READ_TIMEOUT, receiver).await {
            Ok(Ok(Ok(pairs))) => pairs
                .into_iter()
                .find_map(|(key, value)| (key == keys::APP_SKIN).then_some(value)),
            _ => None,
        }
    });
    stored
        .as_deref()
        .and_then(Skin::from_id)
        .unwrap_or_else(Skin::current)
}

/// Runs the application event loop.
///
/// It opens the windows of the last run with every tab disconnected, or one
/// window with a local shell when there is nothing to restore. Every tab opens
/// through the local backend of `core`. If the core has none, or GPUI cannot
/// install the static chrome or open the initial window, this prints the error
/// to stderr and exits the process with a non-zero status.
// One statement per service the window is given.
#[allow(clippy::too_many_lines)]
pub fn run(core: &AppCore) {
    let Some(source) = BackendTabSource::local(core) else {
        eprintln!("the application core has no local backend");
        std::process::exit(1);
    };
    // Multi-send exists only when the backend serves bulk input.
    let multi_send = source.serves_bulk();
    let tabs = Rc::new(source);
    // The history control exists only when the backend keeps a history.
    let clips = BackendClipSource::local(core).map(|clips| Rc::new(clips) as Rc<dyn ClipSource>);
    // The snippets control exists only when the backend keeps snippets.
    let snippets = BackendSnippetsSource::local(core)
        .map(|snippets| Rc::new(snippets) as Rc<dyn SnippetsSource>);
    // The Highlighting page exists only when the backend keeps highlight rules.
    let highlights = BackendHighlightsSource::local(core)
        .map(|highlights| Rc::new(highlights) as Rc<dyn HighlightsSource>);
    // The vault menus exist only when the backend keeps a vault.
    let vault = BackendVaultSource::local(core).map(|vault| Rc::new(vault) as Rc<dyn VaultSource>);
    // The sidebar and the session menus exist only when there is a catalogue.
    let sessions = BackendSessionsSource::local(core)
        .map(|sessions| Rc::new(sessions) as Rc<dyn SessionsSource>);
    // The Host key popover exists only when the backend serves host-key pinning.
    let host_keys = BackendHostKeySource::local(core)
        .map(|host_keys| Rc::new(host_keys) as Rc<dyn HostKeySource>);
    // Windows and tabs are restored only when the backend keeps a layout.
    let layouts =
        BackendLayoutSource::local(core).map(|layouts| Rc::new(layouts) as Rc<dyn LayoutSource>);
    // Hover enrichment exists only when the backend serves it.
    let enrichment = BackendEnrichmentSource::local(core)
        .map(|enrichment| Rc::new(enrichment) as Rc<dyn EnrichmentSource>);
    // Recordings exist only when the backend keeps them.
    let recordings = BackendRecordingSource::local(core)
        .map(|recordings| Rc::new(recordings) as Rc<dyn RecordingSource>);
    let optional = Optional::of(core);
    // The terminal settings have their defaults when the backend keeps none.
    let settings = BackendSettingsSource::local(core)
        .map(|settings| Rc::new(settings) as Rc<dyn SettingsSource>);
    // Standalone tunnels and per-session port forwards exist when the backend serves them.
    let tunnels =
        BackendTunnelsSource::local(core).map(|tunnels| Rc::new(tunnels) as Rc<dyn TunnelsSource>);
    // The Files tabs exist when the backend serves SFTP.
    let files = BackendFilesSource::local(core).map(|files| Rc::new(files) as Rc<dyn FilesSource>);
    // The Topologies section and its tabs exist when the backend serves topology files.
    let topology = BackendTopologySource::local(core)
        .map(|topology| Rc::new(topology) as Rc<dyn TopologySource>);
    // The serial forms enumerate the platform's ports when there is a local backend.
    let serial = BackendSerialPortSource::local(core)
        .map(|serial| Rc::new(serial) as Rc<dyn SerialPortSource>);
    let skin = saved_layout_skin(core.runtime(), settings.as_ref());
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            let theme = tokens(skin, Theme::dark());
            let mut actions = ActionSet::local_shell(skin, false).with_windows();
            if clips.is_some() {
                actions = actions.with_clipboard_history();
            }
            if snippets.is_some() {
                actions = actions.with_snippets();
            }
            if vault.is_some() {
                actions = actions.with_vault();
            }
            if sessions.is_some() {
                actions = actions.with_sessions();
            }
            if host_keys.is_some() {
                actions = actions.with_host_keys();
            }
            if settings.is_some() {
                actions = actions.with_settings();
            }
            if files.is_some() {
                actions = actions.with_files();
            }
            if topology.is_some() {
                actions = actions.with_topology();
            }
            if recordings.is_some() {
                actions = actions.with_recordings();
            }
            if multi_send {
                actions = actions.with_multi_send();
            }
            actions = optional.actions(actions);
            if let Err(error) = install_chrome(cx, skin, &actions) {
                eprintln!("failed to install NetStacks chrome: {error}");
                std::process::exit(1);
            }
            let workspace = Workspace::new(
                skin,
                theme,
                actions,
                Services {
                    tabs,
                    clips,
                    snippets,
                    highlights,
                    vault,
                    sessions,
                    host_keys,
                    layouts,
                    enrichment,
                    recordings,
                    session_logs: optional.session_logs,
                    mapped_keys: optional.mapped_keys,
                    paste_presets: optional.paste_presets,
                    workspace: optional.workspace,
                    data: optional.data,
                    bulk: optional.bulk,
                    ai: optional.ai,
                    settings,
                    tunnels,
                    files,
                    topology,
                    serial,
                },
                window_options,
            );
            workspace.watch_lifecycle(cx);
            workspace.start(cx);
            cx.activate(true);
        });
}

/// The optional features a backend serves: the session logs (`docs/11`
/// M2-T11), Broadcast Command (M2-T12), mapped keys (M2-T13) and the workspace
/// state with its saved layouts (M2-T14). Each is
/// absent when the backend does not serve it.
struct Optional {
    session_logs: Option<Rc<dyn SessionLogSource>>,
    mapped_keys: Option<Rc<dyn MappedKeysSource>>,
    paste_presets: Option<Rc<dyn PastePresetsSource>>,
    workspace: Option<Rc<dyn WorkspaceSource>>,
    data: Option<Rc<dyn DataSource>>,
    bulk: Option<Rc<dyn BulkSource>>,
    ai: Option<Rc<dyn AiSource>>,
}

impl Optional {
    fn of(core: &AppCore) -> Self {
        Self {
            session_logs: BackendSessionLogSource::local(core)
                .map(|source| Rc::new(source) as Rc<dyn SessionLogSource>),
            mapped_keys: BackendMappedKeysSource::local(core)
                .map(|source| Rc::new(source) as Rc<dyn MappedKeysSource>),
            data: BackendDataSource::local(core)
                .map(|source| Rc::new(source) as Rc<dyn DataSource>),
            workspace: BackendWorkspaceSource::local(core)
                .map(|source| Rc::new(source) as Rc<dyn WorkspaceSource>),
            paste_presets: BackendPastePresetsSource::local(core)
                .map(|source| Rc::new(source) as Rc<dyn PastePresetsSource>),
            bulk: BackendBulkSource::local(core)
                .map(|source| Rc::new(source) as Rc<dyn BulkSource>),
            ai: BackendAiSource::local(core).map(|source| Rc::new(source) as Rc<dyn AiSource>),
        }
    }

    /// The actions of the features the backend serves, added only for those.
    fn actions(&self, mut actions: ActionSet) -> ActionSet {
        if self.session_logs.is_some() {
            actions = actions.with_session_logs();
        }
        if self.bulk.is_some() {
            actions = actions.with_broadcast();
        }
        if self.data.is_some() {
            actions = actions.with_data_files();
            if self
                .data
                .as_ref()
                .is_some_and(|data| data.can_import_netstacks())
            {
                actions = actions.with_netstacks_import();
            }
        }
        if self.workspace.is_some() {
            actions = actions.with_workspace();
        }
        if self.mapped_keys.is_some() {
            actions = actions.with_mapped_keys();
        }
        if self.ai.is_some() {
            actions = actions.with_ai();
        }
        actions
    }
}
