//! The platform runtime: product assembly, command execution, the task event pump, context
//! snapshots and layout persistence.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use workbench_api as api;
use api::{
    ComboState, CommandArgs, CommandCtx, CommandExecution, CommandInvocation, CommandKind,
    CommandResult, CtxSnapshot, DocSummary, Entitlements as _, Hotkey, InvocationRecord,
    InvocationStatus, PanelId, Registry, ServiceHost, TaskEvent, ViewTypeId, Workbench,
};

use product_kit::RefreshSchedule;

use crate::entitlement_refresh::SessionEntitlements;
use crate::executor::AsyncExecutor;
use crate::platform_cmds;

/// Capacity of the invocation history ring buffer.
const INVOCATION_HISTORY: usize = 100;

/// What the runtime keeps for a product that limits features.
struct EntitlementState {
    /// What `host.entitlements` answers from.
    session: Arc<SessionEntitlements>,
    schedule: RefreshSchedule,
    /// The features named by `requires`, and the last answer for each.
    gated: Vec<(String, bool)>,
}

/// One row of the Commands & Shortcuts dialog. `group` and `label` are i18n keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandListing {
    /// The command id the row runs.
    pub id: String,
    pub group: String,
    pub label: String,
    pub hotkey: Option<String>,
}

/// The items of a ribbon group that run a command when used on their own: a pure menu button
/// only opens its entries, and a combo needs a value.
fn runnable_items<'a>(items: &'a [api::ToolbarItem], out: &mut Vec<&'a api::ToolbarItem>) {
    for item in items {
        match &item.kind {
            api::RibbonItemKind::Command | api::RibbonItemKind::Toggle => out.push(item),
            api::RibbonItemKind::Split { items } => {
                out.push(item);
                runnable_items(items, out);
            }
            api::RibbonItemKind::Menu { items } => runnable_items(items, out),
            api::RibbonItemKind::Combo => {}
        }
    }
}

/// Autosave and crash recovery. On the web the state store is localStorage
/// with base64-encoded binary values, so autosave works there too; the
/// clean-exit marker is best-effort because a closed tab may not run Drop.
/// The product hook mapping an open document to its project scope key.
pub type ProjectScope = Arc<dyn Fn(&api::Document) -> Option<String> + Send + Sync>;

const AUTOSAVE: bool = true;
/// Where autosaves live in the state store.
pub(crate) const AUTOSAVE_DIR: &str = "autosave/";

/// The state-store key of a document's autosave without its extension
/// (`autosave/<id>_<title>_`): the content is `<stem>.<ext>`, its metadata
/// `<stem>.json`. The runtime document id keeps two same-titled documents
/// from overwriting each other's autosave; the title is cut down to
/// characters safe in a file name.
pub(crate) fn autosave_stem(id: api::DocumentId, title: &str) -> String {
    let safe: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    format!("{AUTOSAVE_DIR}{}_{safe}_", id.0)
}
/// The newest crash report already announced at a launch.
const CRASH_REPORTS_SEEN: &str = "crash_reports_seen";
/// Written on a clean exit; missing at startup means the last session crashed.
const CLEAN_EXIT: &str = "autosave/session.clean";
/// The settings' key in the state store.
pub(crate) const SETTINGS: &str = "settings.json";

/// The platform runtime. Owned by the UI thread; the frontend calls [`AppRuntime::frame_tick`]
/// on its own timer (decoupled from view rendering: gpui only redraws on invalidation, so a
/// render-driven pump stalls while the UI is idle).
pub struct AppRuntime {
    registry: Registry,
    pub host: ServiceHost,
    product_id: String,
    product_name: String,
    /// Product identity and branding (product.toml; the builder's defaults when none is given).
    profile: api::ProductProfile,
    snapshot: CtxSnapshot,
    /// The app's own state: settings, layout, autosaves, the clean-exit marker.
    state: Arc<dyn api::StateStore>,
    /// The layout's key in `state`.
    layout_key: String,
    /// Product hook mapping an open document to its project scope.
    project_scope: Option<ProjectScope>,
    /// The project scope whose layout is currently loaded (None: global).
    active_project_scope: Option<String>,
    /// The active document as of the last project-scope check.
    last_active_document: Option<api::DocumentId>,
    /// The layout as last loaded or saved, so an unchanged one isn't rewritten.
    saved_layout: Option<String>,
    /// None when the product limits nothing.
    entitlements: Option<EntitlementState>,
    /// Each document's revision and title as last autosaved.
    autosaved: HashMap<api::DocumentId, (u64, String)>,
    /// Seconds accumulated since the last autosave.
    autosave_accum: f32,
    /// Seconds accumulated since the last design-lock refresh.
    lock_refresh_accum: f32,
    dispatch_depth: u32,
    /// The shared async executor for Async commands.
    executor: AsyncExecutor,
    shutdown: Arc<AtomicBool>,
    /// Command invocation history (queryable, for logs/automated tests/diagnostics,
    /// design.md §16.4).
    invocations: VecDeque<InvocationRecord>,
    invocation_seq: u64,
    /// The file dialog in flight (the in-app picker or the OS's dialog); both
    /// end in [`api::AppServices::finish_file_dialog`].
    dialog_in_flight: Option<FileDialogRequest>,
    /// Finished I/O's continuations ([`api::AppServices::spawn_io`]), run by
    /// `frame_tick`.
    io_done_tx: std::sync::mpsc::Sender<api::UiThen>,
    io_done_rx: std::sync::mpsc::Receiver<api::UiThen>,
    /// I/O started and not yet drained.
    io_pending: usize,
    /// Web crash-recovery read of the OPFS autosave area; lands on a later
    /// tick (`None` on desktop and once the read is drained).
    #[cfg(target_arch = "wasm32")]
    web_recovery: Option<std::sync::mpsc::Receiver<Vec<(String, Vec<u8>)>>>,
}

/// A UI action waiting for the user to pick a file
/// ([`api::AppServices::request_file_dialog`]).
pub(crate) struct FileDialogRequest {
    /// File filter extensions (empty = no filter).
    pub extensions: Vec<String>,
    /// Default file name (save dialog); `None` for an open dialog.
    pub default_name: Option<String>,
    /// The follow-up run on the UI thread once the choice is in (`None` = cancelled).
    pub action: api::FileDialogAction,
}

impl AppRuntime {
    // ---- Queries (for frontend rendering) ----

    pub fn product_id(&self) -> &str {
        &self.product_id
    }

    pub fn product_name(&self) -> &str {
        &self.product_name
    }

    /// Product identity and branding (the one source for the window title, ribbon logo and
    /// About dialog).
    pub fn profile(&self) -> &api::ProductProfile {
        &self.profile
    }

    pub fn snapshot(&self) -> &CtxSnapshot {
        &self.snapshot
    }

    pub fn command_title(&self, id: &str) -> Option<String> {
        self.registry.command(id).map(|c| c.title.clone())
    }

    /// The command's icon asset path (None when unset; the UI falls back to plain text).
    pub fn command_icon(&self, id: &str) -> Option<String> {
        self.registry.command(id).and_then(|c| c.icon.clone())
    }

    pub fn command_hotkey_label(&self, id: &str) -> Option<String> {
        self.registry.command(id).and_then(|c| c.hotkey).map(|h| h.to_string())
    }

    /// Whether the command is currently enabled (per the snapshot the last frame_tick made).
    pub fn is_enabled(&self, id: &str) -> bool {
        match self.registry.command(id) {
            Some(def) if def.requires.as_deref().is_some_and(|f| !self.host.allows(f)) => false,
            Some(def) => match &def.enabled {
                Some(f) => f(&self.snapshot),
                None => true,
            },
            None => false,
        }
    }

    /// Whether a toggle command is currently checked (ribbon-bar.md §4.2: the checked state is
    /// a query on the command system, the ribbon keeps no toggle state of its own; always false
    /// when unregistered or without a checked condition).
    pub fn is_checked(&self, id: &str) -> bool {
        match self.registry.command(id) {
            Some(def) => match &def.checked {
                Some(f) => f(&self.snapshot),
                None => false,
            },
            None => false,
        }
    }

    /// A combo command's current state (current value + options, ribbon-bar.md §4.2: queried
    /// every frame; always None when unregistered or without a combo query).
    pub fn combo_state(&self, id: &str) -> Option<ComboState> {
        match self.registry.command(id) {
            Some(def) => def.combo.as_ref().and_then(|f| f(&self.snapshot)),
            None => None,
        }
    }

    /// The last N command invocation records (design.md §16.4: state automated tests can
    /// query).
    pub fn recent_invocations(&self) -> impl Iterator<Item = &InvocationRecord> {
        self.invocations.iter().rev()
    }

    /// IDs of the plugins that loaded (phase 3).
    pub fn plugins_loaded(&self) -> &[String] {
        &self.registry.plugins_loaded
    }

    /// Rejected/failed plugins and why (phase 3, acceptance #19/#20 diagnostics).
    pub fn plugins_rejected(&self) -> &[(String, String)] {
        &self.registry.plugins_rejected
    }

    /// The unified command entry point (tracked, design.md §10.1): returns the immediate
    /// result + the async task handle.
    pub fn execute_command_tracked(&mut self, id: &str, args: &CommandArgs) -> CommandInvocation {
        let seq = self.invocation_seq + 1;
        let result = self.execute_command(id, args);
        let record = self
            .invocations
            .iter()
            .find(|r| r.seq == seq)
            .cloned()
            .expect("the invocation record is registered");
        let task_id = record.task_id;
        CommandInvocation {
            record,
            result,
            task_id,
        }
    }

    /// Run what `hotkey` is bound to, unless a modal overlay is open. Returns whether anything
    /// ran.
    pub fn press_hotkey(&mut self, hotkey: Hotkey) -> bool {
        if self.host.ws.is_modal() {
            return false;
        }
        let bound: Vec<String> = self
            .registry
            .commands()
            .filter(|def| def.hotkey == Some(hotkey))
            .map(|def| def.id.0.clone())
            .collect();
        for id in &bound {
            let _ = self.execute_command(id, &CommandArgs::default());
        }
        !bound.is_empty()
    }

    /// What the Commands & Shortcuts dialog lists, each command once: the ribbon's commands
    /// in ribbon order, then the ones only a hotkey reaches.
    pub fn command_listing(&self) -> Vec<CommandListing> {
        let mut listed = std::collections::HashSet::new();
        let mut rows = Vec::new();
        for group in self.host.ws.ribbon_groups() {
            let mut items = Vec::new();
            runnable_items(&group.items, &mut items);
            for item in items {
                let Some(def) = self.registry.command(&item.command.0) else {
                    continue;
                };
                if listed.insert(item.command.0.as_str()) {
                    rows.push(CommandListing {
                        id: item.command.0.clone(),
                        group: group.title.clone(),
                        label: item.label.clone().unwrap_or_else(|| def.title.clone()),
                        hotkey: def.hotkey.map(|h| h.to_string()),
                    });
                }
            }
        }
        let hotkey_only = self
            .registry
            .commands()
            .filter(|def| def.hotkey.is_some() && !listed.contains(def.id.0.as_str()));
        rows.extend(hotkey_only.map(|def| CommandListing {
            id: def.id.0.clone(),
            group: "Other".to_string(),
            label: def.title.clone(),
            hotkey: def.hotkey.map(|h| h.to_string()),
        }));
        rows
    }

