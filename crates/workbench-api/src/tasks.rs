//! The background task model (design.md §10.2/§10.3/§10.4).
//!
//! Tasks run on thread-pool threads and report progress through an event channel; cancellation
//! is cooperative; the terminal states are Succeeded / Failed / Cancelled. A task must not touch
//! the UI or a document's internal state directly; its result is handed back to the host for
//! commit through a [`DocCommit`] (with a document revision check).

use std::collections::BTreeMap;
use std::sync::{mpsc, Arc, Mutex};

use product_kit::compute::{
    task_execution, CancelFlag, ComputeEvent, ComputeOutcome, RequestId, TaskExecution,
    WasmTaskPolicy, WorkerEvent, WorkerEventSink, WorkerJob, WorkerTaskHost,
};

use crate::documents::DocumentContent;
use crate::ids::{DocumentId, TaskId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl TaskStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskStatus::Pending => "Pending",
            TaskStatus::Running => "Running",
            TaskStatus::Succeeded => "Done",
            TaskStatus::Failed => "Failed",
            TaskStatus::Cancelled => "Cancelled",
        }
    }
    pub fn is_terminal(&self) -> bool {
        matches!(self, TaskStatus::Succeeded | TaskStatus::Failed | TaskStatus::Cancelled)
    }
}

/// What a task runs on: a dedicated background thread, the platform's shared async executor
/// (phase 2), or the web's inline UI-thread execution (a bounded task on wasm32).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskKind {
    Thread,
    Async,
    Inline,
    /// A Web Worker / remote engine host (wasm32).
    Worker,
}

impl TaskKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskKind::Thread => "Thread",
            TaskKind::Async => "Async",
            TaskKind::Inline => "Inline",
            TaskKind::Worker => "Worker",
        }
    }
}

/// Display information for one task.
#[derive(Clone, Debug)]
pub struct TaskInfo {
    pub id: TaskId,
    pub title: String,
    pub status: TaskStatus,
    pub kind: TaskKind,
    /// Determinate progress 0.0..=1.0; None means indeterminate progress.
    pub progress: Option<f32>,
    pub stage: Option<String>,
    pub cancellable: bool,
    /// Extra information about the terminal state (an error description or a completion note).
    pub detail: Option<String>,
}

/// Why a task failed.
#[derive(Debug, Clone)]
pub enum TaskFailure {
    Cancelled,
    Error(String),
}

impl TaskFailure {
    pub fn message(&self) -> String {
        match self {
            TaskFailure::Cancelled => "Task cancelled".to_string(),
            TaskFailure::Error(e) => e.clone(),
        }
    }
}

impl From<String> for TaskFailure {
    fn from(e: String) -> Self {
        TaskFailure::Error(e)
    }
}

/// A document change a background task submits to the host: it must pass the document revision
/// check, and the host commits it at a transaction boundary.
pub struct DocCommit {
    pub doc_id: DocumentId,
    /// The document revision the submitter based it on; the host checks
    /// `revision == expect_revision` and rejects it on a mismatch.
    pub expect_revision: u64,
    pub label: String,
    /// Whether the change can be undone (is written to the undo history).
    pub undoable: bool,
    pub content: Box<dyn DocumentContent>,
}

/// The payload of a task's terminal state.
pub enum TaskOutcome {
    Succeeded {
        note: Option<String>,
        commit: Option<DocCommit>,
    },
    Failed {
        error: String,
    },
    Cancelled,
}

/// A task event (task thread → UI thread).
pub enum TaskEvent {
    Progress {
        id: TaskId,
        progress: Option<f32>,
        stage: Option<String>,
    },
    Log {
        id: TaskId,
        message: String,
    },
    Finished {
        id: TaskId,
        outcome: TaskOutcome,
    },
}

/// The progress/cancellation handle inside a task thread (cloneable).
#[derive(Clone)]
pub struct ProgressHandle {
    id: TaskId,
    tx: mpsc::Sender<TaskEvent>,
    cancel: CancelFlag,
}