    /// Command search over what the user can run. Matches the translated
    /// label first, then the command id, then the group title; a
    /// whitespace-separated query whose tokens all match somewhere ranks
    /// after direct substring hits. With an empty query the ribbon rows
    /// come first in their normal order.
    pub fn search_commands(&self, query: &str, limit: usize) -> Vec<CommandListing> {
        let query = query.trim().to_lowercase();
        let tokens: Vec<&str> = query.split_whitespace().collect();
        let mut rows: Vec<(u8, CommandListing)> = self
            .command_listing()
            .into_iter()
            .filter_map(|row| {
                let label = self.host.tr(&row.label).to_lowercase();
                let id = row.id.to_lowercase();
                let group = self.host.tr(&row.group).to_lowercase();
                let score = if query.is_empty() || label.contains(&query) {
                    0
                } else if id.contains(&query) {
                    1
                } else if group.contains(&query) {
                    2
                } else if tokens.iter().all(|token| {
                    label.contains(token) || id.contains(token) || group.contains(token)
                }) {
                    3
                } else {
                    return None;
                };
                Some((score, row))
            })
            .collect();
        if !query.is_empty() {
            rows.sort_by(|a, b| {
                a.0.cmp(&b.0)
                    .then(a.1.label.cmp(&b.1.label))
                    .then(a.1.id.cmp(&b.1.id))
            });
        }
        rows.into_iter().take(limit).map(|(_, row)| row).collect()
    }

    /// Where the app's own state lives (settings, layout, autosaves).
    pub fn state(&self) -> &Arc<dyn api::StateStore> {
        &self.state
    }

    // ---- Frame driving ----

    /// Where an OS file dialog starts: the designs folder for a save, the
    /// folder used last for an open, falling back to the last folder.
    fn dialog_initial_dir(&self, save: bool) -> Option<std::path::PathBuf> {
        let key = if save {
            "files.designs_folder"
        } else {
            "files.last_folder"
        };
        let value = self.host.settings.get_str(key, "");
        let value = if value.is_empty() {
            self.host.settings.get_str("files.last_folder", "")
        } else {
            value
        };
        (!value.is_empty()).then(|| std::path::PathBuf::from(value))
    }

    /// Ask the user for a file (see [`api::AppServices::request_file_dialog`]):
    /// the in-app picker over the storage it browses (`ws.file_picker`, drawn
    /// by the frontend), else the OS's dialog for the local file system, run
    /// as I/O off the UI thread.
    pub(crate) fn request_dialog(&mut self, request: FileDialogRequest) {
        use api::AppServices as _;
        if self.dialog_in_flight.is_some() {
            self.host.log.warn("A dialog is already open; ignoring the new open/save request");
            return;
        }
        let picker = api::FilePicker::new(
            request.default_name.clone(),
            request.extensions.clone(),
            self.host.storage.in_app_sources(),
        );
        if let Some(picker) = picker {
            self.dialog_in_flight = Some(request);
            self.host.ws.file_picker = Some(picker);
            crate::file_picker::list(&mut api::CommandCtx::new(self));
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.host.storage.contains(api::storage::LOCAL) {
            let initial_dir = self.dialog_initial_dir(request.default_name.is_some());
            let os_dialog = crate::dialog::pick(
                request.extensions.clone(),
                request.default_name.clone(),
                initial_dir,
            );
            self.dialog_in_flight = Some(request);
            self.spawn_io(Box::pin(async move {
                let picked = os_dialog.await.map(api::Location::local);
                Box::new(move |app: &mut dyn api::AppServices| app.finish_file_dialog(picked))
                    as api::UiThen
            }));
            return;
        }
        self.dialog_in_flight = Some(request);
        self.host.log.warn("No file storage is available");
        self.finish_file_dialog(None);
    }

    /// I/O started with [`api::AppServices::spawn_io`] whose continuation
    /// has not run yet.
    pub fn pending_io(&self) -> usize {
        self.io_pending
    }

    /// Run the continuations of finished I/O. Returns whether any ran (the
    /// UI needs a redraw).
    fn drain_io(&mut self) -> bool {
        let mut ran = false;
        while let Ok(then) = self.io_done_rx.try_recv() {
            self.io_pending -= 1;
            then(self);
            ran = true;
        }
        ran
    }

    // ---- Account sign-in ----
    // The login state machine lives on the ServiceHost (commands reach it via
    // ctx.host()); the runtime only drains phase updates each frame.

    /// Drain pending login-phase updates into `ws.account` (once per tick).
    /// Returns whether any phase update was consumed (the UI needs a redraw).
    #[cfg(feature = "account")]
    fn drain_account_login(&mut self) -> bool {
        let Some(rx) = self.host.account_login_rx.as_ref() else {
            return false;
        };
        let mut updates = Vec::new();
        while let Ok(phase) = rx.try_recv() {
            updates.push(phase);
        }
        if updates.is_empty() {
            return false;
        }
        // A terminal phase (LoggedIn / Failed) closes the flow: drop the
        // channel so the next login can start fresh.
        let closed = updates
            .last()
            .is_some_and(|p| !matches!(p, api::AccountPhase::Pending(_)));
        if closed {
            self.host.account_login_rx = None;
            self.host.account_login_cancel = None;
        }
        if let Some(phase) = updates.pop() {
            match &phase {
                api::AccountPhase::LoggedIn(user) => {
                    self.host.log.info(format!("Signed in as {}", user.name));
                    self.account_changed();
                }
                api::AccountPhase::Pending(request) if request.user_code.is_none() => {
                    self.host.ws.url_to_open = Some(request.verification_uri.clone());
                }
                _ => {}
            }
            self.host.ws.account = phase;
        }
        true
    }

    /// The platform tick: pumps task events, times autosave, syncs the active document/tab
    /// titles and refreshes the context snapshot.
    ///
    /// Returns `true` when this tick changed UI-visible state (task events, a dialog result,
    /// file I/O results, a sign-in phase, an autosave, the active document), so the frontend
    /// schedules a redraw. The frontend drives this on its own timer rather than in view
    /// rendering — gpui only redraws on invalidation, so a render-driven pump stalls while the
    /// UI is idle and task results sit in the channel unclaimed (the diagnostics panel's
    /// background task count then lags).
    pub fn frame_tick(&mut self, dt_secs: f32) -> bool {
        let mut changed = self.drain_io();
        #[cfg(target_arch = "wasm32")]
        {
            changed |= self.poll_web_recovery();
        }
        if std::mem::take(&mut self.host.ws.repaint_requested) {
            changed = true;
        }
        // Services' own background pumps (a collaboration room's socket, a
        // feed) drain here and report whether anything landed — so an idle
        // pump requests no redraw at all.
        changed |= self.host.run_tick_hooks();
        changed |= self.entitlements_changed();
        self.schedule_entitlement_check(|checks| checks.tick(dt_secs));
        #[cfg(feature = "account")]
        {
            changed |= self.drain_account_login();
        }
        changed |= self.pump_task_events();
        // Autosave
        let interval = self
            .host
            .settings
            .get_f64("autosave.interval_secs", 30.0)
            .max(5.0) as f32;
        self.autosave_accum += dt_secs.max(0.0);
        if AUTOSAVE && self.autosave_accum >= interval {
            self.autosave_accum = 0.0;
            match self.autosave_now() {
                Ok(saved) => changed |= saved > 0,
                Err(e) => {
                    self.host.log.warn(format!("Autosave failed: {e}"));
                    changed = true;
                }
            }
        }
        // Keep the advisory locks of open designs fresh.
        self.lock_refresh_accum += dt_secs.max(0.0);
        if self.lock_refresh_accum >= product_kit::design_lock::REFRESH_SECS as f32 {
            self.lock_refresh_accum = 0.0;
            product_kit::design_lock::refresh_all();
        }
        // The active document follows the active tab's binding
        if let Some(tab) = self.host.ws.active_tab() {
            if tab.document.is_some() {
                let doc = tab.document;
                let before = self.host.docs.active_id();
                self.host.docs.set_active(doc);
                changed |= self.host.docs.active_id() != before;
            }
        }
        // Follow the active document's project: moving to another project
        // restores that project's saved workspace layout.
        if let Some(doc_id) = self.host.docs.active_id() {
            if self.last_active_document != Some(doc_id) {
                self.last_active_document = Some(doc_id);
                let scope = self.project_scope.as_ref().and_then(|scope| {
                    self.host.docs.get(doc_id).and_then(|doc| scope(doc))
                });
                match (self.active_project_scope.clone(), scope) {
                    (Some(current), Some(next)) if current != next => {
                        self.switch_project_layout(&next, false);
                    }
                    (None, Some(next)) => self.active_project_scope = Some(next),
                    (Some(_), None) => self.active_project_scope = None,
                    _ => {}
                }
            }
        }
        // Sync the titles of document-bound tabs (including the unsaved marker)
        let bindings: Vec<(api::TabInstanceId, Option<api::DocumentId>)> = self
            .host
            .ws
            .tabs
            .iter()
            .map(|t| (t.instance_id, t.document))
            .collect();
        for (instance_id, doc) in bindings {
            if let Some(did) = doc {
                if let Some(d) = self.host.docs.get(did) {
                    let title = format!("{}{}", d.title, if d.dirty { " •" } else { "" });
                    if let Some(slot) = self
                        .host
                        .ws
                        .tabs
                        .iter_mut()
                        .find(|t| t.instance_id == instance_id)
                    {
                        changed |= slot.title != title;
                        slot.title = title;
                    }
                } else {
                    // The bound document is gone: unbind (the close flow normally prevents
                    // this; defensive)
                    if let Some(slot) = self
                        .host
                        .ws
                        .tabs
                        .iter_mut()
                        .find(|t| t.instance_id == instance_id)
                    {
                        if slot.document.is_some() {
                            slot.document = None;
                            changed = true;
                        }
                    }
                }
            }
        }
        self.snapshot = self.make_snapshot();
        // Keep scheduling frames while tasks run (progress animation); `changed` is true on
        // the tick that takes a task's terminal event, so the panel drops the "running" count
        // back to 0.
        changed |= self.host.tasks.summary().0 > 0;
        changed
    }

    // ---- Autosave and crash recovery (phase 5: §18) ----
    //
    // Autosaves are pairs of entries under `autosave/` in the state store: the content
    // `<title>_.<ext>` and the metadata `<title>_.json`; a clean exit writes
    // `autosave/session.clean`.

    /// Write one autosave entry. Desktop uses the state store (a directory);
    /// the web uses OPFS directly because its `StateStore` is localStorage
    /// (text-only) and the autosave payload is a binary container.
    #[cfg(not(target_arch = "wasm32"))]
    fn write_autosave(
        state: &dyn api::StateStore,
        key: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        state.write(key, bytes)
    }

    #[cfg(target_arch = "wasm32")]
    fn write_autosave(
        _state: &dyn api::StateStore,
        key: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        product_kit::opfs::write_background(key, bytes.to_vec());
        Ok(())
    }

    /// Serialize every dirty document into the autosave area now (`autosave/<title>_.<ext>`).
    /// Leaves the documents' dirty/location state alone — the user's save flow is unaffected.
    pub fn autosave_now(&mut self) -> Result<usize, String> {
        if !AUTOSAVE {
            return Err("Autosave is disabled".to_string());
        }
        let docs = &self.host.docs;
        let dirty: Vec<_> = docs
            .docs()
            .filter(|d| d.dirty)
            .map(|d| {
                let ext = docs
                    .type_of(&d.type_id)
                    .and_then(|t| t.extensions.first().cloned())
                    .unwrap_or_else(|| "dat".to_string());
                (d.id, d.revision, d.title.clone(), d.type_id.clone(), ext)
            })
            .collect();
        let mut saved = 0;
        for (id, revision, title, type_id, ext) in dirty {
            saved += 1;
            // An idle document has nothing new to write, and every write syncs to disk.
            if self.autosaved.get(&id).is_some_and(|last| last.0 == revision && last.1 == title) {
                continue;
            }
            let bytes = self.host.docs.encode(id)?;
            let stem = autosave_stem(id, &title);
            Self::write_autosave(self.state.as_ref(), &format!("{stem}.{ext}"), &bytes)?;
            // Metadata sidecar: the original title for recovery (and the real type, for
            // diagnostics)
            let meta = serde_json::json!({ "doc_id": id.0, "type_id": type_id.0, "title": title });
            let _ = Self::write_autosave(
                self.state.as_ref(),
                &format!("{stem}.json"),
                meta.to_string().as_bytes(),
            );
            self.autosaved.insert(id, (revision, title));
        }
        self.host.stats.autosaves += 1;
        if saved > 0 {
            self.host.log.info(format!("Autosave: {saved} documents"));
        }
        Ok(saved)
    }

    /// At startup: if the last session exited abnormally (no clean-exit marker), recover the
    /// autosaved documents. After a clean exit the autosave area is cleared — an old session's
    /// autosaves must not pop up after some later crash.
    fn restore_session(&mut self) {
        if self.state.read(CLEAN_EXIT).is_some() {
            // Consume the marker: a clean exit is only attested once, so a
            // crash later in THIS session still recovers its autosaves.
            self.state.remove(CLEAN_EXIT);
            for key in self.state.keys(AUTOSAVE_DIR) {
                self.state.remove(&key);
            }
            #[cfg(target_arch = "wasm32")]
            product_kit::opfs::clear_background(AUTOSAVE_DIR);
            return;
        }
        self.host
            .log
            .warn("[Session] The last session did not exit cleanly; recovering autosaves…");
        self.recover_autosaves();
        #[cfg(target_arch = "wasm32")]
        {
            let (tx, rx) = std::sync::mpsc::channel();
            product_kit::opfs::read_all_background(AUTOSAVE_DIR, tx);
            self.web_recovery = Some(rx);
        }
    }

    /// Drain the background OPFS autosave read (web): recover the documents
    /// and remove the consumed entries from browser storage.
    #[cfg(target_arch = "wasm32")]
    fn poll_web_recovery(&mut self) -> bool {
        let Some(rx) = self.web_recovery.as_ref() else {
            return false;
        };
        match rx.try_recv() {
            Ok(entries) => {
                self.web_recovery = None;
                let removed = self.recover_autosave_entries(entries);
                for key in removed {
                    product_kit::opfs::remove_background(&key);
                }
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.web_recovery = None;
                false
            }
        }
    }

    fn view_refusal(&self, type_id: &ViewTypeId) -> Option<String> {
        let feature = self.host.ws.view_def(type_id)?.requires.as_deref()?;
        self.host.refusal(feature)
    }

    fn panel_refusal(&self, id: &PanelId) -> Option<String> {
        let feature = self.host.ws.panel_def(id)?.requires.as_deref()?;
        self.host.refusal(feature)
    }

    /// Close the tabs and hide the panels the user may not use; returns why, one per item.
    fn withdraw_refused(&mut self) -> Vec<String> {
        let ws = &self.host.ws;
        let tabs: Vec<_> = ws
            .tabs
            .iter()
            .filter_map(|tab| Some((tab.instance_id, self.view_refusal(&tab.type_id)?)))
            .collect();
        let panels: Vec<_> = ws
            .panels
            .iter()
            .filter(|panel| panel.visible)
            .filter_map(|panel| Some((panel.id.clone(), self.panel_refusal(&panel.id)?)))
            .collect();
        let mut refusals = Vec::new();
        for (tab, refusal) in tabs {
            self.host.ws.close_tab_by_instance(tab);
            refusals.push(refusal);
        }
        for (panel, refusal) in panels {
            let _ = self.host.ws.toggle_panel(&panel);
            refusals.push(refusal);
        }
        refusals
    }

    /// Whether the product's answers changed since the last tick (an activation, an expiry),
    /// so disabled controls are redrawn; what is no longer allowed is withdrawn.
    fn entitlements_changed(&mut self) -> bool {
        let Some(state) = &mut self.entitlements else {
            return false;
        };
        let mut changed = false;
        for (feature, last) in &mut state.gated {
            let allowed = state.session.allows(feature);
            changed |= allowed != *last;
            *last = allowed;
        }
        if !changed {
            return false;
        }
        state.schedule.answers_changed();
        self.host.log.info("The available features changed");
        for refusal in self.withdraw_refused() {
            self.host.log.warn(refusal);
        }
        self.snapshot = self.make_snapshot();
        true
    }

    /// The user asked to close the window. True when it can close now; otherwise the user is
    /// asked about the unsaved documents, and `ws.close_approved` says when it may.
    pub fn request_close(&mut self) -> bool {
        if !self.host.docs.has_unsaved() {
            return true;
        }
        // A file dialog in flight is a choice the user has to finish first.
        if self.dialog_in_flight.is_none() {
            self.host.ws.text_edit = None;
            self.host.ws.dialog = Some(api::PlatformDialog::UnsavedChanges);
        }
        false
    }

    /// The app's window came back to the foreground, which is when a plan bought elsewhere
    /// should show up.
    pub fn window_activated(&mut self) {
        self.schedule_entitlement_check(RefreshSchedule::activated);
    }

    /// Someone else is signed in, so what the last user could use doesn't carry over.
    #[cfg(feature = "account")]
    fn account_changed(&mut self) {
        if let Some(state) = &self.entitlements {
            state.session.forget();
        }
        self.schedule_entitlement_check(RefreshSchedule::asked);
    }

    fn schedule_entitlement_check(&mut self, decide: impl FnOnce(&mut RefreshSchedule) -> bool) {
        let Some(state) = &mut self.entitlements else {
            return;
        };
        if decide(&mut state.schedule) {
            let session = state.session.clone();
            self.start_entitlement_check(session);
        }
    }

    fn start_entitlement_check(&mut self, session: Arc<SessionEntitlements>) {
        use api::AppServices as _;
        self.spawn_io(Box::pin(async move {
            let result = session.refresh().await;
            Box::new(move |app: &mut dyn api::AppServices| app.finish_entitlements_refresh(result))
                as api::UiThen
        }));
    }

    /// At startup: say so once if crash reports were written since the last launch, send them
    /// if the user agreed, and drop the oldest ones past the limit.
    fn handle_crash_reports(&mut self, reporter: Option<Arc<dyn api::CrashReporter>>) {
        use crate::diagnostics::{crash_reports, KEPT_REPORTS, SEND_CRASH_REPORTS};

        let reports = crash_reports(self.state.as_ref());
        let excess = reports.len().saturating_sub(KEPT_REPORTS);
        for key in &reports[..excess] {
            self.state.remove(key);
        }
        let seen = self.state.read(CRASH_REPORTS_SEEN).unwrap_or_default();
        let seen = String::from_utf8_lossy(&seen);
        let new: Vec<&String> =
            reports[excess..].iter().filter(|key| key.as_str() > seen.as_ref()).collect();
        let Some(newest) = new.last() else {
            return;
        };
        let _ = self.state.write(CRASH_REPORTS_SEEN, newest.as_bytes());
        self.host.log.warn(format!(
            "A crash was recorded since the last launch ({} report(s)); Export Diagnostics \
             includes the details",
            new.len()
        ));

        let Some(reporter) = reporter else {
            return;
        };
        if !self.host.settings.get_bool(SEND_CRASH_REPORTS, false) {
            return;
        }
        let reports: Vec<(String, String)> = new
            .iter()
            .filter_map(|key| {
                let text = String::from_utf8_lossy(&self.state.read(key)?).into_owned();
                let name = key.strip_prefix(crate::diagnostics::CRASH_DIR).unwrap_or(key);
                Some((name.to_string(), text))
            })
            .collect();
        let send = move || -> Vec<String> {
            reports
                .iter()
                .filter_map(|(name, text)| {
                    let error = reporter.send(name, text).err()?;
                    Some(format!("Failed to send crash report {name}: {error}"))
                })
                .collect()
        };
        api::AppServices::spawn_io(self, Box::pin(async move {
            #[cfg(not(target_arch = "wasm32"))]
            let failures = blocking::unblock(send).await;
            #[cfg(target_arch = "wasm32")]
            let failures = send();
            Box::new(move |app: &mut dyn api::AppServices| {
                for failure in failures {
                    app.host().log.warn(failure);
                }
            }) as api::UiThen
        }));
    }

    /// Reopen the documents in the autosave area (marked unsaved) and remove their entries.
    /// An entry that can't be recovered, such as one from a newer build, stays until the next
    /// clean exit, so a user going back to that build can still get it.
    fn recover_autosaves(&mut self) {
        let keys = self.state.keys(AUTOSAVE_DIR);
        let entries: Vec<(String, Vec<u8>)> = keys
            .into_iter()
            .filter_map(|key| {
                let bytes = self.state.read(&key)?;
                Some((key, bytes))
            })
            .collect();
        let removed = self.recover_autosave_entries(entries);
        for key in removed {
            self.state.remove(&key);
        }
    }

    /// Recover the documents in `entries` (pairs of state-store key and
    /// bytes) and return the keys consumed by successful recoveries. An entry
    /// that can't be recovered, such as one from a newer build, stays until
    /// the next clean exit, so a user going back to that build can still get
    /// it.
    fn recover_autosave_entries(&mut self, entries: Vec<(String, Vec<u8>)>) -> Vec<String> {
        use std::collections::BTreeMap;
        let entries: BTreeMap<String, Vec<u8>> = entries.into_iter().collect();
        let keys: Vec<String> = entries.keys().cloned().collect();
        let mut removed = Vec::new();
        let mut recovered = 0;
        for (meta_key, stem) in keys.iter().filter_map(|k| Some((k, k.strip_suffix(".json")?))) {
            // The content entry of the same name; its extension is the document type's
            let content = keys.iter().find(|key| {
                key.strip_prefix(stem)
                    .and_then(|rest| rest.strip_prefix('.'))
                    .is_some_and(|ext| ext != "json")
            });
            let Some(content_key) = content else { continue };
            let Some(meta) = entries
                .get(meta_key)
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
            else {
                continue;
            };
            let name = stem.strip_prefix(AUTOSAVE_DIR).unwrap_or(stem);
            let title = format!(
                "[Recovered] {}",
                meta.get("title").and_then(|t| t.as_str()).unwrap_or(name)
            );
            // The recovered document gets no file: its first save asks where
            // to put it.
            let restored = self
                .host
                .docs
                .type_for(content_key)
                .and_then(|type_id| {
                    let bytes = entries.get(content_key).ok_or("The content is gone")?;
                    self.host.docs.open_bytes(&type_id, &title, None, bytes)
                });
            match restored {
                Ok(id) => {
                    if let Some(d) = self.host.docs.get_mut(id) {
                        d.dirty = true; // recovered content is saved only once the user confirms
                    }
                    self.host.docs.set_active(Some(id));
                    removed.push(meta_key.clone());
                    removed.push(content_key.clone());
                    recovered += 1;
                }
                Err(e) => self
                    .host
                    .log
                    .warn(format!("Failed to recover autosave {content_key}: {e}")),
            }
        }
        if recovered > 0 {
            self.host.log.warn(format!(
                "The last session exited abnormally; recovered {recovered} autosaved documents \
                 (marked unsaved, please review and save them)"
            ));
        }
        removed
    }

    // ---- Frame stats (phase 5: diagnostics panel) ----

    /// Called by the GUI frontend every frame.
    pub fn record_frame(&mut self, dt_ms: f32) {
        self.host.record_frame(dt_ms);
    }

    /// Pump the task event channel. Returns whether any event was taken (task state/log/
    /// invocation history changed, so the frontend needs a redraw).
    fn pump_task_events(&mut self) -> bool {
        let rx = self.host.task_events();
        let events: Vec<TaskEvent> = {
            let guard = rx.lock().unwrap_or_else(|p| p.into_inner());
            std::iter::from_fn(|| guard.try_recv().ok()).collect()
        };
        let any = !events.is_empty();
        for ev in events {
            self.host.tasks.apply_event(&ev);
            match ev {
                TaskEvent::Progress { .. } => {}
                TaskEvent::Log { message, .. } => {
                    self.host.log.info(message);
                }
                TaskEvent::Finished { outcome, id } => {
                    // Advance the matching record in the invocation history (unified invocation
                    // results, phase 2)
                    let (status, note) = match &outcome {
                        api::TaskOutcome::Succeeded { note, commit } => (
                            InvocationStatus::Succeeded,
                            commit.as_ref().map(|c| c.label.clone()).or_else(|| note.clone()),
                        ),
                        api::TaskOutcome::Failed { error } => {
                            (InvocationStatus::Failed, Some(error.clone()))
                        }
                        api::TaskOutcome::Cancelled => (InvocationStatus::Cancelled, None),
                    };
                    if let Some(r) = self
                        .invocations
                        .iter_mut()
                        .rev()
                        .find(|r| r.task_id == Some(id))
                    {
                        r.status = status;
                        r.note = note;
                    }
                    match outcome {
                        api::TaskOutcome::Succeeded { note, commit } => {
                            if let Some(commit) = commit {
                                // Background task results commit at a transaction boundary:
                                // document revision check (design.md §10.5)
                                let label = commit.label.clone();
                                match self.host.docs.apply_commit(commit) {
                                    Ok(_) => self
                                        .host
                                        .log
                                        .info(format!("Background task committed \"{label}\"")),
                                    Err(e) => self.host.log.warn(e),
                                }
                            }
                            self.host.log.info(format!(
                                "Task finished{}",
                                note.map(|n| format!(": {n}")).unwrap_or_default()
                            ));
                        }
                        api::TaskOutcome::Failed { error } => {
                            self.host.log.error(format!("Task failed: {error}"));
                        }
                        api::TaskOutcome::Cancelled => {
                            self.host.log.info("Task cancelled");
                        }
                    }
                }
            }
        }
        any
    }

    // ---- Command execution ----

    /// Register/update an invocation record.
    fn track(&mut self, record: InvocationRecord) {
        self.invocations.push_back(record);
        while self.invocations.len() > INVOCATION_HISTORY {
            self.invocations.pop_front();
        }
    }

    fn note_invocation(&mut self, seq: u64, status: InvocationStatus, note: Option<String>) {
        if let Some(r) = self.invocations.iter_mut().find(|r| r.seq == seq) {
            r.status = status;
            r.note = note;
        }
    }

    /// The unified command entry point (design.md §10.6). Also records the queryable
    /// invocation history.
    pub fn execute_command(&mut self, id: &str, args: &CommandArgs) -> CommandResult {
        // Record the invocation (before running it; async/background stay Running until the
        // task's terminal event advances them)
        self.invocation_seq += 1;
        let seq = self.invocation_seq;
        let execution = self.registry.command(id).map(|d| d.execution());
        self.track(InvocationRecord {
            seq,
            command: id.to_string(),
            execution,
            status: InvocationStatus::Running,
            task_id: None,
            note: None,
        });

        if self.dispatch_depth > 16 {
            let msg = "Commands nested too deeply (possible self-recursion)".to_string();
            self.note_invocation(seq, InvocationStatus::Failed, Some(msg.clone()));
            self.host.log.error(msg.clone());
            return CommandResult::failed(msg);
        }
        // Account commands run on the host directly (they manage the
        // background login thread).
        #[cfg(feature = "account")]
        {
            match id {
            crate::platform_cmds::ACCOUNT_LOGIN => {
                let result = match self.host.begin_account_login() {
                    Ok(()) => CommandResult::done(),
                    Err(e) => CommandResult::failed(e),
                };
                let status = if result.is_ok() {
                    InvocationStatus::Succeeded
                } else {
                    InvocationStatus::Failed
                };
                self.note_invocation(seq, status, None);
                return result;
            }
            crate::platform_cmds::ACCOUNT_CANCEL_LOGIN => {
                self.host.cancel_account_login();
                self.note_invocation(seq, InvocationStatus::Succeeded, None);
                return CommandResult::done();
            }
            crate::platform_cmds::ACCOUNT_LOGOUT => {
                self.host.account_logout();
                self.account_changed();
                self.note_invocation(seq, InvocationStatus::Succeeded, None);
                return CommandResult::done();
            }
            _ => {}
            }
        }
        let Some(mut def) = self.registry.take_command(id) else {
            let msg = format!("Unregistered command: {id}");
            self.note_invocation(seq, InvocationStatus::Failed, Some(msg.clone()));
            self.host.log.error(msg.clone());
            return CommandResult::failed(msg);
        };
        if let Some(refusal) = def.requires.as_deref().and_then(|f| self.host.refusal(f)) {
            self.registry.put_command(def);
            self.note_invocation(seq, InvocationStatus::Failed, Some(refusal.clone()));
            self.host.log.warn(refusal.clone());
            return CommandResult::failed(refusal);
        }
        let snapshot = self.make_snapshot();
        if let Some(enabled) = &def.enabled {
            if !enabled(&snapshot) {
                self.registry.put_command(def);
                let msg = format!("Command {id} is unavailable in the current context");
                self.note_invocation(seq, InvocationStatus::Failed, Some(msg.clone()));
                self.host.log.warn(msg.clone());
                return CommandResult::failed(msg);
            }
        }
        let result = match &mut def.kind {
            CommandKind::Sync(handler) => {
                self.dispatch_depth += 1;
                let r = handler(&mut CommandCtx::new(&mut *self as &mut dyn api::AppServices), args);
                self.dispatch_depth -= 1;
                r
            }
            CommandKind::Async(starter) => {
                self.dispatch_depth += 1;
                let started = starter(&mut CommandCtx::new(&mut *self as &mut dyn api::AppServices));
                self.dispatch_depth -= 1;
                match started {
                    Ok(spec) => {
                        // A task session (progress/cancellation) + the shared executor drives
                        // the future
                        let session =
                            self.host
                                .tasks
                                .begin(&spec.title, spec.cancellable, api::TaskKind::Async);
                        let job = (spec.job)(api::TaskCtx::new(
                            session.handle.clone(),
                            spec.input,
                        ));
                        let tx = self.host.tasks.event_sender();
                        let task_id = session.id;
                        self.executor.spawn_detached(async move {
                            let outcome = match job.await {
                                Ok(commit) => api::TaskOutcome::Succeeded {
                                    note: None,
                                    commit,
                                },
                                Err(api::TaskFailure::Cancelled) => api::TaskOutcome::Cancelled,
                                Err(api::TaskFailure::Error(e)) => {
                                    api::TaskOutcome::Failed { error: e }
                                }
                            };
                            let _ = tx.send(api::TaskEvent::Finished { id: task_id, outcome });
                        });
                        if let Some(r) = self.invocations.iter_mut().find(|r| r.seq == seq) {
                            r.task_id = Some(task_id);
                        }
                        self.host.log.info(format!(
                            "Submitted async task #{} \"{}\"",
                            task_id.0, spec.title
                        ));
                        CommandResult::done_with(format!("Async task #{}", task_id.0))
                    }
                    Err(e) => CommandResult::failed(e),
                }
            }
            CommandKind::Background(starter) => {
                self.dispatch_depth += 1;
                let started = starter(&mut CommandCtx::new(&mut *self as &mut dyn api::AppServices));
                self.dispatch_depth -= 1;
                match started {
                    Ok(spec) => {
                        let title = spec.title.clone();
                        let task_id = self.host.tasks.spawn(spec);
                        if let Some(r) = self.invocations.iter_mut().find(|r| r.seq == seq) {
                            r.task_id = Some(task_id);
                        }
                        self.host.log.info(format!(
                            "Submitted background task #{} \"{title}\"",
                            task_id.0
                        ));
                        CommandResult::done_with(format!("Background task #{}", task_id.0))
                    }
                    Err(e) => CommandResult::failed(e),
                }
            }
        };
        self.registry.put_command(def);
        // Sync commands reach their final state at once; async/background commands advance on
        // the task's finished event
        match (&result, &execution) {
            (CommandResult::Done { note }, Some(CommandExecution::Sync)) => {
                self.note_invocation(seq, InvocationStatus::Succeeded, note.clone());
            }
            (CommandResult::Failed { error }, Some(CommandExecution::Sync)) => {
                self.note_invocation(seq, InvocationStatus::Failed, Some(error.clone()));
            }
            (CommandResult::Failed { error }, _) => {
                // A failed async/background submission (the starter returned Err) is final
                // right away
                self.note_invocation(seq, InvocationStatus::Failed, Some(error.clone()));
            }
            _ => {}
        }
        if let CommandResult::Failed { error } = &result {
            self.host.log.error(format!("Command {id} failed: {error}"));
        }
        result
    }

    fn make_snapshot(&self) -> CtxSnapshot {
        let active_doc_id = self
            .host
            .ws
            .active_tab()
            .and_then(|t| t.document)
            .or(self.host.docs.active_id());
        let active_document = active_doc_id.and_then(|id| {
            self.host.docs.get(id).map(|d| DocSummary {
                id: d.id,
                title: d.title.clone(),
                dirty: d.dirty,
                revision: d.revision,
                // A collaboration session owns undo/redo while it lives on
                // this document; otherwise the platform's own history.
                can_undo: self.host.can_undo_document(id),
                can_redo: self.host.can_redo_document(id),
            })
        });
        let active_view_type = self.host.ws.active_tab().map(|t| t.type_id.0.clone());
        CtxSnapshot {
            active_document,
            active_view_type,
            work_mode: self.host.ws.work_mode.clone(),
        }
    }

    // ---- Layout persistence (design.md §6.5) ----

    /// Build the layout JSON: the workspace model plus each tab's document
    /// file, so a restart can reopen the tab.
    fn layout_json(
        &mut self,
        ui: serde_json::Value,
        dock: Option<serde_json::Value>,
    ) -> Result<String, String> {
        let mut file = self.host.ws.save_layout();
        for (saved, tab) in file.tabs.iter_mut().zip(self.host.ws.tabs.iter()) {
            saved.document = tab
                .document
                .and_then(|id| self.host.docs.get(id))
                .map(api::workspace::SavedDocument::from_document)
                .or_else(|| tab.restore.clone());
        }
        file.ui = Some(ui);
        file.dock = dock;
        serde_json::to_string_pretty(&file).map_err(|e| e.to_string())
    }

    /// Save the layout; `ui` is the GUI frontend's private physical layout data, `dock` the
    /// dock area's physical layout (the frontend's serialized `DockArea::dump`). Returns
    /// whether it was written: a layout equal to the last one loaded or saved is not rewritten
    /// (the web calls this periodically).
    pub fn save_layout(
        &mut self,
        ui: serde_json::Value,
        dock: Option<serde_json::Value>,
    ) -> Result<bool, String> {
        let json = self.layout_json(ui, dock)?;
        // Keep a per-project layout alongside the global one: the project
        // layout is what a restart of that project restores.
        let scope = self
            .project_scope
            .as_ref()
            .and_then(|scope| self.host.docs.active().and_then(|doc| scope(doc)));
        if let Some(scope) = scope.as_deref() {
            let _ = self.state.write("ui/last_project", scope.as_bytes());
            let _ = self
                .state
                .write(&format!("projects/{scope}/layout.json"), json.as_bytes());
        }
        if self.saved_layout.as_deref() == Some(json.as_str()) {
            return Ok(false);
        }
        let written = self.state.write(&self.layout_key, json.as_bytes());
        // Remembered even when the write failed: a failing store is retried
        // when the layout changes, not on every call.
        self.saved_layout = Some(json);
        written.map(|()| true)
    }

    /// Try to load the layout: apply the core part (panels/tabs/mode) and return the frontend's
    /// private part for the adapter to restore. Unregistered panels/views are skipped with a
    /// diagnostic (acceptance #9).
    pub fn load_layout(&mut self) -> Option<RestoredLayout> {
        // The last opened project's layout wins; the global one is the
        // fallback (first launch, or a product without project scopes).
        let last_project = self
            .state
            .read("ui/last_project")
            .and_then(|bytes| String::from_utf8(bytes).ok());
        let project_text = last_project.as_deref().and_then(|scope| {
            self.state
                .read(&format!("projects/{scope}/layout.json"))
                .and_then(|bytes| String::from_utf8(bytes).ok())
        });
        self.active_project_scope = if project_text.is_some() {
            last_project
        } else {
            None
        };
        let text = project_text.or_else(|| {
            self.state
                .read(&self.layout_key)
                .and_then(|bytes| String::from_utf8(bytes).ok())
        })?;
        let file: api::LayoutFile = match serde_json::from_str(&text) {
            Ok(f) => f,
            Err(e) => {
                self.host
                    .log
                    .warn(format!("Failed to parse the layout file; using the default: {e}"));
                return None;
            }
        };
        if file.version > api::LAYOUT_VERSION {
            self.host.log.warn(format!(
                "The layout was saved in a newer format ({}); using the default",
                file.version
            ));
            return None;
        }
        let skipped = self.host.ws.apply_layout(&file);
        self.withdraw_refused();
        for msg in skipped {
            self.host.log.warn(msg);
        }
        self.saved_layout = Some(text);
        self.snapshot = self.make_snapshot();
        self.host.log.info("Restored the last workspace layout");
        Some(RestoredLayout {
            ui: file.ui,
            dock: file.dock,
        })
    }

    /// Switch the UI state to `scope`: save the outgoing project's layout,
    /// then apply the incoming project's saved layout and reopen its
    /// documents. A project with no saved layout keeps the current tabs.
    ///
    /// With dirty documents and `force == false`, the switch waits for the
    /// `ProjectSwitch` dialog instead of silently discarding the tab layout.
    fn switch_project_layout(&mut self, scope: &str, force: bool) {
        let dirty: Vec<String> = self
            .host
            .docs
            .docs()
            .filter(|doc| doc.dirty)
            .map(|doc| doc.title.clone())
            .collect();
        if !dirty.is_empty() && !force {
            self.host.ws.pending_project_scope = Some(scope.to_string());
            self.host.ws.dialog = Some(api::PlatformDialog::ProjectSwitch);
            self.host.log.warn(format!(
                "Unsaved documents ({}); asking before switching project layout",
                dirty.join(", ")
            ));
            return;
        }
        self.host.ws.pending_project_scope = None;
        self.host.ws.dialog = None;
        if let Some(previous) = self.active_project_scope.clone() {
            if let Ok(json) = self.layout_json(serde_json::Value::Null, None) {
                let _ = self
                    .state
                    .write(&format!("projects/{previous}/layout.json"), json.as_bytes());
            }
        }
        let key = format!("projects/{scope}/layout.json");
        let Some(bytes) = self.state.read(&key) else {
            self.active_project_scope = Some(scope.to_string());
            let _ = self.state.write("ui/last_project", scope.as_bytes());
            self.host.log.info(
                "No saved layout for this project; keeping the current tabs",
            );
            return;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            self.host
                .log
                .warn("The project layout is not valid UTF-8; keeping the current tabs");
            return;
        };
        let file: api::LayoutFile = match serde_json::from_str(&text) {
            Ok(file) => file,
            Err(error) => {
                self.host.log.warn(format!(
                    "Could not parse the project layout; keeping the current tabs: {error}"
                ));
                return;
            }
        };
        if file.version > api::LAYOUT_VERSION {
            self.host.log.warn(format!(
                "The project layout is from a newer format ({}); keeping the current tabs",
                file.version
            ));
            return;
        }
        let skipped = self.host.ws.apply_layout(&file);
        self.saved_layout = Some(text);
        self.active_project_scope = Some(scope.to_string());
        let _ = self.state.write("ui/last_project", scope.as_bytes());
        self.restore_layout_documents();
        self.snapshot = self.make_snapshot();
        self.host
            .log
            .info(format!("Switched to project UI state `{scope}`"));
        for msg in skipped {
            self.host.log.warn(msg);
        }
    }

    /// Continue a project switch the user approved while documents are dirty.
    pub fn continue_project_switch(&mut self) -> Result<(), String> {
        let scope = self
            .host
            .ws
            .pending_project_scope
            .take()
            .ok_or("No pending project switch")?;
        self.switch_project_layout(&scope, true);
        Ok(())
    }

    /// Cancel a pending project switch and keep the current workspace.
    pub fn cancel_project_switch(&mut self) {
        self.host.ws.pending_project_scope = None;
        if self.host.ws.dialog == Some(api::PlatformDialog::ProjectSwitch) {
            self.host.ws.dialog = None;
        }
    }

    /// Reopen the documents of tabs a restored layout marked as pending. Each
    /// read runs off the UI thread; the opened document is bound back to its
    /// tab. A tab whose file cannot be read is closed (it would otherwise show
    /// the active document under a stale title).
    pub fn restore_layout_documents(&mut self) {
        let pending: Vec<(api::TabInstanceId, api::workspace::SavedDocument)> = self
            .host
            .ws
            .tabs
            .iter()
            .filter_map(|tab| tab.restore.clone().map(|document| (tab.instance_id, document)))
            .collect();
        for (instance_id, saved) in pending {
            // An autosaved document with the same stable identity wins over
            // the file on disk: its edits have not been written yet.
            let recovered = saved.stable_id.as_ref().and_then(|stable_id| {
                self.host
                    .docs
                    .docs()
                    .find(|doc| doc.stable_id.as_deref() == Some(stable_id.as_str()))
                    .map(|doc| doc.id)
            });
            if let Some(doc_id) = recovered {
                bind_restored_tab(self, instance_id, doc_id);
                continue;
            }
            let location = saved.location();
            // The file may already be open (for example after a project
            // switch); reuse it instead of reading a second copy.
            let by_location = location.as_ref().and_then(|location| {
                self.host
                    .docs
                    .docs()
                    .find(|doc| {
                        doc.location
                            .as_ref()
                            .is_some_and(|open| open.same_file(location))
                    })
                    .map(|doc| doc.id)
            });
            if let Some(doc_id) = by_location {
                bind_restored_tab(self, instance_id, doc_id);
                continue;
            }
            let Some(location) = location else {
                close_restored_tab(self, instance_id);
                continue;
            };
            let target = location.clone();
            api::CommandCtx::new(self).read_file(location, Box::new(move |app, bytes| {
                restore_document_into_tab(app, instance_id, target, bytes);
            }));
        }
    }
}

fn restore_document_into_tab(
    app: &mut dyn api::AppServices,
    instance_id: api::TabInstanceId,
    location: api::Location,
    bytes: Result<Vec<u8>, String>,
) {
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(error) => {
            app.host()
                .log
                .warn(format!("Could not reopen {location}: {error}"));
            close_restored_tab(app, instance_id);
            return;
        }
    };
    let type_id = match app.host().docs.type_for(location.file_name()) {
        Ok(type_id) => type_id,
        Err(error) => {
            app.host()
                .log
                .warn(format!("Could not reopen {location}: {error}"));
            close_restored_tab(app, instance_id);
            return;
        }
    };
    let title = api::storage::split_file_name(location.file_name()).0.to_string();
    let opened = app
        .host()
        .docs
        .open_bytes(&type_id, &title, Some(location.clone()), &bytes);
    match opened {
        Ok(doc_id) => bind_restored_tab(app, instance_id, doc_id),
        Err(error) => {
            app.host()
                .log
                .warn(format!("Could not reopen {location}: {error}"));
            close_restored_tab(app, instance_id);
        }
    }
}