impl ProgressHandle {
    pub fn task_id(&self) -> TaskId {
        self.id
    }
    pub fn report(&self, progress: Option<f32>, stage: Option<&str>) {
        let _ = self.tx.send(TaskEvent::Progress {
            id: self.id,
            progress,
            stage: stage.map(|s| s.to_string()),
        });
    }
    pub fn log(&self, message: impl Into<String>) {
        let _ = self.tx.send(TaskEvent::Log {
            id: self.id,
            message: message.into(),
        });
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
    /// Cooperative cancellation checkpoint: returns Err once cancelled, and the task should exit
    /// as soon as possible.
    pub fn check_cancelled(&self) -> Result<(), TaskFailure> {
        if self.is_cancelled() {
            Err(TaskFailure::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// The task execution context (held by the task thread).
pub struct TaskCtx {
    handle: ProgressHandle,
    input: Box<dyn std::any::Any + Send>,
}

impl TaskCtx {
    pub fn new(handle: ProgressHandle, input: Box<dyn std::any::Any + Send>) -> Self {
        Self { handle, input }
    }
    /// A clone of the progress/cancellation handle (for script bindings to wrap, such as the
    /// task object of Rhai plugins).
    pub fn progress_handle(&self) -> ProgressHandle {
        self.handle.clone()
    }
    /// The input data the command collected beforehand on the UI thread (its type is agreed by
    /// whoever defines the task).
    pub fn input<T: 'static>(&self) -> Option<&T> {
        self.input.downcast_ref::<T>()
    }
    pub fn report_progress(&self, fraction: Option<f32>) {
        self.handle.report(fraction, None);
    }
    pub fn set_stage(&self, stage: &str) {
        self.handle.report(None, Some(stage));
    }
    pub fn report(&self, fraction: Option<f32>, stage: &str) {
        self.handle.report(fraction, Some(stage));
    }
    pub fn log(&self, message: impl Into<String>) {
        self.handle.log(message);
    }
    pub fn is_cancelled(&self) -> bool {
        self.handle.is_cancelled()
    }
    pub fn check_cancelled(&self) -> Result<(), TaskFailure> {
        self.handle.check_cancelled()
    }
}

/// A background task body: runs on the task thread and returns an optional document commit.
pub type TaskJob = Box<dyn FnOnce(&mut TaskCtx) -> Result<Option<DocCommit>, TaskFailure> + Send>;

/// The task spec a Background command produces after collecting its input on the UI thread.
pub struct TaskSpec {
    pub title: String,
    pub cancellable: bool,
    pub input: Box<dyn std::any::Any + Send>,
    pub job: TaskJob,
    /// The web execution policy: no background threads exist on wasm32.
    pub wasm: WasmTaskPolicy,
}

/// The result of one plugin task: a JSON reply plus optional binary blobs.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginTaskResult {
    pub result: serde_json::Value,
    pub blobs: Vec<Vec<u8>>,
    pub note: Option<String>,
}

/// The native plugin task body: runs in the task thread.
pub type PluginRun =
    Box<dyn FnOnce(&mut TaskCtx) -> Result<PluginTaskResult, TaskFailure> + Send>;

/// Maps a plugin result to an optional document commit on the manager's
/// thread (native) or after the Worker replies (web).
pub type PluginResultMap =
    Arc<dyn Fn(PluginTaskResult) -> Result<Option<DocCommit>, String> + Send + Sync>;

/// A plugin background task.
///
/// `plugin_id` / `command` / `arguments` / `blobs` are serializable so a web
/// Worker host can run them off the UI thread; `run` is the native body. The
/// task manager never touches the document directly: the result is mapped to
/// an optional [`DocCommit`] on the manager's thread, exactly like a plain
/// background task.
pub struct PluginTaskSpec {
    pub title: String,
    pub cancellable: bool,
    pub plugin_id: String,
    pub command: String,
    pub arguments: serde_json::Value,
    pub blobs: Vec<Vec<u8>>,
    /// Native body. Ignored on web, where the Worker host runs the plugin.
    pub run: Option<PluginRun>,
    /// Applied to the result when it arrives (both targets).
    pub map: Option<PluginResultMap>,
}

/// The task manager: owned by the UI thread. Events are pumped out of the channel by the host's
/// `frame_tick`.
pub struct TaskManager {
    next_id: u64,
    tx: mpsc::Sender<TaskEvent>,
    tasks: BTreeMap<u64, TaskInfo>,
    cancel_flags: BTreeMap<u64, CancelFlag>,
    /// The product's Worker host (wasm32). None = Worker tasks fail visibly.
    worker_host: Option<Arc<dyn WorkerTaskHost>>,
    /// Task id -> the Worker request id, so cancellation reaches the host.
    worker_ids: BTreeMap<u64, RequestId>,
}

/// A task session: the handle the core holds after creating a task (ID + progress/cancellation
/// handle).
pub struct TaskSession {
    pub id: TaskId,
    pub handle: ProgressHandle,
}

/// Turn a plugin result into the task outcome: apply the optional map on the
/// caller's thread and keep the note.
fn apply_plugin_result(
    result: PluginTaskResult,
    map: Option<&PluginResultMap>,
) -> Result<TaskOutcome, String> {
    // A Worker plugin cannot set `note` directly (it only returns the
    // envelope), so fall back to the conventional `text` field: the task
    // detail then shows the plugin's summary line.
    let note = result.note.clone().or_else(|| {
        result
            .result
            .get("text")
            .and_then(|value| value.as_str())
            .map(str::to_owned)
    });
    let commit = match map {
        Some(map) => map(result)?,
        None => None,
    };
    Ok(TaskOutcome::Succeeded { note, commit })
}

impl TaskManager {
    pub fn new(tx: mpsc::Sender<TaskEvent>) -> Self {
        Self {
            next_id: 1,
            tx,
            tasks: BTreeMap::new(),
            cancel_flags: BTreeMap::new(),
            worker_host: None,
            worker_ids: BTreeMap::new(),
        }
    }

    /// Install the product's Worker host (a Web Worker, remote engine, or a
    /// product bridge). Without one, [`TaskManager::spawn_plugin`] fails with
    /// a structured task error on wasm.
    pub fn install_worker_host(&mut self, host: Arc<dyn WorkerTaskHost>) {
        self.worker_host = Some(host);
    }

    /// Register a new task (Running) and return its session; the caller drives the task body (a
    /// background thread or the async executor) and must send `TaskEvent::Finished` when done.
    pub fn begin(&mut self, title: &str, cancellable: bool, kind: TaskKind) -> TaskSession {
        let id = TaskId(self.next_id);
        self.next_id += 1;
        self.tasks.insert(
            id.0,
            TaskInfo {
                id,
                title: title.to_string(),
                status: TaskStatus::Running,
                kind,
                progress: None,
                stage: None,
                cancellable,
                detail: None,
            },
        );
        let cancel = CancelFlag::new();
        self.cancel_flags.insert(id.0, cancel.clone());
        TaskSession {
            id,
            handle: ProgressHandle {
                id,
                tx: self.tx.clone(),
                cancel,
            },
        }
    }

    /// The sender of the task event channel (for the executor to send the terminal event when a
    /// task finishes).
    pub fn event_sender(&self) -> mpsc::Sender<TaskEvent> {
        self.tx.clone()
    }

    pub fn spawn(&mut self, spec: TaskSpec) -> TaskId {
        let execution = task_execution(spec.wasm);
        let kind = match execution {
            TaskExecution::Inline => TaskKind::Inline,
            TaskExecution::Worker => TaskKind::Worker,
            TaskExecution::Thread | TaskExecution::Unavailable => TaskKind::Thread,
        };
        let session = self.begin(&spec.title, spec.cancellable, kind);
        match execution {
            TaskExecution::Inline => {
                // Web: the spec opted into synchronous bounded work on the UI thread.
                let mut ctx = TaskCtx::new(session.handle.clone(), spec.input);
                let outcome = match (spec.job)(&mut ctx) {
                    Ok(commit) => TaskOutcome::Succeeded { note: None, commit },
                    Err(TaskFailure::Cancelled) => TaskOutcome::Cancelled,
                    Err(TaskFailure::Error(e)) => TaskOutcome::Failed { error: e },
                };
                let _ = self.tx.send(TaskEvent::Finished {
                    id: session.id,
                    outcome,
                });
            }
            TaskExecution::Worker => {
                // A plain TaskSpec has no serializable Worker body; plugin
                // tasks use `spawn_plugin`.
                let _ = self.tx.send(TaskEvent::Finished {
                    id: session.id,
                    outcome: TaskOutcome::Failed {
                        error: "Worker execution is only available to spawn_plugin".to_string(),
                    },
                });
            }
            TaskExecution::Unavailable => {
                // Web: no thread support, and the task did not opt into inline work.
                let _ = self.tx.send(TaskEvent::Finished {
                    id: session.id,
                    outcome: TaskOutcome::Failed {
                        error: "The web build does not support background thread tasks \
                                (use an async command instead)"
                            .to_string(),
                    },
                });
            }
            TaskExecution::Thread => {
                let handle = session.handle.clone();
                let tx = self.tx.clone();
                let _ = std::thread::Builder::new()
                    .name(format!("wb-task-{}", session.id.0))
                    .spawn(move || {
                        let mut ctx = TaskCtx::new(handle, spec.input);
                        let outcome = match (spec.job)(&mut ctx) {
                            Ok(commit) => TaskOutcome::Succeeded { note: None, commit },
                            Err(TaskFailure::Cancelled) => TaskOutcome::Cancelled,
                            Err(TaskFailure::Error(e)) => TaskOutcome::Failed { error: e },
                        };
                        let _ = tx.send(TaskEvent::Finished {
                            id: session.id,
                            outcome,
                        });
                    })
                    .map(|_| ())
                    .map_err(|e| format!("Failed to create the task thread: {e}"))
                    .ok();
            }
        }
        session.id
    }

    /// Spawn a plugin task.
    ///
    /// Desktop: the spec's `run` body runs on a background thread.
    /// Web: the installed [`WorkerTaskHost`] runs the serializable
    /// `plugin_id`/`command`/`arguments` in a Worker; `run` is ignored.
    /// Both paths map the result to an optional [`DocCommit`] through `map`.
    pub fn spawn_plugin(&mut self, spec: PluginTaskSpec) -> TaskId {
        self.spawn_plugin_on(task_execution(WasmTaskPolicy::Worker), spec)
    }

    /// Test seam: force one execution. Private so only this module's tests can
    /// simulate the wasm Worker path on a native test runner.
    fn spawn_plugin_on(&mut self, execution: TaskExecution, spec: PluginTaskSpec) -> TaskId {
        match execution {
            TaskExecution::Thread => self.spawn_plugin_thread(spec),
            TaskExecution::Worker => self.spawn_plugin_worker(spec),
            TaskExecution::Inline | TaskExecution::Unavailable => {
                let session = self.begin(&spec.title, spec.cancellable, TaskKind::Inline);
                let _ = self.tx.send(TaskEvent::Finished {
                    id: session.id,
                    outcome: TaskOutcome::Failed {
                        error: "plugin tasks need a background thread or a Worker host".to_string(),
                    },
                });
                session.id
            }
        }
    }

    fn spawn_plugin_thread(&mut self, spec: PluginTaskSpec) -> TaskId {
        let session = self.begin(&spec.title, spec.cancellable, TaskKind::Thread);
        let PluginTaskSpec { run, map, .. } = spec;
        let handle = session.handle.clone();
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new()
            .name(format!("wb-plugin-{}", session.id.0))
            .spawn(move || {
                let mut ctx = TaskCtx::new(handle, Box::new(()));
                let outcome = match run {
                    Some(run) => match run(&mut ctx) {
                        Ok(result) => match apply_plugin_result(result, map.as_ref()) {
                            Ok(outcome) => outcome,
                            Err(error) => TaskOutcome::Failed { error },
                        },
                        Err(TaskFailure::Cancelled) => TaskOutcome::Cancelled,
                        Err(TaskFailure::Error(error)) => TaskOutcome::Failed { error },
                    },
                    None => TaskOutcome::Failed {
                        error: "plugin task has no native runner".to_string(),
                    },
                };
                let _ = tx.send(TaskEvent::Finished {
                    id: session.id,
                    outcome,
                });
            })
            .map(|_| ())
            .map_err(|e| format!("Failed to create the plugin task thread: {e}"))
            .ok();
        session.id
    }

    fn spawn_plugin_worker(&mut self, spec: PluginTaskSpec) -> TaskId {
        let session = self.begin(&spec.title, spec.cancellable, TaskKind::Worker);
        let Some(host) = self.worker_host.clone() else {
            let _ = self.tx.send(TaskEvent::Finished {
                id: session.id,
                outcome: TaskOutcome::Failed {
                    error: "no Worker host is installed".to_string(),
                },
            });
            return session.id;
        };
        let request_id = RequestId(session.id.0);
        self.worker_ids.insert(session.id.0, request_id);
        let map = spec.map.clone();
        // `mpsc::Sender` is Send but not Sync; the WorkerEventSink is Fn +
        // Send + Sync, so share the sender behind a Mutex.
        let tx = Arc::new(Mutex::new(self.tx.clone()));
        let send = move |event: TaskEvent| {
            let _ = tx.lock().expect("task event sender").send(event);
        };
        // Binary reply chunks (a mesh, a baked scene, ...) accumulate here
        // and ride the terminal `PluginTaskResult`.
        let blobs = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
        let sink_blobs = blobs.clone();
        let sink: WorkerEventSink = Box::new(move |event| match event {
            WorkerEvent::Blob(chunk) => {
                sink_blobs
                    .lock()
                    .expect("plugin blob buffer")
                    .push(chunk);
            }
            WorkerEvent::Control(ComputeEvent::Progress {
                id,
                fraction,
                stage,
            }) => {
                send(TaskEvent::Progress {
                    id: TaskId(id.0),
                    progress: fraction,
                    stage,
                });
            }
            WorkerEvent::Control(ComputeEvent::Log { id, message }) => {
                send(TaskEvent::Log {
                    id: TaskId(id.0),
                    message,
                });
            }
            WorkerEvent::Control(ComputeEvent::Finished { id, outcome }) => {
                let blobs = std::mem::take(&mut *sink_blobs.lock().expect("plugin blob buffer"));
                let outcome = match outcome {
                    ComputeOutcome::Ok { result } => apply_plugin_result(
                        PluginTaskResult {
                            result,
                            blobs,
                            note: None,
                        },
                        map.as_ref(),
                    )
                    .unwrap_or_else(|error| TaskOutcome::Failed { error }),
                    ComputeOutcome::Failed { error } => TaskOutcome::Failed { error },
                    ComputeOutcome::Cancelled => TaskOutcome::Cancelled,
                };
                send(TaskEvent::Finished {
                    id: TaskId(id.0),
                    outcome,
                });
            }
        });
        let job = WorkerJob::call(
            request_id,
            "plugin.invoke",
            serde_json::json!({
                "plugin_id": spec.plugin_id,
                "command": spec.command,
                "arguments": spec.arguments,
            }),
        )
        .with_blobs(spec.blobs);
        if let Err(error) = host.submit(job, sink) {
            let _ = self.tx.send(TaskEvent::Finished {
                id: session.id,
                outcome: TaskOutcome::Failed { error },
            });
        }
        session.id
    }

    /// Request cooperative cancellation.
    pub fn request_cancel(&mut self, id: TaskId) {
        if let Some(request) = self.worker_ids.get(&id.0).copied() {
            if let Some(host) = &self.worker_host {
                host.cancel(request);
            }
        }
        if let Some(flag) = self.cancel_flags.get(&id.0) {
            flag.cancel();
            if let Some(info) = self.tasks.get_mut(&id.0) {
                if !info.status.is_terminal() {
                    info.stage =
                        Some("Waiting for the task to respond to cancellation…".to_string());
                }
            }
        }
    }

    pub fn get(&self, id: TaskId) -> Option<&TaskInfo> {
        self.tasks.get(&id.0)
    }

    pub fn all(&self) -> impl Iterator<Item = &TaskInfo> {
        self.tasks.values()
    }

    /// Apply an event from the event channel to update the task state (borrowed; the host keeps
    /// handling the event itself).
    pub fn apply_event(&mut self, ev: &TaskEvent) {
        match ev {
            TaskEvent::Progress { id, progress, stage } => {
                if let Some(info) = self.tasks.get_mut(&id.0) {
                    info.progress = *progress;
                    info.stage = stage.clone();
                }
            }
            TaskEvent::Log { id, message } => {
                if let Some(info) = self.tasks.get_mut(&id.0) {
                    info.stage = Some(message.clone());
                }
            }
            TaskEvent::Finished { id, outcome } => {
                if let Some(info) = self.tasks.get_mut(&id.0) {
                    match outcome {
                        TaskOutcome::Succeeded { note, .. } => {
                            info.status = TaskStatus::Succeeded;
                            info.progress = Some(1.0);
                            info.detail = note.clone();
                            info.stage = None;
                        }
                        TaskOutcome::Failed { error } => {
                            info.status = TaskStatus::Failed;
                            info.detail = Some(error.clone());
                        }
                        TaskOutcome::Cancelled => {
                            info.status = TaskStatus::Cancelled;
                            info.detail = Some("The user cancelled the task".to_string());
                        }
                    }
                }
            }
        }
    }

    /// Status bar summary: the number of running tasks and the most recent task.
    pub fn summary(&self) -> (usize, Option<&TaskInfo>) {
        let running = self
            .tasks
            .values()
            .filter(|t| t.status == TaskStatus::Running || t.status == TaskStatus::Pending)
            .count();
        (running, self.tasks.values().next_back())
    }
}

/// The event receiver (for the core to pump on the UI thread). Wrapped in a Mutex so ServiceHost
/// stays Send.
pub type TaskEventRx = Arc<Mutex<mpsc::Receiver<TaskEvent>>>;

/// Create the task event channel.
pub fn task_channel() -> (mpsc::Sender<TaskEvent>, TaskEventRx) {
    let (tx, rx) = mpsc::channel();
    (tx, Arc::new(Mutex::new(rx)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn next_event(rx: &TaskEventRx) -> TaskEvent {
        rx.lock()
            .expect("receiver lock")
            .recv_timeout(Duration::from_secs(2))
            .expect("task event")
    }

    fn spec(run: Option<PluginRun>, map: Option<PluginResultMap>) -> PluginTaskSpec {
        PluginTaskSpec {
            title: "plugin".to_string(),
            cancellable: true,
            plugin_id: "com.rcad.inspect".to_string(),
            command: "rcad.inspect.summary".to_string(),
            arguments: serde_json::json!({}),
            blobs: Vec::new(),
            run,
            map,
        }
    }

    #[test]
    fn a_plugin_task_runs_on_a_thread_and_maps_its_result() {
        let (tx, rx) = task_channel();
        let mut manager = TaskManager::new(tx);
        let map: PluginResultMap = Arc::new(|result: PluginTaskResult| {
            assert_eq!(result.result["faces"], 6);
            Ok(None)
        });
        let id = manager.spawn_plugin(spec(
            Some(Box::new(|ctx| {
                ctx.report_progress(Some(0.5));
                Ok(PluginTaskResult {
                    result: serde_json::json!({ "faces": 6 }),
                    blobs: Vec::new(),
                    note: Some("done".to_string()),
                })
            })),
            Some(map),
        ));
        assert_eq!(id, TaskId(1));

        let mut saw_progress = false;
        loop {
            let event = next_event(&rx);
            manager.apply_event(&event);
            match event {
                TaskEvent::Progress { .. } => saw_progress = true,
                TaskEvent::Finished { outcome, .. } => {
                    assert!(saw_progress, "the plugin reported progress");
                    match outcome {
                        TaskOutcome::Succeeded { note, commit } => {
                            assert_eq!(note.as_deref(), Some("done"));
                            assert!(commit.is_none());
                        }
                        _ => panic!("expected success"),
                    }
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(
            manager.get(id).map(|task| task.status),
            Some(TaskStatus::Succeeded)
        );
    }

    #[test]
    fn a_plugin_task_without_a_runner_fails_visibly() {
        let (tx, rx) = task_channel();
        let mut manager = TaskManager::new(tx);
        manager.spawn_plugin(spec(None, None));
        match next_event(&rx) {
            TaskEvent::Finished { outcome, .. } => match outcome {
                TaskOutcome::Failed { error } => {
                    assert!(error.contains("no native runner"), "{error}");
                }
                _ => panic!("expected failure"),
            },
            _ => panic!("expected the terminal event"),
        }
    }

    struct FakeWorkerHost {
        cancelled: Arc<Mutex<Option<RequestId>>>,
    }

    impl WorkerTaskHost for FakeWorkerHost {
        fn submit(&self, job: WorkerJob, events: WorkerEventSink) -> Result<(), String> {
            assert_eq!(job.method, "plugin.invoke");
            events(WorkerEvent::Control(ComputeEvent::Progress {
                id: job.id,
                fraction: Some(0.4),
                stage: Some("worker".to_string()),
            }));
            events(WorkerEvent::Blob(vec![7, 8]));
            events(WorkerEvent::Control(ComputeEvent::Finished {
                id: job.id,
                outcome: ComputeOutcome::Ok {
                    result: serde_json::json!({ "faces": 6 }),
                },
            }));
            Ok(())
        }

        fn cancel(&self, id: RequestId) {
            *self.cancelled.lock().expect("cancel lock") = Some(id);
        }
    }

    #[test]
    fn a_worker_plugin_task_uses_the_host_and_forwards_cancellation() {
        let (tx, rx) = task_channel();
        let mut manager = TaskManager::new(tx);
        let cancelled = Arc::new(Mutex::new(None));
        manager.install_worker_host(Arc::new(FakeWorkerHost {
            cancelled: cancelled.clone(),
        }));
        let map: PluginResultMap = Arc::new(|result: PluginTaskResult| {
            assert_eq!(result.result["faces"], 6);
            assert_eq!(result.blobs, vec![vec![7, 8]]);
            Ok(None)
        });
        let id = manager.spawn_plugin_on(TaskExecution::Worker, spec(None, Some(map)));
        assert_eq!(id, TaskId(1));

        let mut saw_progress = false;
        loop {
            match next_event(&rx) {
                TaskEvent::Progress { .. } => saw_progress = true,
                TaskEvent::Finished { outcome, .. } => {
                    assert!(saw_progress, "the worker reported progress");
                    assert!(matches!(
                        outcome,
                        TaskOutcome::Succeeded { .. }
                    ));
                    break;
                }
                _ => {}
            }
        }

        manager.request_cancel(id);
        assert_eq!(*cancelled.lock().expect("cancel lock"), Some(RequestId(1)));
    }

    #[test]
    fn a_worker_plugin_task_without_a_host_fails_visibly() {
        let (tx, rx) = task_channel();
        let mut manager = TaskManager::new(tx);
        manager.spawn_plugin_on(TaskExecution::Worker, spec(None, None));
        match next_event(&rx) {
            TaskEvent::Finished { outcome, .. } => match outcome {
                TaskOutcome::Failed { error } => {
                    assert!(error.contains("no Worker host"), "{error}");
                }
                _ => panic!("expected failure"),
            },
            _ => panic!("expected the terminal event"),
        }
    }

    struct RefusingWorkerHost;

    impl WorkerTaskHost for RefusingWorkerHost {
        fn submit(&self, _job: WorkerJob, _events: WorkerEventSink) -> Result<(), String> {
            Err("boom".to_string())
        }
    }

    #[test]
    fn a_worker_submit_failure_becomes_a_task_failure() {
        let (tx, rx) = task_channel();
        let mut manager = TaskManager::new(tx);
        manager.install_worker_host(Arc::new(RefusingWorkerHost));
        manager.spawn_plugin_on(TaskExecution::Worker, spec(None, None));
        match next_event(&rx) {
            TaskEvent::Finished { outcome, .. } => match outcome {
                TaskOutcome::Failed { error } => assert_eq!(error, "boom"),
                _ => panic!("expected failure"),
            },
            _ => panic!("expected the terminal event"),
        }
    }
}