fn bind_restored_tab(
    app: &mut dyn api::AppServices,
    instance_id: api::TabInstanceId,
    doc_id: api::DocumentId,
) {
    let was_active = app.host().ws.active_tab().map(|t| t.instance_id) == Some(instance_id);
    let doc_title = app.host().docs.get(doc_id).map(|doc| doc.title.clone());
    if let Some(tab) = app
        .host()
        .ws
        .tabs
        .iter_mut()
        .find(|tab| tab.instance_id == instance_id)
    {
        tab.document = Some(doc_id);
        tab.restore = None;
        if let Some(title) = doc_title {
            tab.title = title;
        }
    }
    if was_active {
        app.host().docs.set_active(Some(doc_id));
    }
}

fn close_restored_tab(app: &mut dyn api::AppServices, instance_id: api::TabInstanceId) {
    let index = app
        .host()
        .ws
        .tabs
        .iter()
        .position(|tab| tab.instance_id == instance_id);
    if let Some(index) = index {
        app.host().ws.close_tab(index);
    }
}

/// The frontend's private layout part restored by [`AppRuntime::load_layout`].
pub struct RestoredLayout {
    /// The GUI frontend's private physical layout (a legacy field; the frontend interprets it).
    pub ui: Option<serde_json::Value>,
    /// The dock area's physical layout (the gpui frontend hands it to `DockArea::load`).
    pub dock: Option<serde_json::Value>,
}

impl api::AppServices for AppRuntime {
    fn host(&mut self) -> &mut ServiceHost {
        &mut self.host
    }

    fn snapshot(&self) -> CtxSnapshot {
        self.snapshot.clone()
    }

    fn dispatch(&mut self, command: &str, args: &CommandArgs) -> CommandResult {
        self.execute_command(command, args)
    }

    fn open_view(&mut self, view_type: &str, bind_document: bool) -> Result<(), String> {
        let doc = if bind_document {
            self.host.docs.active_id()
        } else {
            None
        };
        let type_id = ViewTypeId::new(view_type);
        if let Some(refusal) = self.view_refusal(&type_id) {
            return Err(refusal);
        }
        self.host.ws.open_view(&type_id, doc, None)?;
        self.snapshot = self.make_snapshot();
        Ok(())
    }

    fn continue_project_switch(&mut self) -> Result<(), String> {
        AppRuntime::continue_project_switch(self)
    }

    fn close_active_view(&mut self) -> Result<(), String> {
        let index = self.host.ws.active_tab;
        match self.host.ws.close_tab(index) {
            Some(_) => {
                self.host.log.info(format!("Closed center tab #{}", index + 1));
                self.snapshot = self.make_snapshot();
                Ok(())
            }
            None => Err("No center tab to close".to_string()),
        }
    }

    fn next_tab(&mut self) -> Result<(), String> {
        let count = self.host.ws.tabs.len();
        if count == 0 {
            return Err("No center tab".to_string());
        }
        let next = (self.host.ws.active_tab + 1) % count;
        self.host.ws.activate_tab(next);
        self.snapshot = self.make_snapshot();
        Ok(())
    }

    fn prev_tab(&mut self) -> Result<(), String> {
        let count = self.host.ws.tabs.len();
        if count == 0 {
            return Err("No center tab".to_string());
        }
        let prev = (self.host.ws.active_tab + count - 1) % count;
        self.host.ws.activate_tab(prev);
        self.snapshot = self.make_snapshot();
        Ok(())
    }

    fn rename_active_tab(&mut self, title: &str) -> Result<(), String> {
        let title = title.trim();
        if title.is_empty() {
            return Err("Tab title must not be empty".to_string());
        }
        let Some(slot) = self.host.ws.active_tab_mut() else {
            return Err("No center tab".to_string());
        };
        slot.title = title.to_string();
        self.snapshot = self.make_snapshot();
        Ok(())
    }

    fn close_other_tabs(&mut self) -> Result<usize, String> {
        let active = self.host.ws.active_tab;
        if self.host.ws.tabs.is_empty() {
            return Err("No center tab".to_string());
        }
        let keep = self.host.ws.tabs[active].instance_id;
        let mut closed = 0;
        while self.host.ws.tabs.len() > 1 {
            let index = self
                .host
                .ws
                .tabs
                .iter()
                .position(|tab| tab.instance_id != keep)
                .expect("a non-active tab remains");
            self.host.ws.close_tab(index);
            closed += 1;
        }
        self.snapshot = self.make_snapshot();
        Ok(closed)
    }

    fn close_all_tabs(&mut self) -> Result<usize, String> {
        let closed = self.host.ws.tabs.len();
        if closed == 0 {
            return Err("No center tab".to_string());
        }
        while !self.host.ws.tabs.is_empty() {
            self.host.ws.close_tab(0);
        }
        self.snapshot = self.make_snapshot();
        Ok(closed)
    }

    fn set_work_mode(&mut self, mode: &str) -> Result<(), String> {
        self.host.ws.set_work_mode(mode.to_string());
        self.host.log.info(format!("Switched work mode → {mode}"));
        self.snapshot = self.make_snapshot();
        Ok(())
    }

    fn toggle_panel(&mut self, panel_id: &str) -> Result<(), String> {
        let id = PanelId::new(panel_id);
        let showing = self.host.ws.panels.iter().any(|p| p.id == id && !p.visible);
        if let Some(refusal) = self.panel_refusal(&id).filter(|_| showing) {
            return Err(refusal);
        }
        let now_visible = self.host.ws.toggle_panel(&id)?;
        self.host.log.info(format!(
            "Panel `{panel_id}` {}",
            if now_visible { "shown" } else { "hidden" }
        ));
        Ok(())
    }

    fn disable_plugin(&mut self, plugin_id: &str) -> Result<Vec<String>, String> {
        self.disable_plugin(plugin_id)
    }

    fn autosave_now(&mut self) -> Result<usize, String> {
        self.autosave_now()
    }

    fn diagnostics_report(&self) -> String {
        crate::diagnostics::report(self)
    }

    fn request_file_dialog(
        &mut self,
        extensions: Vec<String>,
        default_name: Option<String>,
        action: Box<dyn FnOnce(&mut dyn api::AppServices, Option<api::Location>)>,
    ) {
        self.request_dialog(FileDialogRequest {
            extensions,
            default_name,
            action,
        });
    }

    fn finish_file_dialog(&mut self, picked: Option<api::Location>) {
        self.host.ws.file_picker = None;
        let Some(request) = self.dialog_in_flight.take() else {
            return;
        };
        if let Some(location) = &picked {
            crate::platform_cmds::remember_folder(&mut self.host.settings, location);
        } else {
            self.host.log.info("Cancelled");
        }
        (request.action)(self, picked);
    }

    fn spawn_io(&mut self, io: api::IoTask) {
        let done = self.io_done_tx.clone();
        self.io_pending += 1;
        self.executor.spawn_detached(async move {
            let _ = done.send(io.await);
        });
    }

    fn refresh_entitlements(&mut self) {
        self.schedule_entitlement_check(RefreshSchedule::asked_by_user);
    }

    fn finish_entitlements_refresh(&mut self, result: Result<(), String>) {
        let changed = self.entitlements_changed();
        let Some(state) = &mut self.entitlements else {
            return;
        };
        let again = state.schedule.finished();
        let report = state.schedule.take_report();
        let session = state.session.clone();
        if !again {
            session.settle();
        }
        match result {
            Err(e) if report => self.host.log.warn(format!("Could not refresh the license: {e}")),
            Err(e) => log::warn!("Could not refresh the license: {e}"),
            Ok(()) if report && !changed => self.host.log.info("The license is up to date"),
            Ok(()) => {}
        }
        if again {
            self.start_entitlement_check(session);
        }
    }

    fn open_purchase_page(&mut self, url: &str) {
        self.host.ws.url_to_open = Some(url.to_string());
        if let Some(state) = &mut self.entitlements {
            state.schedule.purchase_page_opened();
        }
    }
}

impl AppRuntime {
    /// Disable a plugin at runtime (phase 5, §16.2/§18): removes all its contributions —
    /// commands, view types, panels, document types, ribbon groups and tabs — and updates the
    /// plugin registry mirror. Irreversible (restart the app to reload it).
    pub fn disable_plugin(&mut self, plugin_id: &str) -> Result<Vec<String>, String> {
        if !self.registry.plugins_loaded.iter().any(|x| x == plugin_id) {
            return Err(format!("Plugin not loaded: {plugin_id}"));
        }
        let removed = self.registry.remove_from_source(plugin_id);
        self.host.ws.remove_commands(&removed, plugin_id);
        self.host.ws.remove_from_source(plugin_id);
        self.registry.plugins_loaded.retain(|x| x != plugin_id);
        self.registry.plugins_disabled.push(plugin_id.to_string());
        if let Some(entry) = self
            .host
            .plugins
            .iter_mut()
            .find(|p| p.id == plugin_id && p.state == "Loaded")
        {
            entry.state = "Disabled";
            entry.detail = Some("Disabled at runtime".to_string());
        }
        self.host.log.warn(format!(
            "Plugin {plugin_id} disabled, {} commands removed",
            removed.len()
        ));
        Ok(removed)
    }
}

impl Drop for AppRuntime {
    fn drop(&mut self) {
        // Tell the async executor's worker threads to exit
        self.shutdown.store(true, Ordering::Relaxed);
        // The session's clean-exit marker (phase 5: crash recovery), checked by
        // `restore_session` at the next startup.
        if AUTOSAVE {
            let _ = self.state.write(CLEAN_EXIT, b"ok");
        }
        product_kit::design_lock::release_all();
        let _ = self.host.settings.save();
    }
}

// ---- Product assembly ----

/// A plugin loading stage: called by the builder during assembly, contributes commands/toolbars/
/// services to the registry. Failures are recorded through `Registry::error`/`plugins_rejected`
/// and do not abort assembly.
pub type PluginStage = Box<dyn FnOnce(&mut Registry) + Send>;

/// The product assembler (design.md §13): picks the Workbench modules, the default work mode
/// and the initial layout.
pub struct WorkbenchAppBuilder {
    product_id: String,
    product_name: String,
    /// Product identity and branding (product.toml). When given it overrides
    /// product_id/product_name and feeds the window title, ribbon logo and About dialog.
    profile: Option<api::ProductProfile>,
    workbenches: Vec<Box<dyn Workbench>>,
    plugin_stages: Vec<PluginStage>,
    default_mode: String,
    work_modes: Vec<String>,
    layout_path: Option<PathBuf>,
    /// Product hook: the project scope (a stable key) of a document, for
    /// per-project UI state. None = one global UI state.
    project_scope: Option<ProjectScope>,
    open_on_start: Vec<(String, bool)>,
    create_default_document: bool,
    /// A document file to open at startup (the file-association entry
    /// point); applied after the default document would be created.
    open_file_on_start: Option<PathBuf>,
    /// The default document type ID (named by the product when there are several types).
    default_doc_type: Option<String>,
    smoke_seconds: Option<f32>,
    /// The product's asset source (SVG icons, …); None means platform standard assets only.
    assets: Option<std::sync::Arc<dyn api::AssetSource>>,
    /// The GUI backend label (for the diagnostics panel/logs; the product fills it in per
    /// build).
    backend_label: String,
    /// Extra GPU device requirements the product declares (passed through opaquely; the
    /// frontend interprets the concrete type).
    gpu_requirements: Option<Box<dyn std::any::Any>>,
    /// The ribbon collapse feature switch (ribbon-bar.md §4.5); false by default.
    ribbon_collapse_enabled: bool,
    /// The ribbon tab shown when no saved layout names one (defaults to the
    /// first registered tab when None).
    default_ribbon_tab: Option<String>,
    /// Product-defined ribbon tab display order (stable IDs). Named tabs lead
    /// in this order; remaining tabs follow in registration order. The
    /// platform Home tab stays pinned first.
    ribbon_tab_order: Vec<String>,
    /// The UI theme name ("dark"/"light"); written as the settings default, user settings win.
    theme: String,
    /// The product's module resolver: given the module IDs a plugin declares, returns the
    /// Workbenches to assemble.
    ///
    /// A plugin is a runtime unit — it enables modules the product already compiled rather than
    /// carrying code. The product supplies this `module ID -> Workbench` table, and the
    /// platform calls it after loading plugins.
    module_loader: Option<ModuleLoader>,
    /// What decides gated features; None = everything is allowed.
    entitlements: Option<Arc<dyn api::Entitlements>>,
    /// The product's Worker host for plugin background tasks (wasm32).
    worker_task_host: Option<Arc<dyn api::WorkerTaskHost>>,
    /// Injected account capability (Phase 3); None = no login surface. Only in
    /// builds with the `account` feature.
    #[cfg(feature = "account")]
    account: Option<Arc<dyn api::AccountService>>,
    /// Where crash reports go if the user agrees; None = they stay local.
    crash_reporter: Option<Arc<dyn api::CrashReporter>>,
    /// Where user files live: the local file system on the desktop, plus
    /// whatever the product adds.
    storage: api::Storage,
}

/// The product's module resolver: given a plugin ID and the module IDs it assembles this time,
/// returns the Workbenches.
///
/// Called once per plugin, so the platform can stamp all of that plugin's contributions with
/// their source through [`api::Registry::with_source`], and disabling it at runtime removes
/// exactly those.
pub type ModuleLoader = Box<dyn Fn(&str, &[String]) -> Vec<Box<dyn Workbench>> + Send>;

impl WorkbenchAppBuilder {
    pub fn new(product_id: impl Into<String>, product_name: impl Into<String>) -> Self {
        // Where user files live by default: the local file system on the
        // desktop, the browser's private file system (OPFS) on the web.
        let mut storage = api::Storage::default();
        #[cfg(not(target_arch = "wasm32"))]
        storage.register(api::storage::LOCAL, Arc::new(crate::local_files::LocalFiles));
        #[cfg(target_arch = "wasm32")]
        storage.register(product_kit::opfs::ID, Arc::new(product_kit::opfs::Opfs));
        Self {
            product_id: product_id.into(),
            product_name: product_name.into(),
            profile: None,
            workbenches: Vec::new(),
            plugin_stages: Vec::new(),
            default_mode: "General".to_string(),
            work_modes: vec!["General".to_string()],
            layout_path: None,
            project_scope: None,
            open_on_start: Vec::new(),
            create_default_document: false,
            open_file_on_start: None,
            default_doc_type: None,
            smoke_seconds: None,
            assets: None,
            backend_label: "unknown".to_string(),
            gpu_requirements: None,
            ribbon_collapse_enabled: false,
            default_ribbon_tab: None,
            ribbon_tab_order: Vec::new(),
            theme: "dark".to_string(),
            module_loader: None,
            worker_task_host: None,
            #[cfg(feature = "account")]
            account: None,
            entitlements: None,
            crash_reporter: None,
            storage,
        }
    }

    /// Add a place user files can live (a cloud store, …), under `id`:
    /// documents there have [`api::Location`]s with that provider, and the
    /// open/save dialogs offer it in the in-app picker. Built in: the local
    /// file system on the desktop ([`api::storage::LOCAL`], with the OS
    /// dialogs) and the browser's private file system on the web (`opfs`);
    /// registering either id replaces it.
    pub fn with_storage(
        mut self,
        id: impl Into<String>,
        provider: Arc<dyn api::StorageProvider>,
    ) -> Self {
        self.storage.register(id, provider);
        self
    }

    /// Set the product's module resolver (it assembles the Workbench modules plugins enable).
    pub fn with_module_loader(mut self, loader: ModuleLoader) -> Self {
        self.module_loader = Some(loader);
        self
    }

    /// Install the Worker host used by [`api::TaskManager::spawn_plugin`] on
    /// wasm32 (a Web Worker / remote engine). Without it, Worker plugin tasks
    /// fail with a structured task error.
    pub fn with_worker_task_host(mut self, host: Arc<dyn api::WorkerTaskHost>) -> Self {
        self.worker_task_host = Some(host);
        self
    }

    /// Set the product identity and branding (the loaded `product.toml`, see
    /// [`crate::product`]). The profile's id/name override the matching
    /// [`WorkbenchAppBuilder::new`] arguments.
    pub fn with_profile(mut self, profile: api::ProductProfile) -> Self {
        self.product_id = profile.id.clone();
        self.product_name = profile.name.clone();
        self.profile = Some(profile);
        self
    }

    /// Inject the account capability (Phase 3). None (the default) hides the
    /// login surface; the reference implementation is
    /// [`crate::account::DeviceFlowClient`] and `auth_code::AuthCodeClient`.
    #[cfg(feature = "account")]
    pub fn with_account(mut self, service: Arc<dyn api::AccountService>) -> Self {
        self.account = Some(service);
        self
    }

    /// Inject what decides which features the user may use. Features are names the product
    /// chooses, applied through [`api::CommandDef::requires`] and a plugin manifest's
    /// `requires`. Without this, everything is allowed.
    pub fn with_entitlements(mut self, entitlements: Arc<dyn api::Entitlements>) -> Self {
        self.entitlements = Some(entitlements);
        self
    }

    /// Inject where crash reports go. They are sent only once the user turns on the setting
    /// this adds; by default they never leave the machine.
    pub fn with_crash_reporter(mut self, reporter: Arc<dyn api::CrashReporter>) -> Self {
        self.crash_reporter = Some(reporter);
        self
    }

    /// Set the product's asset source (SVG icons and other static assets). Lookup order:
    /// product source → platform standard source ([`crate::assets::standard_assets`]); the
    /// product can override a standard icon by using the same path.
    pub fn with_assets(
        mut self,
        source: impl api::AssetSource + 'static,
    ) -> Self {
        self.assets = Some(std::sync::Arc::new(source));
        self
    }

    /// The effective asset source: the product source first, the platform standard source as
    /// the fallback.
    pub fn asset_source(&self) -> std::sync::Arc<dyn api::AssetSource> {
        let mut sources: Vec<std::sync::Arc<dyn api::AssetSource>> = Vec::new();
        if let Some(a) = &self.assets {
            sources.push(a.clone());
        }
        sources.push(std::sync::Arc::new(*crate::assets::standard_assets()));
        std::sync::Arc::new(api::ChainedAssets::new(sources))
    }

    /// Declare extra GPU device requirements the product needs (features / limits), in place
    /// before the frontend creates the device. The GUI frontend interprets the type
    /// (workbench-ui expects `workbench_ui::gpu_view::GpuRequirements`); this layer only passes
    /// a `Box<dyn Any>` through (the GUI-independent contract stays). Typical use: the
    /// product's own renderer needs limits above the platform baseline (such as the compute
    /// shader storage buffer count).
    pub fn with_gpu_requirements(mut self, requirements: Box<dyn std::any::Any>) -> Self {
        self.gpu_requirements = Some(requirements);
        self
    }

    /// Take the GPU device requirements (consumed by an assembly step before `build()`).
    pub fn take_gpu_requirements(&mut self) -> Option<Box<dyn std::any::Any>> {
        self.gpu_requirements.take()
    }

    /// Label the GUI backend (for the diagnostics panel/automated queries).
    pub fn with_backend_label(mut self, label: impl Into<String>) -> Self {
        self.backend_label = label.into();
        self
    }

    /// Enable the ribbon collapse feature (ribbon-bar.md §4.5): the toggle
    /// button, Tab double-click and Ctrl+F1 become active.
    pub fn ribbon_collapse_enabled(mut self, on: bool) -> Self {
        self.ribbon_collapse_enabled = on;
        self
    }

    /// The UI theme (`"dark"` / `"light"`). Used as the default of the `ui.theme` setting —
    /// the user's saved setting wins.
    pub fn with_theme(mut self, name: impl Into<String>) -> Self {
        self.theme = name.into();
        self
    }

    pub fn with_workbench(mut self, wb: impl Workbench) -> Self {
        self.workbenches.push(Box::new(wb));
        self
    }

    /// Append a plugin loading stage (such as `workbench_rhai::plugin_stage(dirs)`).
    pub fn with_plugin_stage(mut self, stage: PluginStage) -> Self {
        self.plugin_stages.push(stage);
        self
    }

    /// The work modes and the default mode.
    pub fn with_modes(mut self, modes: &[&str], default: &str) -> Self {
        self.work_modes = modes.iter().map(|s| s.to_string()).collect();
        self.default_mode = default.to_string();
        self
    }

    /// The layout file. On the desktop its directory holds the rest of the
    /// app's state too (settings, autosaves); the default is the product's
    /// config directory. The web keeps state in localStorage and uses only
    /// the file name.
    pub fn with_layout_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.layout_path = Some(path.into());
        self
    }

    /// Supply the product's project-scope hook: given an open document,
    /// returns a stable project key (None = no project). The platform then
    /// keeps a separate UI state (`projects/<key>/layout.json`) per project.
    pub fn with_project_scope(
        mut self,
        scope: impl Fn(&api::Document) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.project_scope = Some(Arc::new(scope));
        self
    }

    /// A center view opened at startup (view type ID, whether it binds the document).
    pub fn open_on_start(mut self, view_type: &str, bind_document: bool) -> Self {
        self.open_on_start.push((view_type.to_string(), bind_document));
        self
    }

    /// Create a default document at startup (of the first registered document type).
    pub fn create_default_document(mut self, on: bool) -> Self {
        self.create_default_document = on;
        self
    }

    /// Open this document file at startup (the file-association entry
    /// point). It is read in the background and opens on an early frame
    /// tick, after the default document, so a launch with both ends up with
    /// the launched file active. A read failure is logged, not fatal.
    pub fn with_open_file_on_start(mut self, path: PathBuf) -> Self {
        self.open_file_on_start = Some(path);
        self
    }

    /// Name the ribbon tab shown on a fresh workspace (before any saved
    /// layout overrides it). Ignored when no tab with that id exists.
    pub fn with_default_ribbon_tab(mut self, tab: impl Into<String>) -> Self {
        self.default_ribbon_tab = Some(tab.into());
        self
    }

    /// Preferred display order for ribbon tabs (stable IDs): named tabs lead
    /// in this order, remaining tabs follow in registration order. The
    /// platform "Home" tab is always pinned first.
    pub fn with_ribbon_tab_order<I, S>(mut self, tabs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.ribbon_tab_order = tabs.into_iter().map(Into::into).collect();
        self
    }

    /// Name the default document type (for products that register several document types).
    ///
    /// Without one, the first registered document type is used.
    pub fn with_default_document_type(mut self, type_id: impl Into<String>) -> Self {
        self.default_doc_type = Some(type_id.into());
        self
    }

    /// Smoke mode: exit automatically `seconds` seconds after the window opens (for automated
    /// verification).
    pub fn smoke(mut self, seconds: f32) -> Self {
        self.smoke_seconds = Some(seconds);
        self
    }

    pub fn smoke_seconds(&self) -> Option<f32> {
        self.smoke_seconds
    }

    /// `Name version (id)`, as the log and crash reports state it.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn product_line(&self) -> String {
        let version = self.profile.as_ref().map_or(api::VERSION, |p| p.display_version());
        format!("{} {version} ({})", self.product_name, self.product_id)
    }

    /// The directory the product's state lives in.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn state_dir(&self) -> PathBuf {
        crate::state::dir(&self.product_id, self.layout_path.as_deref())
    }

    /// The product's state store, as the runtime will open it.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn state_store(&self) -> Arc<dyn api::StateStore> {
        crate::state::open(&self.product_id, self.layout_path.as_deref()).0
    }

    /// Assemble the product. Workbench init failures are caught and isolated (acceptance #19).
    pub fn build(mut self) -> Result<AppRuntime, String> {
        use std::panic::{catch_unwind, AssertUnwindSafe};

        let (tx, rx) = api::task_channel();
        let mut host = ServiceHost::new(tx, rx, self.default_mode.clone());
        if let Some(worker) = self.worker_task_host.clone() {
            host.tasks.install_worker_host(worker);
        }
        host.ws.set_work_modes(self.work_modes.clone(), &self.default_mode);

        let mut registry = Registry::new();
        registry.entitlements = self.entitlements.clone();
        for wb in &self.workbenches {
            registry.workbenches.push(wb.id());
            let result = catch_unwind(AssertUnwindSafe(|| wb.init(&mut registry)));
            if let Err(panic) = result {
                let msg = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_else(|| "unknown panic".to_string());
                registry.error(format!("Workbench `{}` failed to initialize: {msg}", wb.id()));
            }
        }

        // Plugin loading stages (Rhai script plugins, …): the same isolation as Workbenches
        // (acceptance #19)
        for stage in self.plugin_stages {
            let result = catch_unwind(AssertUnwindSafe(|| stage(&mut registry)));
            if let Err(panic) = result {
                let msg = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_else(|| "unknown panic".to_string());
                registry.error(format!("Plugin loading stage failed: {msg}"));
            }
        }

        // Workbench modules enabled by plugins: a plugin declares IDs, and the product's
        // module resolver turns them into real Workbenches. This runs before the platform
        // commands so the "View" group receives the panels these modules register.
        if let Some(loader) = self.module_loader.take() {
            let mut loaded: Vec<String> = Vec::new();
            for (plugin_id, modules) in registry.plugin_modules.clone() {
                let pending: Vec<String> = modules
                    .iter()
                    .filter(|id| !loaded.contains(id))
                    .cloned()
                    .collect();
                if pending.is_empty() {
                    continue;
                }
                loaded.extend(pending.iter().cloned());
                // Stamp every contribution these modules register with the
                // plugin id, so disabling the plugin can remove them.
                let workbenches = loader(&plugin_id, &pending);
                registry.with_source(&plugin_id, |reg| {
                    for wb in workbenches {
                        reg.workbenches.push(wb.id());
                        let result = catch_unwind(AssertUnwindSafe(|| wb.init(reg)));
                        if let Err(panic) = result {
                            let msg = panic
                                .downcast_ref::<String>()
                                .cloned()
                                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                                .unwrap_or_else(|| "unknown panic".to_string());
                            reg.error(format!("Plugin module failed to initialize: {msg}"));
                        }
                    }
                });
            }
        }

        // Platform commands (including each panel's show/hide command and the "View" toolbar
        // group)
        if self.crash_reporter.is_some() {
            registry.register_setting(api::SettingSpec {
                key: crate::diagnostics::SEND_CRASH_REPORTS.into(),
                label: "Send crash reports".into(),
                group: "Diagnostics".into(),
                kind: api::SettingKind::Bool,
                default: serde_json::json!(false),
                scope: api::SettingScope::User,
            });
        }
        platform_cmds::register(&mut registry, self.ribbon_collapse_enabled);

        for def in std::mem::take(&mut registry.doc_types) {
            if let Err(e) = host.docs.register_type(def) {
                host.log.error(e);
            }
        }
        for (type_id, stable_id) in std::mem::take(&mut registry.document_stable_ids) {
            host.docs.register_stable_id(type_id, stable_id);
        }
        for def in std::mem::take(&mut registry.views) {
            if let Err(e) = host.ws.register_view(def) {
                host.log.error(e);
            }
        }
        for def in std::mem::take(&mut registry.panels) {
            let visible = def.visible_by_default;
            if let Err(e) = host.ws.register_panel(def, visible) {
                host.log.error(e);
            }
        }
        // Explicit ribbon tabs register first; legacy toolbar groups land in the default tab
        // "Home"
        for tab in std::mem::take(&mut registry.ribbon) {
            host.ws.add_ribbon_tab(tab);
        }
        for group in std::mem::take(&mut registry.toolbar) {
            host.ws.add_toolbar_group(group);
        }
        host.ws.order_ribbon_tabs(&self.ribbon_tab_order);
        if let Some(tab) = &self.default_ribbon_tab {
            host.ws.set_active_ribbon_tab(tab);
        }
        // The quick access toolbar (a static product set, ribbon-bar.md §4.1)
        host.ws.qat = std::mem::take(&mut registry.qat);
        // The ribbon collapse feature switch (declared by the product through the builder,
        // ribbon-bar.md §4.5)
        host.ws.ribbon_collapse_enabled = self.ribbon_collapse_enabled;
        for (ty, value) in registry.take_services() {
            host.insert_raw(ty, value);
        }
        // Work modes suggested by the Workbenches
        if !registry.work_modes.is_empty() {
            host.ws
                .set_work_modes(registry.work_modes.clone(), &registry.default_mode);
        }
        if let Some(id) = self.default_doc_type.clone() {
            host.ws.default_document_type = Some(id);
        }
        for err in &registry.errors {
            host.log.error(format!("[Assembly] {err}"));
        }
        for note in &registry.notes {
            host.log.info(format!("[Assembly] {note}"));
        }
        for plugin in &registry.plugins_loaded {
            host.log.info(format!("[Plugins] Loaded {plugin}"));
        }
        for (id, reason) in &registry.plugins_rejected {
            host.log.error(format!("[Plugins] Rejected {id}: {reason}"));
        }

        let (state, layout_key) =
            crate::state::open(&self.product_id, self.layout_path.as_deref());
        let (settings, settings_err) = api::load_settings(state.clone(), SETTINGS);
        host.settings = settings;
        if let Some(e) = settings_err {
            host.log.warn(format!("[Settings] {e}"));
        }
        // The UI theme default: declared by the builder, the user's saved setting wins.
        if host.settings.get("ui.theme").is_none() {
            let _ = host
                .settings
                .set("ui.theme", serde_json::Value::String(self.theme.clone()));
        }
        // Brand accent: product.toml's branding.accent seeds ui.accent when
        // the product ships one and the user has not customized it.
        if let Some(accent) = &self.profile.as_ref().and_then(|p| p.accent.as_ref()) {
            if host.settings.get("ui.accent").is_none() {
                let _ = host
                    .settings
                    .set("ui.accent", serde_json::Value::String(accent.to_string()));
            }
        }
        // Setting specs: registry (platform built-ins + plugins) → host, so
        // the settings dialog and `app.settings.set` see one list. Defaults
        // that are not yet stored are seeded (in memory only — a fresh value
        // persists on first write).
        host.setting_specs = std::mem::take(&mut registry.setting_specs);
        for spec in &host.setting_specs {
            if host.settings.get(&spec.key).is_none() {
                let default = spec.effective_default();
                host.settings.seed(&spec.key, default);
            }
        }
        for (locale, key, text) in std::mem::take(&mut registry.locale_entries) {
            host.localizer.add_table(&locale, [(key, text)]);
        }
        // Default locale from product.toml [i18n]; the user's saved choice wins.
        if let Some(locale) = self.profile.as_ref().and_then(|p| p.default_locale.as_ref()) {
            if host.settings.get("ui.locale").is_none() {
                host.settings
                    .seed("ui.locale", serde_json::Value::String(locale.clone()));
            }
        }
        host.stats.backend = self.backend_label.clone();
        // Account capability (Phase 3): injected by the product; commands and
        // the status bar render from host.account + ws.account.
        #[cfg(feature = "account")]
        {
            host.account = self.account;
            // Session restore: a product whose service keeps a cached user
            // (the shared web session) starts signed in, not on the login
            // screen.
            if let Some(user) = host.account.as_ref().and_then(|service| service.current_user()) {
                host.ws.account = api::AccountPhase::LoggedIn(user);
            }
        }
        let session_entitlements = self
            .entitlements
            .clone()
            .map(|product| Arc::new(SessionEntitlements::new(product)));
        host.entitlements =
            session_entitlements.clone().map(|session| session as Arc<dyn api::Entitlements>);
        host.storage = self.storage;

        // The plugin registry mirror (for the diagnostics/management panels).
        for id in &registry.plugins_loaded {
            let requires = registry
                .plugin_requirements
                .iter()
                .find(|(pid, _)| pid == id)
                .map(|(_, feature)| feature.clone());
            host.plugins.push(api::PluginEntry {
                id: id.clone(),
                state: "Loaded",
                detail: None,
                requires,
            });
        }
        for (id, reason) in &registry.plugins_rejected {
            host.plugins.push(api::PluginEntry {
                id: id.clone(),
                state: "Rejected",
                detail: Some(reason.clone()),
                requires: None,
            });
        }

        let shutdown = Arc::new(AtomicBool::new(false));
        let executor = AsyncExecutor::new(2, shutdown.clone());
        let (io_done_tx, io_done_rx) = std::sync::mpsc::channel();

        let mut runtime = AppRuntime {
            registry,
            host,
            product_id: self.product_id.clone(),
            product_name: self.product_name.clone(),
            profile: self
                .profile
                .clone()
                .unwrap_or_else(|| api::ProductProfile {
                    id: self.product_id.clone(),
                    name: self.product_name.clone(),
                    ..Default::default()
                }),
            snapshot: CtxSnapshot::default(),
            state,
            layout_key,
            project_scope: self.project_scope.clone(),
            active_project_scope: None,
            last_active_document: None,
            saved_layout: None,
            autosave_accum: 0.0,
            lock_refresh_accum: 0.0,
            dispatch_depth: 0,
            executor,
            shutdown,
            invocations: VecDeque::new(),
            invocation_seq: 0,
            dialog_in_flight: None,
            io_done_tx,
            io_done_rx,
            io_pending: 0,
            #[cfg(target_arch = "wasm32")]
            web_recovery: None,
            entitlements: None,
            autosaved: HashMap::new(),
        };
        runtime.snapshot = runtime.make_snapshot();

        // Crash recovery: the last session left no clean marker → recover the autosaved
        // documents (phase 5).
        if AUTOSAVE {
            runtime.restore_session();
        }
        runtime.handle_crash_reports(self.crash_reporter.clone());

        if self.create_default_document {
            // The product names its default type when it has more than one;
            // otherwise the only registered type is used.
            let default_type = self
                .default_doc_type
                .as_ref()
                .and_then(|id| {
                    runtime
                        .host
                        .docs
                        .types()
                        .iter()
                        .find(|t| &t.id.0 == id)
                        .map(|t| t.id.clone())
                })
                .or_else(|| runtime.host.docs.types().first().map(|t| t.id.clone()));
            if let Some(t) = default_type {
                let id = runtime
                    .host
                    .docs
                    .create(&t, "Untitled")
                    .map_err(|e| format!("Failed to create the default document: {e}"))?;
                runtime.host.docs.set_active(Some(id));
            }
        }

        // Open a file at startup (the file-association entry point; a failure is only logged,
        // it does not block startup).
        if let Some(path) = self.open_file_on_start.clone() {
            let mut ctx = api::CommandCtx::new(&mut runtime);
            crate::platform_cmds::open_document(&mut ctx, api::Location::local(path));
        }

        // Initial views (when a layout file exists the adapter restores the layout, and no
        // initial views are added on top)
        let has_layout = runtime.state.read(&runtime.layout_key).is_some()
            || runtime
                .state
                .read("ui/last_project")
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .and_then(|scope| runtime.state.read(&format!("projects/{scope}/layout.json")))
                .is_some();
        if !has_layout {
            for (vt, bind) in &self.open_on_start {
                if let Err(e) = api::AppServices::open_view(&mut runtime, vt, *bind) {
                    runtime.host.log.warn(format!("Failed to open initial view {vt}: {e}"));
                }
            }
        }
        if let Some(session) = session_entitlements {
            let ws = &runtime.host.ws;
            let views = ws.view_type_ids().filter_map(|id| ws.view_def(id)?.requires.clone());
            let panels = ws.panels.iter().filter_map(|p| ws.panel_def(&p.id)?.requires.clone());
            let commands = runtime.registry.commands().filter_map(|c| c.requires.clone());
            let mut features: Vec<String> = views.chain(panels).chain(commands).collect();
            features.sort();
            features.dedup();
            let gated = features
                .into_iter()
                .map(|feature| {
                    let allowed = session.allows(&feature);
                    (feature, allowed)
                })
                .collect();
            runtime.entitlements =
                Some(EntitlementState { session, schedule: RefreshSchedule::default(), gated });
            runtime.withdraw_refused();
        }
        Ok(runtime)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime() -> AppRuntime {
        WorkbenchAppBuilder::new("test.dialog", "Dialog test")
            .with_layout_path(std::env::temp_dir().join("workbench-rs-dialog-test/layout.json"))
            .build()
            .expect("assembly failed")
    }

    fn request(action: api::FileDialogAction) -> FileDialogRequest {
        FileDialogRequest {
            extensions: vec!["rcad".to_string()],
            default_name: None,
            action,
        }
    }

    /// The OS dialog's pick comes back as I/O: `frame_tick` runs the action
    /// on the UI thread with it. The blocking modal loop itself never runs on
    /// the UI thread.
    #[test]
    fn an_os_dialog_pick_runs_the_action_on_a_frame_tick() {
        use api::AppServices as _;
        let mut app = runtime();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<Option<api::Location>>();
        app.dialog_in_flight = Some(request(Box::new(move |_, picked| {
            let _ = done_tx.send(picked);
        })));
        let picked = Some(api::Location::local("C:/tmp/part.rcad"));
        app.spawn_io(Box::pin(async move {
            Box::new(move |app: &mut dyn api::AppServices| app.finish_file_dialog(picked))
                as api::UiThen
        }));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.pending_io() > 0 && std::time::Instant::now() < deadline {
            app.frame_tick(0.0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(done_rx.try_recv().unwrap(), Some(api::Location::local("C:/tmp/part.rcad")));
        assert!(app.dialog_in_flight.is_none());
    }

    /// A cancelled dialog still runs the action, with `None`, and closes the
    /// in-app picker.
    #[test]
    fn a_cancelled_dialog_runs_the_action_with_none() {
        use api::AppServices as _;
        let mut app = runtime();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<Option<api::Location>>();
        app.dialog_in_flight = Some(request(Box::new(move |_, picked| {
            let _ = done_tx.send(picked);
        })));
        app.finish_file_dialog(None);
        assert_eq!(done_rx.try_recv().unwrap(), None);
        assert!(app.host.ws.file_picker.is_none());
    }

    /// Only one dialog may be in flight: a second request while one is
    /// pending is ignored (it neither replaces the pending request nor opens
    /// another dialog).
    #[test]
    fn new_request_is_ignored_while_dialog_in_flight() {
        let mut app = runtime();
        app.dialog_in_flight = Some(FileDialogRequest {
            extensions: vec![],
            default_name: None,
            action: Box::new(|_, _| {}),
        });

        app.request_dialog(request(Box::new(|_, _| {})));

        let pending = app.dialog_in_flight.as_ref().expect("the in-flight request is kept");
        assert!(pending.extensions.is_empty(), "the in-flight request was replaced");
        assert_eq!(app.pending_io(), 0, "an ignored request must not open a dialog");
    }
}
