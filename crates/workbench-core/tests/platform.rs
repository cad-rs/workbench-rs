//! Integration tests for the workbench-core platform runtime (no window, pure logic paths).

use workbench_api as wb;
use wb::AppServices as _;
use workbench_core::{AppRuntime, WorkbenchAppBuilder};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::Arc;

/// A test Workbench: one command, one panel, one view, one document type.
struct TestWb;

impl wb::Workbench for TestWb {
    fn id(&self) -> wb::WorkbenchId {
        wb::WorkbenchId::new("wb-test")
    }
    fn init(&self, reg: &mut wb::Registry) {
        reg.register_command(
            wb::CommandDef::sync("test.cmd", "Test Command", |_ctx, _args| wb::CommandResult::done())
                .hotkey(wb::Hotkey::parse("Ctrl+T").unwrap()),
        );
        reg.register_command(CommandCounter::default_cmd());
        reg.register_view(wb::ViewDef::new("test.view", "Test View", true, || {
            Box::new(TestView)
        }));
        reg.register_panel(
            wb::PanelDef::new(
                "test.panel",
                "Test Panel",
                wb::DockArea::Left,
                200.0,
                0,
                || Box::new(TestView),
            )
            .icon("wb-std/test-panel.svg"),
        );
        reg.register_document_type(wb::DocumentTypeDef {
            id: wb::DocumentTypeId::new("test.shapes"),
            title: "Shapes Document".to_string(),
            extensions: vec!["shapes".to_string()],
            create_default: || Box::new(TestDoc),
            serialize: |_| Ok(Vec::new()),
            deserialize: |_| Ok(Box::new(TestDoc)),
            format: None,
            open_view: None,
            undo_hooks: None,
            prepare_save: None,
            on_saved: None,
            on_open: None,
            source: None,
        });
        reg.work_modes = vec!["A".into(), "B".into()];
        reg.default_mode = "A".into();
    }
}

use std::sync::atomic::{AtomicU32, Ordering};
static CMD_RUNS: AtomicU32 = AtomicU32::new(0);

struct CommandCounter;
impl CommandCounter {
    fn default_cmd() -> wb::CommandDef {
        wb::CommandDef::sync("test.counter", "Counter Command", |_ctx, _args| {
            CMD_RUNS.fetch_add(1, Ordering::SeqCst);
            wb::CommandResult::done()
        })
    }
}

struct TestView;

impl wb::ViewInstance for TestView {
    fn type_id(&self) -> wb::ViewTypeId {
        wb::ViewTypeId::new("test.view")
    }
    fn title(&self) -> String {
        "Test View".to_string()
    }
    fn element(
        &mut self,
        _host: &mut dyn wb::AppServices,
    ) -> Option<Box<dyn std::any::Any>> {
        None
    }
}

fn builder() -> WorkbenchAppBuilder {
    WorkbenchAppBuilder::new("test.product", "Test Product")
        .with_workbench(TestWb)
        .with_layout_path(std::env::temp_dir().join("workbench-rs-test").join("layout.json"))
}

/// A workbench contributing a second document type, to exercise the
/// "which one is the default" question.
struct SecondDocWb;

impl wb::Workbench for SecondDocWb {
    fn id(&self) -> wb::WorkbenchId {
        wb::WorkbenchId::new("wb-second-doc")
    }
    fn init(&self, reg: &mut wb::Registry) {
        reg.register_document_type(wb::DocumentTypeDef {
            id: wb::DocumentTypeId::new("test.second"),
            title: "Second Document".to_string(),
            extensions: vec!["second".to_string()],
            create_default: || Box::new(TestDoc),
            serialize: |_| Ok(Vec::new()),
            deserialize: |_| Ok(Box::new(TestDoc)),
            format: None,
            open_view: None,
            undo_hooks: None,
            prepare_save: None,
            on_saved: None,
            on_open: None,
            source: None,
        });
    }
}

/// Minimal document payload for the second type.
struct TestDoc;
impl wb::DocumentContent for TestDoc {
    fn dup(&self) -> Box<dyn wb::DocumentContent> {
        Box::new(TestDoc)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn app() -> AppRuntime {
    builder().build().expect("assembly failed")
}

#[test]
fn assembly_registers_commands_and_panel_toggles() {
    let a = app();
    assert!(a.command_title("test.cmd").is_some());
    // The platform registers a toggle command per panel
    assert!(a.command_title("app.toggle_panel.test.panel").is_some());
    // The toggle command inherits the panel's icon (the panel owns the path; the platform
    // only forwards it)
    assert_eq!(
        a.command_icon("app.toggle_panel.test.panel").as_deref(),
        Some("wb-std/test-panel.svg")
    );
    assert!(a.command_title("app.undo").is_some());
    assert_eq!(a.host.ws.work_mode, "A");
}

fn default_doc_builder(with_second: bool) -> WorkbenchAppBuilder {
    let builder = WorkbenchAppBuilder::new("test.default-doc", "Default Document")
        .with_workbench(TestWb)
        .with_layout_path(std::env::temp_dir().join("workbench-rs-test").join("layout.json"))
        .create_default_document(true);
    if with_second {
        builder.with_workbench(SecondDocWb)
    } else {
        builder
    }
}

#[test]
fn product_names_default_type_among_several_document_types() {
    let active_type = |builder: WorkbenchAppBuilder| {
        builder
            .build()
            .expect("assembly failed")
            .host
            .docs
            .active()
            .map(|d| d.type_id.0.clone())
    };

    // Without a preference the first registered type wins.
    assert_eq!(
        active_type(default_doc_builder(true)),
        Some("test.shapes".to_string())
    );

    // The product can name the default explicitly.
    assert_eq!(
        active_type(default_doc_builder(true).with_default_document_type("test.second")),
        Some("test.second".to_string())
    );

    // An unknown id falls back rather than failing the build.
    assert_eq!(
        active_type(default_doc_builder(false).with_default_document_type("test.missing")),
        Some("test.shapes".to_string())
    );
}

#[test]
fn assembly_rejects_duplicate_command_with_diagnostic() {
    let mut reg = wb::Registry::new();
    reg.register_command(wb::CommandDef::sync("dup.cmd", "A", |_c, _a| wb::CommandResult::done()));
    reg.register_command(wb::CommandDef::sync("dup.cmd", "B", |_c, _a| wb::CommandResult::done()));
    assert_eq!(reg.commands.len(), 1);
    assert!(reg.errors.iter().any(|e| e.contains("dup.cmd")));
}

#[test]
fn command_hotkey_parsing() {
    let hk = wb::Hotkey::parse("Ctrl+Shift+N").unwrap();
    assert!(hk.ctrl && hk.shift && !hk.alt);
    assert_eq!(hk.key, wb::KeyCode::N);
    assert_eq!(hk.to_string(), "Ctrl+Shift+N");
    assert!(wb::Hotkey::parse("Ctrl+NoSuchKey").is_none());
}

#[test]
fn command_runs_through_unified_entry_point() {
    let mut a = app();
    a.frame_tick(0.0);
    let r = a.execute_command("test.counter", &wb::CommandArgs::default());
    assert!(r.is_ok());
    assert_eq!(CMD_RUNS.load(Ordering::SeqCst), 1);
    // Unregistered command
    let r = a.execute_command("no.such.command", &wb::CommandArgs::default());
    assert!(matches!(r, wb::CommandResult::Failed { .. }));
}

#[test]
fn context_panel_toggle_command() {
    let mut a = app();
    a.frame_tick(0.0);
    let vis = |a: &AppRuntime| {
        a.host.ws
            .panels
            .iter()
            .find(|p| p.id.0 == "test.panel")
            .map(|p| p.visible)
            .unwrap_or(false)
    };
    let visible_before = vis(&a);
    let r = a.execute_command("app.toggle_panel.test.panel", &wb::CommandArgs::default());
    assert!(r.is_ok());
    let visible_after = vis(&a);
    assert_ne!(visible_before, visible_after);
}

#[test]
fn context_work_mode_switch() {
    let mut a = app();
    a.frame_tick(0.0);
    a.set_work_mode("B").unwrap();
    a.frame_tick(0.0);
    assert_eq!(a.snapshot().work_mode, "B");
}

#[test]
fn document_edit_undo_redo_and_revision() {
    let mut a = app();
    a.frame_tick(0.0);
    // Register a document type with content
    a.host
        .docs
        .register_type(wb::DocumentTypeDef {
            id: wb::DocumentTypeId::new("test.doc"),
            title: "Test".into(),
            extensions: vec!["tdoc".into()],
            create_default: || Box::new(Vec::<u32>::new()),
            serialize: |c| {
                serde_json::to_vec(c.as_any().downcast_ref::<Vec<u32>>().unwrap())
                    .map_err(|e| e.to_string())
            },
            deserialize: |b| {
                serde_json::from_slice::<Vec<u32>>(b)
                    .map(Box::new)
                    .map(|v: Box<Vec<u32>>| v as Box<dyn wb::DocumentContent>)
                    .map_err(|e| e.to_string())
            },
            format: None,
            open_view: None,
            undo_hooks: None,
            prepare_save: None,
            on_saved: None,
            on_open: None,
            source: None,
        })
        .unwrap();
    let id = a.host.docs.create(&wb::DocumentTypeId::new("test.doc"), "d").unwrap();
    a.host.docs.edit::<Vec<u32>>(id, "Add one", true, |v| v.push(1)).unwrap();
    a.host.docs.edit::<Vec<u32>>(id, "Add two", true, |v| v.push(2)).unwrap();
    assert_eq!(a.host.docs.get(id).unwrap().revision, 2);
    assert!(a.host.docs.can_undo(id));
    a.host.docs.undo(id).unwrap();
    assert_eq!(a.host.docs.read::<Vec<u32>, usize>(id, |v| v.len()), Some(1));
    a.host.docs.redo(id).unwrap();
    assert_eq!(a.host.docs.read::<Vec<u32>, usize>(id, |v| v.len()), Some(2));
    // A non-undoable operation clears the history
    a.host
        .docs
        .commit(id, "Reset", false, Box::new(Vec::<u32>::new()))
        .unwrap();
    assert!(!a.host.docs.can_undo(id));
}

// ---- Delegated undo (the domain keeps its own history; the platform takes no snapshots) ----

/// A delegated test document: an imperative undo stack.
#[derive(Clone, Default)]
struct DelegatedDoc {
    value: i32,
    undo_stack: Vec<i32>,
    redo_stack: Vec<i32>,
}

impl DelegatedDoc {
    fn apply(&mut self, delta: i32) {
        self.undo_stack.push(self.value);
        self.redo_stack.clear();
        self.value += delta;
    }
}

fn delegated_doc(c: &dyn wb::DocumentContent) -> &DelegatedDoc {
    c.as_any().downcast_ref::<DelegatedDoc>().unwrap()
}

fn delegated_doc_mut(c: &mut dyn wb::DocumentContent) -> &mut DelegatedDoc {
    c.as_any_mut().downcast_mut::<DelegatedDoc>().unwrap()
}

fn delegated_undo(c: &mut dyn wb::DocumentContent) -> Result<String, String> {
    let d = delegated_doc_mut(c);
    let prev = d.undo_stack.pop().ok_or("Nothing to undo")?;
    d.redo_stack.push(d.value);
    d.value = prev;
    Ok("Delegated undo".to_string())
}

fn delegated_redo(c: &mut dyn wb::DocumentContent) -> Result<String, String> {
    let d = delegated_doc_mut(c);
    let next = d.redo_stack.pop().ok_or("Nothing to redo")?;
    d.undo_stack.push(d.value);
    d.value = next;
    Ok("Delegated redo".to_string())
}

#[test]
fn document_delegated_undo() {
    let mut a = app();
    a.frame_tick(0.0);
    a.host
        .docs
        .register_type(wb::DocumentTypeDef {
            id: wb::DocumentTypeId::new("test.delegated"),
            title: "Delegated Document".into(),
            extensions: vec!["tdel".into()],
            create_default: || Box::new(DelegatedDoc::default()),
            serialize: |c| {
                serde_json::to_vec(&delegated_doc(c).value).map_err(|e| e.to_string())
            },
            deserialize: |b| {
                let value: i32 = serde_json::from_slice(b).map_err(|e| e.to_string())?;
                Ok(Box::new(DelegatedDoc {
                    value,
                    ..Default::default()
                }))
            },
            format: None,
            open_view: None,
            undo_hooks: Some(wb::UndoHooks {
                undo: delegated_undo,
                redo: delegated_redo,
                can_undo: |c| !delegated_doc(c).undo_stack.is_empty(),
                can_redo: |c| !delegated_doc(c).redo_stack.is_empty(),
            }),
            prepare_save: None,
            on_saved: None,
            on_open: None,
            source: None,
        })
        .unwrap();
    let id = a
        .host
        .docs
        .create(&wb::DocumentTypeId::new("test.delegated"), "d")
        .unwrap();
    a.host
        .docs
        .edit::<DelegatedDoc>(id, "Add value", true, |d| d.apply(5))
        .unwrap();
    a.host
        .docs
        .edit::<DelegatedDoc>(id, "Add value", true, |d| d.apply(7))
        .unwrap();
    assert_eq!(a.host.docs.read::<DelegatedDoc, i32>(id, |d| d.value), Some(12));
    // The platform kept no snapshot history (no visible history label); undo/redo go through
    // the domain hooks
    assert!(a.host.docs.get(id).unwrap().last_action_label().is_none());
    assert!(a.host.docs.can_undo(id));
    a.host.docs.undo(id).unwrap();
    assert_eq!(a.host.docs.read::<DelegatedDoc, i32>(id, |d| d.value), Some(5));
    assert!(a.host.docs.can_redo(id));
    a.host.docs.redo(id).unwrap();
    assert_eq!(a.host.docs.read::<DelegatedDoc, i32>(id, |d| d.value), Some(12));
}

#[test]
fn document_background_commit_revision_check() {
    let mut a = app();
    a.frame_tick(0.0);
    a.host
        .docs
        .register_type(wb::DocumentTypeDef {
            id: wb::DocumentTypeId::new("test.doc2"),
            title: "Test".into(),
            extensions: vec!["td2".into()],
            create_default: || Box::new(0u32),
            serialize: |_c| Ok(vec![]),
            deserialize: |_b| Ok(Box::new(0u32)),
            format: None,
            open_view: None,
            undo_hooks: None,
            prepare_save: None,
            on_saved: None,
            on_open: None,
            source: None,
        })
        .unwrap();
    let id = a.host.docs.create(&wb::DocumentTypeId::new("test.doc2"), "d").unwrap();
    let rev = a.host.docs.get(id).unwrap().revision;
    // Correct revision: accepted
    let commit = wb::DocCommit {
        doc_id: id,
        expect_revision: rev,
        label: "Commit".into(),
        undoable: false,
        content: Box::new(7u32),
    };
    assert!(a.host.docs.apply_commit(commit).is_ok());
    // Stale revision: rejected
    let stale = wb::DocCommit {
        doc_id: id,
        expect_revision: rev, // now +1
        label: "Stale commit".into(),
        undoable: false,
        content: Box::new(9u32),
    };
    assert!(a.host.docs.apply_commit(stale).is_err());
    // Closed document: rejected
    let gone = wb::DocCommit {
        doc_id: wb::DocumentId(9999),
        expect_revision: 0,
        label: "Orphan commit".into(),
        undoable: false,
        content: Box::new(1u32),
    };
    assert!(a.host.docs.apply_commit(gone).is_err());
}

#[test]
fn task_progress_cancel_and_final_state() {
    use std::sync::mpsc;
    let (tx2, rx2) = wb::task_channel();
    let mut tasks = wb::TaskManager::new(tx2);

    let spec = wb::TaskSpec {
        title: "Test task".into(),
        cancellable: true,
        input: Box::new(()),
        wasm: wb::WasmTaskPolicy::Unsupported,
        job: Box::new(move |ctx: &mut wb::TaskCtx| {
            for i in 0..10u32 {
                ctx.check_cancelled()?;
                ctx.report(Some(i as f32 / 10.0), "In progress");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Ok(None)
        }),
    };
    let id = tasks.spawn(spec);
    tasks.request_cancel(id);
    // Pump events until the final state
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Some(info) = tasks.get(id) {
            if info.status.is_terminal() {
                break;
            }
        }
        match rx2.lock().unwrap().recv_timeout(std::time::Duration::from_millis(50)) {
            Ok(ev) => {
                tasks.apply_event(&ev);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
        assert!(std::time::Instant::now() < deadline, "the task did not finish in time");
    }
    assert_eq!(tasks.get(id).unwrap().status, wb::TaskStatus::Cancelled);
}

/// With the tick decoupled from rendering, `frame_tick`'s return value is what the frontend
/// schedules frames on.
///
/// The old frontend only looked at `tasks.summary().0 > 0`: the moment a task finished the
/// predicate turned false, the terminal event was never pumped, and the diagnostics panel's
/// "Background tasks running/total" lagged until the next input. This test pins "the tick that
/// takes the terminal event must report changed", and that it returns to false once pumped.
#[test]
fn task_tick_still_reports_redraw_after_task_finishes() {
    let mut a = app();
    assert!(!a.frame_tick(0.0), "an idle tick should not request a redraw");

    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let id = a.host.tasks.spawn(wb::TaskSpec {
        title: "Tick regression task".into(),
        cancellable: false,
        input: Box::new(()),
        wasm: wb::WasmTaskPolicy::Unsupported,
        job: Box::new(move |_ctx: &mut wb::TaskCtx| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            let _ = done_tx.send(());
            Ok(None)
        }),
    });

    assert!(a.frame_tick(0.0), "a tick should request a redraw while a task runs");
    assert_eq!(a.host.tasks.summary().0, 1);
    // Wait until the job itself has finished (UI idle: the terminal event has
    // not been pumped yet).
    //
    // `done_tx` is sent from inside the job closure, which happens-before the
    // TaskManager enqueues the terminal `Finished` event. So `done_rx.recv()`
    // returning does NOT guarantee the event is already in the channel: a
    // single `frame_tick` right after it can legitimately observe an empty
    // channel. That race made this test fail 11 of 15 runs. Pump in a loop
    // until the terminal event is actually taken.
    done_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the task should finish");
    assert_eq!(
        a.host.tasks.summary().0, 1,
        "until the event is pumped the task still shows as running (the lag's precondition)"
    );
    // While the running count is non-zero `frame_tick` always returns true, so
    // the loop can only observe `summary == 0` on a tick that took the event
    // (`pump_task_events` returned true).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let changed = a.frame_tick(0.0);
        if a.host.tasks.summary().0 == 0 {
            assert!(changed, "the tick that takes the terminal event must report a redraw");
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the terminal event was not pumped in time"
        );
    }
    assert_eq!(a.host.tasks.summary().0, 0, "terminal event pumped, running count should be 0");
    assert_eq!(
        a.host.tasks.get(id).unwrap().status,
        wb::TaskStatus::Succeeded
    );
    assert!(!a.frame_tick(0.0), "an idle tick after pumping should not request a redraw");
}

/// A test command sink: takes commands for one document, counts them, and
/// optionally handles undo.
struct TestSink {
    bound: wb::DocumentId,
    applied: Arc<AtomicUsize>,
    undone: Arc<AtomicUsize>,
    handles_undo: bool,
    refuse: bool,
}

impl wb::CommandSink for TestSink {
    fn apply(
        &mut self,
        _host: &mut wb::ServiceHost,
        id: wb::DocumentId,
        _label: &str,
        command: Box<dyn std::any::Any + Send>,
    ) -> Result<bool, String> {
        if id != self.bound {
            return Ok(false);
        }
        if self.refuse {
            return Err("the session refused the edit".to_string());
        }
        let text = command.downcast::<String>().map(|b| *b).unwrap_or_default();
        assert_eq!(text, "cmd", "the domain command crossed as-is");
        self.applied.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    }

    fn undo(
        &mut self,
        _host: &mut wb::ServiceHost,
        id: wb::DocumentId,
    ) -> Result<Option<String>, String> {
        if id != self.bound || !self.handles_undo {
            return Ok(None);
        }
        self.undone.fetch_add(1, Ordering::SeqCst);
        Ok(Some("session undo".to_string()))
    }

    fn redo(
        &mut self,
        _host: &mut wb::ServiceHost,
        _id: wb::DocumentId,
    ) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn can_undo(&self, _host: &wb::ServiceHost, id: wb::DocumentId) -> bool {
        id == self.bound && self.handles_undo
    }

    fn can_redo(&self, _host: &wb::ServiceHost, _id: wb::DocumentId) -> bool {
        false
    }
}

fn test_sink(bound: wb::DocumentId) -> TestSink {
    TestSink {
        bound,
        applied: Arc::new(AtomicUsize::new(0)),
        undone: Arc::new(AtomicUsize::new(0)),
        handles_undo: true,
        refuse: false,
    }
}

/// The sink takes its own document's commands and hands other documents back
/// to the plain path; a refused edit surfaces the error without ending the
/// session.
#[test]
fn a_command_sink_takes_its_document_and_hands_the_rest_back() {
    let mut a = app();
    let mine = a
        .host
        .docs
        .create(&wb::DocumentTypeId::new("test.shapes"), "mine")
        .expect("doc creates");
    let other = a
        .host
        .docs
        .create(&wb::DocumentTypeId::new("test.shapes"), "other")
        .expect("doc creates");

    let sink = test_sink(mine);
    let applied = Arc::clone(&sink.applied);
    a.host.set_command_sink(Some(Box::new(sink)));
    assert!(a.host.has_command_sink());

    assert_eq!(
        a.host
            .apply_document_command(mine, "edit", Box::new("cmd".to_string()))
            .expect("the sink takes its document"),
        true
    );
    assert_eq!(applied.load(Ordering::SeqCst), 1);
    assert_eq!(
        a.host
            .apply_document_command(other, "edit", Box::new("cmd".to_string()))
            .expect("another document falls back"),
        false,
        "the sink does not own that document"
    );
    assert_eq!(applied.load(Ordering::SeqCst), 1, "the other document was not sunk");

    // A refused edit surfaces the session's error and leaves the sink in place.
    let refusing = TestSink {
        refuse: true,
        ..test_sink(mine)
    };
    a.host.set_command_sink(Some(Box::new(refusing)));
    assert!(a
        .host
        .apply_document_command(mine, "edit", Box::new("cmd".to_string()))
        .is_err());
    assert!(a.host.has_command_sink(), "a refused edit must not end the session");

    // Clearing is how `leave` stops the take-over.
    a.host.set_command_sink(None);
    assert!(!a.host.has_command_sink());
    assert_eq!(
        a.host
            .apply_document_command(mine, "edit", Box::new("cmd".to_string()))
            .expect("no sink"),
        false
    );
}

/// Undo / redo go through the sink when it handles them, fall back to the
/// platform's history when it does not, and the ribbon's enabled state
/// follows the sink.
#[test]
fn undo_and_redo_go_through_the_sink_then_fall_back() {
    let mut a = app();
    let sink = test_sink(wb::DocumentId(7));
    let undone = Arc::clone(&sink.undone);
    a.host.set_command_sink(Some(Box::new(sink)));

    assert_eq!(
        a.host.undo_document(wb::DocumentId(7)).expect("the sink handles undo"),
        "session undo"
    );
    assert_eq!(undone.load(Ordering::SeqCst), 1);
    assert!(a.host.can_undo_document(wb::DocumentId(7)));
    assert!(!a.host.can_redo_document(wb::DocumentId(7)));

    // A sink that does not handle the document falls back to the platform.
    assert!(a.host.undo_document(wb::DocumentId(8)).is_err());
    assert!(!a.host.can_undo_document(wb::DocumentId(8)));

    // And with no sink at all the platform's own history is the answer.
    a.host.set_command_sink(None);
    assert!(a.host.undo_document(wb::DocumentId(9)).is_err());
}

/// `app.undo` / `app.redo` route through the sink, and the ribbon's enabled
/// state follows it.
#[test]
fn the_undo_and_redo_commands_go_through_the_sink() {
    let mut a = app();
    let id = a
        .host
        .docs
        .create(&wb::DocumentTypeId::new("test.shapes"), "undoable")
        .expect("doc creates");
    a.host.docs.set_active(Some(id));
    let sink = test_sink(id);
    let undone = Arc::clone(&sink.undone);
    a.host.set_command_sink(Some(Box::new(sink)));
    a.frame_tick(0.0); // the snapshot's active document follows the tick

    let result = a.execute_command("app.undo", &wb::CommandArgs::default());
    assert!(matches!(result, wb::CommandResult::Done { .. }), "{result:?}");
    assert_eq!(undone.load(Ordering::SeqCst), 1);

    let snapshot = a.snapshot();
    let doc = snapshot.active_document.as_ref().expect("the active document");
    assert!(doc.can_undo, "the ribbon's enabled state follows the sink");
    assert!(!doc.can_redo);
}

/// A service's tick hook runs once per tick, and its return value is what the
/// frontend schedules frames on: a hook with nothing to report keeps the tick
/// idle (no redraw), so a background pump costs no frames while it has no news.
#[test]
fn tick_hooks_run_each_tick_and_report_their_own_changes() {
    let mut a = app();
    let calls = Arc::new(AtomicUsize::new(0));
    let news = Arc::new(AtomicBool::new(false));
    let calls_in_hook = Arc::clone(&calls);
    let news_in_hook = Arc::clone(&news);
    let id = a.host.on_tick(Box::new(move |_| {
        calls_in_hook.fetch_add(1, Ordering::SeqCst);
        news_in_hook.load(Ordering::SeqCst)
    }));

    assert!(
        !a.frame_tick(0.0),
        "an idle hook must not request a redraw"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1, "the hook ran on the tick");

    news.store(true, Ordering::SeqCst);
    assert!(
        a.frame_tick(0.0),
        "a hook that reports a change requests a redraw"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    a.host.remove_tick_hook(id);
    news.store(false, Ordering::SeqCst);
    assert!(!a.frame_tick(0.0), "a removed hook no longer runs");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

/// A tick hook may remove itself while the pass is running (a panel closes on
/// its background edit's completion inside the hook). The removal applies
/// when the pass ends, so the hook does not survive the pass that removed it.
#[test]
fn tick_hook_can_remove_itself_during_the_pass() {
    let mut a = app();
    let calls = Arc::new(AtomicUsize::new(0));
    let slot: Arc<std::sync::Mutex<Option<wb::TickHookId>>> =
        Arc::new(std::sync::Mutex::new(None));
    let calls_in_hook = Arc::clone(&calls);
    let slot_in_hook = Arc::clone(&slot);
    let id = a.host.on_tick(Box::new(move |host| {
        calls_in_hook.fetch_add(1, Ordering::SeqCst);
        if let Some(id) = *slot_in_hook.lock().unwrap() {
            host.remove_tick_hook(id);
        }
        true
    }));
    *slot.lock().unwrap() = Some(id);

    assert!(a.frame_tick(0.0));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(!a.frame_tick(0.0), "the self-removed hook is gone");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn workspace_singleton_view_and_layout_restore() {
    let mut a = app();
    // Singleton view: opening it again reuses the same instance
    let first = a.host.ws.open_view(&wb::ViewTypeId::new("test.view"), None, None).unwrap();
    let second = a.host.ws.open_view(&wb::ViewTypeId::new("test.view"), None, None).unwrap();
    assert_eq!(first, second);
    // Layout: an injected unknown panel → skipped
    let mut layout = a.host.ws.save_layout();
    layout.panels.push(wb::SavedPanel {
        id: "ghost".into(),
        area: wb::DockArea::Right,
        order: 9,
        size: 100.0,
        visible: true,
    });
    let skipped = a.host.ws.apply_layout(&layout);
    assert!(skipped.iter().any(|m| m.contains("ghost")));
    assert!(!a.host.ws.tabs.is_empty());
}

#[test]
fn layout_core_save_load_round_trip() {
    let dir = std::env::temp_dir().join("workbench-rs-test");
    let _ = std::fs::create_dir_all(&dir);
    let mut a = builder()
        .with_layout_path(dir.join("roundtrip.json"))
        .build()
        .unwrap();
    let ui = serde_json::json!({ "adapter": "test" });
    let dock = serde_json::json!({ "center": { "panel_name": "StackPanel" } });
    assert_eq!(a.save_layout(ui.clone(), Some(dock.clone())), Ok(true));
    assert_eq!(a.save_layout(ui, Some(dock)), Ok(false), "an unchanged layout isn't rewritten");
    let mut b = builder()
        .with_layout_path(dir.join("roundtrip.json"))
        .build()
        .unwrap();
    let restored = b.load_layout().expect("layout restored");
    assert!(restored.ui.is_some());
    assert_eq!(restored.ui.unwrap()["adapter"], "test");
    // The dock blob rides along untouched: the core never parses it.
    let dock = restored.dock.expect("dock layout restored");
    assert_eq!(dock["center"]["panel_name"], "StackPanel");
}

// ===================== Phase 2: async commands and unified invocation results ==========

struct AsyncTestWb;

impl wb::Workbench for AsyncTestWb {
    fn id(&self) -> wb::WorkbenchId {
        wb::WorkbenchId::new("wb-async-test")
    }
    fn init(&self, reg: &mut wb::Registry) {
        reg.register_command(wb::CommandDef::sync("t.ping", "Sync", |_c, _a| {
            wb::CommandResult::done()
        }));
        reg.register_command(wb::CommandDef::async_command("t.async", "Test Async", |_ctx| {
            Ok(wb::AsyncSpec {
                title: "Test async".into(),
                cancellable: true,
                input: Box::new(()),
                job: Box::new(|task: wb::TaskCtx| {
                    Box::pin(async move {
                        for i in 0..5u32 {
                            task.check_cancelled()?;
                            task.report(Some(i as f32 / 5.0), "Step");
                            async_io::Timer::after(std::time::Duration::from_millis(20)).await;
                        }
                        Ok(None)
                    })
                }),
            })
        }));
        reg.register_command(wb::CommandDef::async_command(
            "t.async_long",
            "Cancellable Async",
            |_ctx| {
                Ok(wb::AsyncSpec {
                    title: "Cancellable async".into(),
                    cancellable: true,
                    input: Box::new(()),
                    job: Box::new(|task: wb::TaskCtx| {
                        Box::pin(async move {
                            for i in 0..100u32 {
                                task.check_cancelled()?;
                                task.report(Some(i as f32 / 100.0), "Long task");
                                async_io::Timer::after(std::time::Duration::from_millis(50)).await;
                            }
                            Ok(None)
                        })
                    }),
                })
            },
        ));
    }
}

fn async_app() -> AppRuntime {
    WorkbenchAppBuilder::new("test.async", "Async Test Product")
        .with_workbench(AsyncTestWb)
        .with_layout_path(std::env::temp_dir().join("workbench-rs-test").join("layout-async.json"))
        .build()
        .expect("assembly failed")
}

/// Pump frame_tick until no task is running and all I/O has landed.
fn pump(app: &mut AppRuntime, timeout: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        app.frame_tick(0.01);
        if !app.host.tasks.all().any(|t| !t.status.is_terminal()) && app.pending_io() == 0 {
            return true;
        }
        if std::time::Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn phase2_async_command_completes_and_records_final_state() {
    let mut a = async_app();
    a.frame_tick(0.0);
    let inv = a.execute_command_tracked("t.async", &wb::CommandArgs::default());
    assert!(inv.is_ok());
    let task_id = inv.task_id.expect("an async invocation should return a task handle");
    assert!(inv.record.status == wb::InvocationStatus::Running);
    assert!(pump(&mut a, std::time::Duration::from_secs(10)));
    assert_eq!(a.host.tasks.get(task_id).unwrap().status, wb::TaskStatus::Succeeded);
    assert_eq!(a.host.tasks.get(task_id).unwrap().kind, wb::TaskKind::Async);
    // The task's terminal event advanced the invocation record
    let rec = a
        .recent_invocations()
        .find(|r| r.task_id == Some(task_id))
        .expect("there should be an invocation record");
    assert_eq!(rec.status, wb::InvocationStatus::Succeeded);
    assert_eq!(rec.execution, Some(wb::CommandExecution::Async));
}

#[test]
fn phase2_async_command_cooperative_cancel() {
    let mut a = async_app();
    a.frame_tick(0.0);
    let inv = a.execute_command_tracked("t.async_long", &wb::CommandArgs::default());
    let task_id = inv.task_id.expect("task handle");
    std::thread::sleep(std::time::Duration::from_millis(120));
    a.host.tasks.request_cancel(task_id);
    assert!(pump(&mut a, std::time::Duration::from_secs(10)));
    assert_eq!(a.host.tasks.get(task_id).unwrap().status, wb::TaskStatus::Cancelled);
    let rec = a
        .recent_invocations()
        .find(|r| r.task_id == Some(task_id))
        .expect("there should be an invocation record");
    assert_eq!(rec.status, wb::InvocationStatus::Cancelled);
}

#[test]
fn phase2_executor_runs_several_async_commands_concurrently() {
    let mut a = async_app();
    a.frame_tick(0.0);
    for _ in 0..4 {
        let r = a.execute_command("t.async", &wb::CommandArgs::default());
        assert!(r.is_ok());
    }
    assert!(pump(&mut a, std::time::Duration::from_secs(20)));
    let done = a
        .host
        .tasks
        .all()
        .filter(|t| t.kind == wb::TaskKind::Async)
        .all(|t| t.status == wb::TaskStatus::Succeeded);
    assert!(done, "all concurrent async tasks should succeed");
}

#[test]
fn phase2_invocation_history_ring_capacity_and_unregistered_record() {
    let mut a = async_app();
    a.frame_tick(0.0);
    for _ in 0..105 {
        let _ = a.execute_command("t.ping", &wb::CommandArgs::default());
    }
    assert_eq!(a.recent_invocations().count(), 100, "the history should be a ring buffer");
    let inv = a.execute_command_tracked("no.such", &wb::CommandArgs::default());
    assert!(!inv.is_ok());
    assert_eq!(inv.record.status, wb::InvocationStatus::Failed);
    assert_eq!(inv.record.execution, None);
}

#[test]
fn phase2_document_revision_query() {
    let mut a = async_app();
    a.frame_tick(0.0);
    a.host
        .docs
        .register_type(wb::DocumentTypeDef {
            id: wb::DocumentTypeId::new("t.doc"),
            title: "T".into(),
            extensions: vec!["tx".into()],
            create_default: || Box::new(0u32),
            serialize: |_| Ok(vec![]),
            deserialize: |_| Ok(Box::new(0u32)),
            format: None,
            open_view: None,
            undo_hooks: None,
            prepare_save: None,
            on_saved: None,
            on_open: None,
            source: None,
        })
        .unwrap();
    let id = a.host.docs.create(&wb::DocumentTypeId::new("t.doc"), "d").unwrap();
    assert_eq!(a.host.docs.revision(id), Some(0));
    a.host.docs.edit::<u32>(id, "Change", true, |v| *v += 1).unwrap();
    assert_eq!(a.host.docs.revision(id), Some(1));
    assert_eq!(a.host.docs.revision(wb::DocumentId(4242)), None, "no such document");
}

// ===================== RibbonBar（design.md §7） =====================

struct RibbonWb;

impl wb::Workbench for RibbonWb {
    fn id(&self) -> wb::WorkbenchId {
        wb::WorkbenchId::new("wb-ribbon")
    }
    fn init(&self, reg: &mut wb::Registry) {
        // Explicit tabs: Home (merged with the platform default) + Tools
        reg.add_ribbon_tab(
            wb::RibbonTab::new("app.home", "Home")
                .from_source("wb-ribbon")
                .groups(vec![
                    wb::ToolbarGroup::new("r.file", "File").items(vec![
                        wb::ToolbarItem::command("app.new_document"),
                    ]),
                    wb::ToolbarGroup::new("r.edit", "Edit").items(vec![
                        wb::ToolbarItem::command("app.undo"),
                    ]),
                ]),
        );
        reg.add_ribbon_tab(
            wb::RibbonTab::new("wb.tools", "Tools")
                .groups(vec![
                    wb::ToolbarGroup::new("r.demo", "Demo").items(vec![
                        wb::ToolbarItem::command("test.cmd"),
                    ]),
                ]),
        );
        // Legacy group → default tab
        reg.add_toolbar_group(
            wb::ToolbarGroup::new("r.legacy", "Legacy")
                .from_source("wb-ribbon")
                .items(vec![wb::ToolbarItem::command("test.cmd")]),
        );
    }
}

fn ribbon_app() -> AppRuntime {
    WorkbenchAppBuilder::new("test.ribbon", "Ribbon Test Product")
        .with_workbench(RibbonWb)
        .with_workbench(TestWb)
        .with_layout_path(std::env::temp_dir().join("workbench-rs-test").join("layout-rb.json"))
        .build()
        .expect("assembly failed")
}

#[test]
fn ribbon_tab_merging_and_legacy_compatibility() {
    let a = ribbon_app();
    let ws = &a.host.ws;
    assert!(ws.ribbon.iter().any(|t| t.id.0 == "app.home"));
    assert!(ws.ribbon.iter().any(|t| t.id.0 == "wb.tools"));
    let home = ws.ribbon.iter().find(|t| t.id.0 == "app.home").unwrap();
    let ids: Vec<&str> = home.groups.iter().map(|g| g.id.0.as_str()).collect();
    // Legacy groups merge into the default tab; the platform's "View" group takes the legacy
    // path too
    assert!(ids.contains(&"r.legacy"), "groups: {ids:?}");
    assert!(ids.contains(&"app.window"), "groups: {ids:?}");
    // The Home tab is active by default
    assert_eq!(ws.active_ribbon_tab, "app.home");
}

#[test]
fn ribbon_default_tab_is_configurable() {
    let a = WorkbenchAppBuilder::new("test.ribbon.default", "Ribbon Default")
        .with_workbench(RibbonWb)
        .with_workbench(TestWb)
        .with_layout_path(std::env::temp_dir().join("workbench-rs-test").join("layout-rd.json"))
        .with_default_ribbon_tab("wb.tools")
        .build()
        .expect("assembly failed");
    assert_eq!(a.host.ws.active_ribbon_tab, "wb.tools");
    let b = WorkbenchAppBuilder::new("test.ribbon.missing", "Ribbon Missing")
        .with_workbench(RibbonWb)
        .with_workbench(TestWb)
        .with_layout_path(std::env::temp_dir().join("workbench-rs-test").join("layout-rm.json"))
        .with_default_ribbon_tab("ghost.tab")
        .build()
        .expect("assembly failed");
    assert_eq!(b.host.ws.active_ribbon_tab, "app.home");
}

struct OrderWb;

impl wb::Workbench for OrderWb {
    fn id(&self) -> wb::WorkbenchId {
        wb::WorkbenchId::new("wb-order")
    }
    fn init(&self, reg: &mut wb::Registry) {
        for (id, title) in [("wb.zeta", "Zeta"), ("wb.alpha", "Alpha"), ("wb.mid", "Mid")] {
            reg.add_ribbon_tab(
                wb::RibbonTab::new(id, title).groups(vec![wb::ToolbarGroup::new(
                    format!("{id}.grp"),
                    title,
                )
                .items(vec![wb::ToolbarItem::command("test.cmd")])]),
            );
        }
    }
}

struct LegacyHomeWb;

impl wb::Workbench for LegacyHomeWb {
    fn id(&self) -> wb::WorkbenchId {
        wb::WorkbenchId::new("wb-legacy-home")
    }
    fn init(&self, reg: &mut wb::Registry) {
        reg.add_toolbar_group(
            wb::ToolbarGroup::new("legacy.only", "Legacy")
                .items(vec![wb::ToolbarItem::command("test.cmd")]),
        );
    }
}

#[test]
fn ribbon_tab_order_pins_home_first_and_follows_product_order() {
    let runtime = WorkbenchAppBuilder::new("test.ribbon.order", "Ribbon Order")
        .with_workbench(RibbonWb)
        .with_workbench(OrderWb)
        .with_layout_path(std::env::temp_dir().join("workbench-rs-test").join("layout-ro.json"))
        .with_ribbon_tab_order(["wb.alpha", "wb.mid"])
        .build()
        .expect("assembly failed");
    let ids: Vec<&str> = runtime
        .host
        .ws
        .ribbon
        .iter()
        .map(|t| t.id.0.as_str())
        .collect();
    assert_eq!(
        ids,
        vec!["app.home", "wb.alpha", "wb.mid", "wb.tools", "wb.zeta"],
        "Home leads, product order follows, unlisted tabs keep registration order"
    );
}

#[test]
fn home_tab_is_pinned_first_even_when_created_from_legacy_groups() {
    let runtime = WorkbenchAppBuilder::new("test.ribbon.legacyhome", "Legacy Home")
        .with_workbench(OrderWb)
        .with_workbench(LegacyHomeWb)
        .with_layout_path(std::env::temp_dir().join("workbench-rs-test").join("layout-lh.json"))
        .build()
        .expect("assembly failed");
    let ids: Vec<&str> = runtime
        .host
        .ws
        .ribbon
        .iter()
        .map(|t| t.id.0.as_str())
        .collect();
    assert_eq!(ids, vec!["app.home", "wb.zeta", "wb.alpha", "wb.mid"]);
}

#[test]
fn ribbon_active_tab_switch_and_layout_persistence() {
    let mut a = ribbon_app();
    {
        let ws = &mut a.host.ws;
        ws.set_active_ribbon_tab("wb.tools");
        assert_eq!(ws.active_ribbon_tab, "wb.tools");
        let saved = ws.save_layout();
        assert_eq!(saved.ribbon_active_tab.as_deref(), Some("wb.tools"));
        // An injected unregistered tab → falls back to the first tab with a diagnostic (§6.5)
        let mut saved2 = ws.save_layout();
        saved2.ribbon_active_tab = Some("ghost.tab".to_string());
        let skipped = ws.apply_layout(&saved2);
        assert!(skipped.iter().any(|m| m.contains("ghost.tab")));
        assert_eq!(ws.active_ribbon_tab, "app.home", "falls back to the first tab");
        // Normal restore
        let skipped = ws.apply_layout(&saved);
        assert!(skipped.is_empty());
        assert_eq!(ws.active_ribbon_tab, "wb.tools");
    }
}

/// A storage provider in memory, standing in for OPFS / a cloud store.
#[derive(Default)]
struct MemoryStorage {
    files: std::sync::Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
    dirs: std::sync::Mutex<std::collections::BTreeSet<String>>,
    /// Keys writes fail on.
    refused: std::sync::Mutex<Vec<String>>,
}

impl MemoryStorage {
    fn with_files(files: &[&str]) -> Self {
        let storage = Self::default();
        for key in files {
            storage.files.lock().unwrap().insert(key.to_string(), Vec::new());
        }
        storage
    }
}

impl wb::StorageProvider for MemoryStorage {
    fn label(&self) -> &str {
        "Memory"
    }
    fn read(&self, key: &str) -> wb::StorageFuture<Vec<u8>> {
        let file = self.files.lock().unwrap().get(key).cloned();
        Box::pin(std::future::ready(file.ok_or_else(|| "No such file".to_string())))
    }
    fn write(&self, key: &str, bytes: Vec<u8>) -> wb::StorageFuture<()> {
        if self.refused.lock().unwrap().iter().any(|refused| refused == key) {
            return Box::pin(std::future::ready(Err("Refused".to_string())));
        }
        self.files.lock().unwrap().insert(key.to_string(), bytes);
        Box::pin(std::future::ready(Ok(())))
    }
    fn inspect(&self, key: &str) -> wb::StorageFuture<Option<wb::FileStamp>> {
        let file = self.files.lock().unwrap().get(key).cloned();
        Box::pin(std::future::ready(Ok(
            file.map(|bytes| wb::FileStamp::from_bytes(&bytes, false)),
        )))
    }
    fn digest(&self, key: &str) -> wb::StorageFuture<[u8; 32]> {
        let file = self.files.lock().unwrap().get(key).cloned();
        Box::pin(std::future::ready(
            file.map(|bytes| wb::storage::sha256(&bytes))
                .ok_or_else(|| "No such file".to_string()),
        ))
    }
    fn list(&self, dir: &str) -> wb::StorageFuture<Vec<wb::Entry>> {
        let prefix = if dir.is_empty() { String::new() } else { format!("{dir}/") };
        let dirs = self.dirs.lock().unwrap();
        let mut listing = std::collections::BTreeMap::new();
        for key in self.files.lock().unwrap().keys().chain(dirs.iter()) {
            let Some(rest) = key.strip_prefix(&prefix).filter(|rest| !rest.is_empty()) else {
                continue;
            };
            let (name, is_dir) = match rest.split_once('/') {
                Some((first, _)) => (first, true),
                None => (rest, dirs.contains(key)),
            };
            let key = wb::storage::join_key(dir, name);
            listing.insert(name.to_string(), wb::Entry { key, name: name.to_string(), is_dir });
        }
        Box::pin(std::future::ready(Ok(listing.into_values().collect())))
    }
    fn create_dir(&self, key: &str) -> wb::StorageFuture<()> {
        self.dirs.lock().unwrap().insert(key.to_string());
        Box::pin(std::future::ready(Ok(())))
    }
}

#[test]
fn storage_save_through_provider_and_reopen() {
    let memory = Arc::new(MemoryStorage::default());
    let mut app = builder().with_storage("mem", memory.clone()).build().expect("assembly failed");
    let doc = app.host.docs.create(&wb::DocumentTypeId::new("test.shapes"), "Untitled").unwrap();
    app.host.docs.commit(doc, "edit", true, Box::new(TestDoc)).unwrap();

    let location = wb::Location::new("mem", "projects/part.shapes");
    let started = workbench_core::platform_cmds::save_document(
        &mut wb::CommandCtx::new(&mut app),
        doc,
        Some(location.clone()),
    );
    assert!(started.is_ok());
    assert!(app.host.docs.get(doc).unwrap().dirty, "still unsaved until the write completes");
    settle(&mut app);
    assert!(memory.files.lock().unwrap().contains_key("projects/part.shapes"));
    let saved = app.host.docs.get(doc).unwrap();
    assert_eq!(saved.title, "part");
    assert_eq!(saved.location.as_ref(), Some(&location));
    assert!(!saved.dirty);

    let mut ctx = wb::CommandCtx::new(&mut app);
    workbench_core::platform_cmds::open_document(&mut ctx, location.clone());
    settle(&mut app);
    let opened = app.host.docs.active().expect("the opened document becomes active");
    // Opening a file that is already open focuses the existing document
    // instead of adding a second tab that would save over the first.
    assert_eq!(opened.id, doc);
    assert_eq!(opened.location.as_ref(), Some(&location));
}

#[test]
fn a_save_refuses_a_file_changed_outside_the_document() {
    let memory = Arc::new(MemoryStorage::default());
    let mut app = builder()
        .with_storage("mem", memory.clone())
        .build()
        .expect("assembly failed");
    let doc = app
        .host
        .docs
        .create(&wb::DocumentTypeId::new("test.shapes"), "Untitled")
        .unwrap();
    app.host
        .docs
        .commit(doc, "edit", true, Box::new(TestDoc))
        .unwrap();
    let location = wb::Location::new("mem", "projects/part.shapes");
    workbench_core::platform_cmds::save_document(
        &mut wb::CommandCtx::new(&mut app),
        doc,
        Some(location.clone()),
    );
    settle(&mut app);

    // Another program replaces the file while the document is open.
    memory
        .files
        .lock()
        .unwrap()
        .insert("projects/part.shapes".into(), b"other".to_vec());
    app.host
        .docs
        .commit(doc, "edit again", true, Box::new(TestDoc))
        .unwrap();
    workbench_core::platform_cmds::save_document(
        &mut wb::CommandCtx::new(&mut app),
        doc,
        None,
    );
    settle(&mut app);
    assert_eq!(app.host.ws.dialog, Some(wb::PlatformDialog::FileChanged));
    assert!(app.host.ws.file_conflict.is_some());
    assert_eq!(
        memory.files.lock().unwrap()["projects/part.shapes"],
        b"other",
        "nothing was written"
    );

    // Cancel writes nothing and leaves the document ready for another save.
    app.execute_command("app.save_conflict.cancel", &Default::default());
    assert!(app.host.ws.file_conflict.is_none());
    assert!(!app.host.docs.is_saving(doc));

    // Overwrite replaces the outside content.
    app.host
        .docs
        .commit(doc, "edit once more", true, Box::new(TestDoc))
        .unwrap();
    workbench_core::platform_cmds::save_document(
        &mut wb::CommandCtx::new(&mut app),
        doc,
        None,
    );
    settle(&mut app);
    assert!(app.host.ws.file_conflict.is_some());
    app.execute_command("app.save_conflict.overwrite", &Default::default());
    settle(&mut app);
    assert_ne!(
        memory.files.lock().unwrap()["projects/part.shapes"],
        b"other",
        "the overwrite replaced the outside content"
    );
}

#[test]
fn revert_drops_unsaved_changes_and_cleans_the_document() {
    let memory = Arc::new(MemoryStorage::default());
    let mut app = builder()
        .with_storage("mem", memory.clone())
        .build()
        .expect("assembly failed");
    let doc = app
        .host
        .docs
        .create(&wb::DocumentTypeId::new("test.shapes"), "Untitled")
        .unwrap();
    app.host
        .docs
        .commit(doc, "edit", true, Box::new(TestDoc))
        .unwrap();
    let location = wb::Location::new("mem", "projects/part.shapes");
    workbench_core::platform_cmds::save_document(
        &mut wb::CommandCtx::new(&mut app),
        doc,
        Some(location),
    );
    settle(&mut app);
    app.host
        .docs
        .commit(doc, "unsaved edit", true, Box::new(TestDoc))
        .unwrap();
    app.host.docs.set_active(Some(doc));
    assert!(app.host.docs.get(doc).unwrap().dirty);

    app.execute_command("app.revert_document", &Default::default());
    settle(&mut app);
    assert!(!app.host.docs.get(doc).unwrap().dirty);
}

#[test]
fn autosave_keeps_same_titled_documents_apart() {
    let dir = std::env::temp_dir().join(format!(
        "workbench-rs-autosave-same-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let mut app = workbench_core::WorkbenchAppBuilder::new("test.product", "Test Product")
        .with_workbench(TestWb)
        .with_layout_path(dir.join("layout.json"))
        .build()
        .expect("assembly failed");
    for key in app.state().keys("autosave/") {
        app.state().remove(&key);
    }
    let a = app
        .host
        .docs
        .create(&wb::DocumentTypeId::new("test.shapes"), "Same")
        .unwrap();
    let b = app
        .host
        .docs
        .create(&wb::DocumentTypeId::new("test.shapes"), "Same")
        .unwrap();
    app.host
        .docs
        .commit(a, "edit", true, Box::new(TestDoc))
        .unwrap();
    app.host
        .docs
        .commit(b, "edit", true, Box::new(TestDoc))
        .unwrap();
    assert_eq!(app.autosave_now().unwrap(), 2);
    let content: Vec<String> = app
        .state()
        .keys("autosave/")
        .into_iter()
        .filter(|key| !key.ends_with(".json"))
        .collect();
    assert_eq!(content.len(), 2, "one autosave per document: {content:?}");
    for key in app.state().keys("autosave/") {
        app.state().remove(&key);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn opening_a_locked_design_is_read_only() {
    let dir = std::env::temp_dir().join(format!(
        "workbench-rs-locked-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("part.shapes");
    std::fs::write(&file, b"x").unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let info = product_kit::design_lock::LockInfo {
        pid: 999_999,
        opened_at: now,
        refreshed_at: now,
        computer: "other".into(),
        user: "other".into(),
        app_version: "0".into(),
    };
    let lock = product_kit::design_lock::lock_path(&file);
    std::fs::write(&lock, serde_json::to_vec(&info).unwrap()).unwrap();

    let mut app = builder().build().expect("assembly failed");
    workbench_core::platform_cmds::open_document(
        &mut wb::CommandCtx::new(&mut app),
        wb::Location::local(&file),
    );
    settle(&mut app);
    let doc = app
        .host
        .docs
        .docs()
        .find(|doc| {
            doc.location
                .as_ref()
                .is_some_and(|location| location.same_file(&wb::Location::local(&file)))
        })
        .expect("the locked design opened");
    assert!(doc.read_only);
    assert!(
        app.host
            .docs
            .edit::<TestDoc>(doc.id, "edit", true, |_| {})
            .is_err(),
        "a read-only document refuses edits"
    );
    // The other app's lock is untouched.
    assert!(std::fs::read(&lock).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn recent_files_record_open_and_clear() {
    let dir = std::env::temp_dir().join(format!(
        "workbench-rs-recent-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let first = dir.join("first.shapes");
    let second = dir.join("second.shapes");
    std::fs::write(&first, b"").unwrap();
    std::fs::write(&second, b"").unwrap();

    let mut app = builder().build().expect("assembly failed");
    app.execute_command("app.recent.clear", &Default::default());
    workbench_core::platform_cmds::open_document(
        &mut wb::CommandCtx::new(&mut app),
        wb::Location::local(&first),
    );
    settle(&mut app);
    let recent = workbench_core::platform_cmds::recent_files(&app.host.settings);
    assert!(
        recent.iter().any(|path| path == &first.to_string_lossy().into_owned()),
        "the opened file is recent: {recent:?}"
    );

    app.execute_command(
        "app.open_recent",
        &wb::CommandArgs::new().with("path", second.to_string_lossy().into_owned()),
    );
    settle(&mut app);
    assert!(
        app.host
            .docs
            .docs()
            .any(|doc| doc.location.as_ref().is_some_and(|location| {
                location.same_file(&wb::Location::local(&second))
            })),
        "the recent command opens the path"
    );

    app.execute_command("app.recent.clear", &Default::default());
    assert!(workbench_core::platform_cmds::recent_files(&app.host.settings).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn storage_unregistered_provider_logs_error() {
    let mut app = app();
    workbench_core::platform_cmds::open_document(
        &mut wb::CommandCtx::new(&mut app),
        wb::Location::new("nowhere", "a.shapes"),
    );
    settle(&mut app);
    assert!(!app.host.docs.docs().any(|d| d.location.is_some()));
    assert!(app
        .host
        .log
        .entries()
        .any(|e| e.message.contains("no `nowhere` storage")));
}

#[test]
fn autosave_recovers_after_crash_and_clears_after_clean_exit() {
    let dir = std::env::temp_dir().join(format!("workbench-rs-autosave-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let session = || builder().with_layout_path(dir.join("layout.json")).build().unwrap();

    // Session 1 autosaves a dirty document, then crashes: no clean-exit marker.
    let mut a = session();
    let doc = a.host.docs.create(&wb::DocumentTypeId::new("test.shapes"), "Draft").unwrap();
    a.host.docs.commit(doc, "edit", true, Box::new(TestDoc)).unwrap();
    assert_eq!(a.autosave_now(), Ok(1));
    let state = a.state().clone();
    drop(a);
    state.remove("autosave/session.clean");

    // Session 2 recovers it (dirty, no file), autosaves again, exits cleanly.
    let mut b = session();
    let recovered: Vec<_> = b.host.docs.docs().filter(|d| d.title == "[Recovered] Draft").collect();
    assert_eq!(recovered.len(), 1);
    assert!(recovered[0].dirty && recovered[0].location.is_none());
    assert_eq!(b.autosave_now(), Ok(1));
    drop(b);

    // Session 3 follows a clean exit: nothing is recovered, and session 2's
    // autosave is cleared rather than kept for some later crash.
    let c = session();
    assert!(!c.host.docs.docs().any(|d| d.title.starts_with("[Recovered]")));
    assert!(c.state().keys("autosave/").is_empty());
    assert!(
        c.state().read("autosave/session.clean").is_none(),
        "the clean-exit marker is consumed at startup"
    );
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- File format versions ----

/// A file's version and text: files are `v<N>:<text>`.
fn versioned_parts(bytes: &[u8]) -> Result<(u32, String), String> {
    let text = String::from_utf8_lossy(bytes);
    let (version, body) = text.split_once(':').ok_or("Not a versioned file")?;
    let version = version.trim_start_matches('v').parse().map_err(|_| "Bad version")?;
    Ok((version, body.to_string()))
}

fn upgrade_1_to_2(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let (_, body) = versioned_parts(&bytes)?;
    Ok(format!("v2:{body} (upgraded)").into_bytes())
}

/// A document type whose files reached version 2 in this build.
struct VersionedWb;

impl wb::Workbench for VersionedWb {
    fn id(&self) -> wb::WorkbenchId {
        wb::WorkbenchId::new("wb-versioned")
    }
    fn init(&self, reg: &mut wb::Registry) {
        reg.register_document_type(wb::DocumentTypeDef {
            id: wb::DocumentTypeId::new("test.versioned"),
            title: "Versioned".to_string(),
            extensions: vec!["vers".to_string()],
            create_default: || Box::new(String::new()),
            serialize: |content| {
                let text = content.as_any().downcast_ref::<String>().unwrap();
                Ok(format!("v2:{text}").into_bytes())
            },
            deserialize: |bytes| Ok(Box::new(versioned_parts(bytes)?.1)),
            format: Some(wb::DocumentFormat {
                oldest: 1,
                upgrades: &[upgrade_1_to_2],
                version_of: |bytes| versioned_parts(bytes).map(|(version, _)| version),
            }),
            open_view: None,
            undo_hooks: None,
            prepare_save: None,
            on_saved: None,
            on_open: None,
            source: None,
        });
    }
}

fn empty_dir(test: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("workbench-rs-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn open_and_pump(app: &mut AppRuntime, location: &wb::Location) {
    workbench_core::platform_cmds::open_document(&mut wb::CommandCtx::new(app), location.clone());
    settle(app);
}

fn save_and_pump(app: &mut AppRuntime, doc: wb::DocumentId) {
    let started = workbench_core::platform_cmds::save_document(
        &mut wb::CommandCtx::new(app),
        doc,
        None,
    );
    assert!(started.is_ok());
    settle(app);
}

#[test]
fn saving_an_upgraded_local_file_keeps_the_original_beside_it() {
    let dir = empty_dir("upgrade");
    let files = dir.join("files");
    std::fs::create_dir_all(&files).unwrap();
    let file = files.join("part.vers");
    std::fs::write(&file, b"v1:data").unwrap();
    let mut app = builder()
        .with_workbench(VersionedWb)
        .with_layout_path(dir.join("state").join("layout.json"))
        .build()
        .unwrap();

    open_and_pump(&mut app, &wb::Location::local(&file));
    let doc = app.host.docs.active().expect("the file opens");
    assert_eq!(doc.upgraded_from, Some(1));
    assert!(!doc.dirty, "opening is not an edit");
    let id = doc.id;
    assert_eq!(app.host.docs.read::<String, _>(id, Clone::clone).as_deref(), Some("data (upgraded)"));
    assert_eq!(std::fs::read(&file).unwrap(), b"v1:data", "opening leaves the file as it was");

    save_and_pump(&mut app, id);
    assert_eq!(std::fs::read(&file).unwrap(), b"v2:data (upgraded)");
    let kept = files.join("part.v1.vers");
    assert_eq!(std::fs::read(&kept).unwrap(), b"v1:data");

    // Later saves have nothing older to keep, and overwrite only the file.
    app.host.docs.edit::<String>(id, "edit", true, |text| text.push('!')).unwrap();
    save_and_pump(&mut app, id);
    assert_eq!(std::fs::read(&file).unwrap(), b"v2:data (upgraded)!");
    assert_eq!(std::fs::read(&kept).unwrap(), b"v1:data");

    let mut names: Vec<_> = std::fs::read_dir(&files)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["part.v1.vers", "part.vers"], "no temporary files stay behind");
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_is_not_replaced_when_its_old_version_cannot_be_kept() {
    let memory = Arc::new(MemoryStorage::default());
    memory.files.lock().unwrap().insert("part.vers".to_string(), b"v1:data".to_vec());
    memory.refused.lock().unwrap().push("part.v1.vers".to_string());
    let mut app = builder()
        .with_workbench(VersionedWb)
        .with_storage("mem", memory.clone())
        .build()
        .unwrap();

    open_and_pump(&mut app, &wb::Location::new("mem", "part.vers"));
    let id = app.host.docs.active().expect("the file opens").id;
    save_and_pump(&mut app, id);
    assert_eq!(memory.files.lock().unwrap()["part.vers"], b"v1:data");
    assert_eq!(app.host.docs.get(id).unwrap().upgraded_from, Some(1));
    assert!(logged(&app, "Failed to write mem:part.v1.vers"));

    // Once the copy can be made, the same save goes through.
    memory.refused.lock().unwrap().clear();
    save_and_pump(&mut app, id);
    let files = memory.files.lock().unwrap();
    assert_eq!(files["part.vers"], b"v2:data (upgraded)");
    assert_eq!(files["part.v1.vers"], b"v1:data");
}

#[test]
fn a_file_from_a_newer_build_is_refused_and_left_alone() {
    let memory = Arc::new(MemoryStorage::default());
    memory.files.lock().unwrap().insert("part.vers".to_string(), b"v9:data".to_vec());
    let mut app = builder()
        .with_workbench(VersionedWb)
        .with_storage("mem", memory.clone())
        .build()
        .unwrap();

    open_and_pump(&mut app, &wb::Location::new("mem", "part.vers"));
    assert!(!app.host.docs.docs().any(|doc| doc.location.is_some()));
    assert!(logged(&app, "update the application"));
    assert_eq!(memory.files.lock().unwrap()["part.vers"], b"v9:data");
}

#[test]
fn autosaves_upgrade_on_recovery_and_unreadable_ones_are_kept() {
    let dir = empty_dir("autosave-versions");
    let session = || {
        builder()
            .with_workbench(VersionedWb)
            .with_layout_path(dir.join("layout.json"))
            .build()
            .unwrap()
    };

    // A crashed session's autosaves: one older than this build, one newer.
    let state = session().state().clone();
    state.remove("autosave/session.clean");
    let put = |name: &str, content: &[u8]| {
        state.write(&format!("autosave/{name}_.vers"), content).unwrap();
        let meta = serde_json::json!({ "title": name }).to_string();
        state.write(&format!("autosave/{name}_.json"), meta.as_bytes()).unwrap();
    };
    put("old", b"v1:data");
    put("newer", b"v9:data");

    let app = session();
    let recovered: Vec<_> = app
        .host
        .docs
        .docs()
        .filter(|doc| doc.title.starts_with("[Recovered]"))
        .collect();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].title, "[Recovered] old");
    assert!(recovered[0].dirty);
    let text = app.host.docs.read::<String, _>(recovered[0].id, Clone::clone);
    assert_eq!(text.as_deref(), Some("data (upgraded)"));
    assert!(logged(&app, "update the application"));
    assert_eq!(
        app.state().keys("autosave/"),
        ["autosave/newer_.json", "autosave/newer_.vers"],
        "what was recovered is gone; what could not be stays",
    );
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_layout_from_a_newer_build_falls_back_to_the_default() {
    let dir = empty_dir("layout-version");
    let mut app = builder().with_layout_path(dir.join("layout.json")).build().unwrap();
    app.save_layout(serde_json::json!({}), None).unwrap();
    let saved = app.state().read("layout.json").unwrap();
    let mut layout: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(layout["version"], wb::LAYOUT_VERSION);

    layout["version"] = (wb::LAYOUT_VERSION + 1).into();
    app.state().write("layout.json", layout.to_string().as_bytes()).unwrap();
    assert!(app.load_layout().is_none());
    assert!(logged(&app, "newer format"));
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- Entitlements ----

/// The product's answer, which can change while the app runs.
#[derive(Default)]
struct FeatureSwitch(std::sync::Mutex<Vec<String>>);

impl FeatureSwitch {
    fn set(&self, allowed: &[&str]) {
        *self.0.lock().unwrap() = allowed.iter().map(ToString::to_string).collect();
    }
}

impl wb::Entitlements for FeatureSwitch {
    fn allows(&self, feature: &str) -> bool {
        self.0.lock().unwrap().iter().any(|allowed| allowed == feature)
    }
    fn refusal(&self, feature: &str) -> String {
        format!("{feature} needs an upgrade")
    }
}

/// One ordinary command and one behind a feature.
struct GatedWb;

impl wb::Workbench for GatedWb {
    fn id(&self) -> wb::WorkbenchId {
        wb::WorkbenchId::new("wb-gated")
    }
    fn init(&self, reg: &mut wb::Registry) {
        reg.register_command(wb::CommandDef::sync("test.open", "Open", |_ctx, _args| {
            wb::CommandResult::done()
        }));
        reg.register_command(
            wb::CommandDef::sync("test.gated", "Gated", |_ctx, _args| {
                wb::CommandResult::done_with("ran")
            })
            .requires("pro.export"),
        );
        reg.register_view(
            wb::ViewDef::new("test.gated_view", "Gated View", false, || Box::new(TestView))
                .requires("pro.view"),
        );
        reg.register_panel(
            wb::PanelDef::new(
                "test.gated_panel",
                "Gated Panel",
                wb::DockArea::Right,
                200.0,
                0,
                || Box::new(TestView),
            )
            .requires("pro.panel"),
        );
    }
}

#[test]
fn a_command_behind_a_feature_follows_the_product_answer() {
    let switch = Arc::new(FeatureSwitch::default());
    let mut app = gated_builder(switch.clone())
        .build()
        .unwrap();
    let args = wb::CommandArgs::default();

    assert!(app.is_enabled("test.open"), "commands without a requirement are unaffected");
    assert!(!app.is_enabled("test.gated"));
    assert!(matches!(
        app.execute_command("test.gated", &args),
        wb::CommandResult::Failed { error } if error == "pro.export needs an upgrade"
    ));
    assert!(logged(&app, "pro.export needs an upgrade"));

    // An activation while the app runs takes effect without a restart.
    switch.set(&["pro.export"]);
    assert!(app.is_enabled("test.gated"));
    assert!(app.execute_command("test.gated", &args).is_ok());
    assert!(app.host.allows("pro.export"));
    assert!(!app.host.allows("pro.import"));
}

#[test]
fn without_entitlements_every_feature_is_allowed() {
    let mut app = builder().with_workbench(GatedWb).build().unwrap();
    assert!(panel_visible(&app, "test.gated_panel"));
    wb::CommandCtx::new(&mut app).open_view("test.gated_view", false).unwrap();
    assert!(app.is_enabled("test.gated"));
    assert!(app.execute_command("test.gated", &wb::CommandArgs::default()).is_ok());
    assert!(app.host.allows("anything"));
}

fn gated_builder(entitlements: Arc<dyn wb::Entitlements>) -> WorkbenchAppBuilder {
    builder().with_workbench(GatedWb).with_entitlements(entitlements)
}

/// A runtime with the gated items, starting with the given features allowed.
fn gated_app(switch: &Arc<FeatureSwitch>, allowed: &[&str]) -> AppRuntime {
    switch.set(allowed);
    let mut app = gated_builder(switch.clone())
        .build()
        .unwrap();
    settle(&mut app);
    app
}

/// One tick, then until the checks and I/O it started have finished.
fn settle(app: &mut AppRuntime) {
    app.frame_tick(0.0);
    assert!(pump(app, std::time::Duration::from_secs(5)));
}

fn panel_visible(app: &AppRuntime, id: &str) -> bool {
    app.host.ws.panels.iter().any(|panel| panel.id.0 == id && panel.visible)
}

fn tab_open(app: &AppRuntime, type_id: &str) -> bool {
    app.host.ws.tabs.iter().any(|tab| tab.type_id.0 == type_id)
}

const TOGGLE_GATED_PANEL: &str = "app.toggle_panel.test.gated_panel";

#[test]
fn a_view_behind_a_feature_opens_only_when_allowed() {
    let switch = Arc::new(FeatureSwitch::default());
    let mut app = gated_app(&switch, &[]);

    let refused = wb::CommandCtx::new(&mut app).open_view("test.gated_view", false);
    assert_eq!(refused, Err("pro.view needs an upgrade".to_string()));
    assert!(!tab_open(&app, "test.gated_view"));

    switch.set(&["pro.view"]);
    wb::CommandCtx::new(&mut app).open_view("test.gated_view", false).unwrap();
    assert!(tab_open(&app, "test.gated_view"));
}

#[test]
fn a_panel_behind_a_feature_starts_hidden_and_its_toggle_follows() {
    let switch = Arc::new(FeatureSwitch::default());
    let mut app = gated_app(&switch, &[]);

    assert!(!panel_visible(&app, "test.gated_panel"));
    assert!(!app.is_enabled(TOGGLE_GATED_PANEL));
    assert!(matches!(
        app.execute_command(TOGGLE_GATED_PANEL, &wb::CommandArgs::default()),
        wb::CommandResult::Failed { error } if error == "pro.panel needs an upgrade"
    ));
    let direct = wb::CommandCtx::new(&mut app).toggle_panel("test.gated_panel");
    assert_eq!(direct, Err("pro.panel needs an upgrade".to_string()));
    assert!(!panel_visible(&app, "test.gated_panel"));

    switch.set(&["pro.panel"]);
    assert!(app.is_enabled(TOGGLE_GATED_PANEL));
    wb::CommandCtx::new(&mut app).toggle_panel("test.gated_panel").unwrap();
    assert!(panel_visible(&app, "test.gated_panel"));
}

#[test]
fn gaining_a_feature_asks_for_one_redraw() {
    let switch = Arc::new(FeatureSwitch::default());
    let mut app = gated_app(&switch, &[]);
    assert!(!app.frame_tick(0.0), "nothing changed");

    switch.set(&["pro.export"]);
    assert!(app.frame_tick(0.0), "the disabled controls need redrawing");
    assert!(!app.frame_tick(0.0), "once is enough");
    assert!(logged(&app, "The available features changed"));
}

#[test]
fn a_feature_lost_before_the_first_check_ends_closes_what_it_gated() {
    let switch = Arc::new(FeatureSwitch::default());
    switch.set(&["pro.view", "pro.panel"]);
    let mut app = gated_builder(switch.clone())
        .build()
        .unwrap();
    let doc = app.host.docs.create(&wb::DocumentTypeId::new("test.shapes"), "Draft").unwrap();
    app.host.docs.commit(doc, "edit", true, Box::new(TestDoc)).unwrap();
    wb::CommandCtx::new(&mut app).open_view("test.gated_view", false).unwrap();
    assert!(panel_visible(&app, "test.gated_panel"));

    switch.set(&[]);
    assert!(app.frame_tick(0.0));
    assert!(!tab_open(&app, "test.gated_view"));
    assert!(!panel_visible(&app, "test.gated_panel"));
    assert!(logged(&app, "pro.view needs an upgrade"));
    assert!(logged(&app, "pro.panel needs an upgrade"));
    assert!(app.host.docs.get(doc).is_some_and(|doc| doc.dirty), "the document is untouched");
}

#[test]
fn a_restored_layout_cannot_bring_back_what_is_not_allowed() {
    let dir = empty_dir("entitlements-layout");
    let switch = Arc::new(FeatureSwitch::default());
    let session = || {
        gated_builder(switch.clone())
            .with_layout_path(dir.join("layout.json"))
            .build()
            .unwrap()
    };

    switch.set(&["pro.view", "pro.panel"]);
    let mut licensed = session();
    wb::CommandCtx::new(&mut licensed).open_view("test.gated_view", false).unwrap();
    licensed.save_layout(serde_json::json!({}), None).unwrap();
    drop(licensed);

    switch.set(&[]);
    let mut expired = session();
    assert!(expired.load_layout().is_some());
    assert!(!tab_open(&expired, "test.gated_view"));
    assert!(!panel_visible(&expired, "test.gated_panel"));
    drop(expired);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- Refreshing entitlements ----

/// A product whose answers come from its server.
#[derive(Default)]
struct Subscription {
    active: std::sync::Mutex<Vec<String>>,
    on_server: std::sync::Mutex<Vec<String>>,
    offline: std::sync::atomic::AtomicBool,
    checks: AtomicU32,
}

impl Subscription {
    fn sell(&self, features: &[&str]) {
        *self.on_server.lock().unwrap() = features.iter().map(ToString::to_string).collect();
    }
    /// The plan the product remembers from its last check.
    fn remember(&self, features: &[&str]) {
        *self.active.lock().unwrap() = features.iter().map(ToString::to_string).collect();
    }
    fn checks(&self) -> u32 {
        self.checks.load(Ordering::SeqCst)
    }
}

impl wb::Entitlements for Subscription {
    fn allows(&self, feature: &str) -> bool {
        self.active.lock().unwrap().iter().any(|active| active == feature)
    }
    fn refresh(self: Arc<Self>) -> wb::BoxFuture<Result<(), String>> {
        Box::pin(async move {
            self.checks.fetch_add(1, Ordering::SeqCst);
            if self.offline.load(Ordering::SeqCst) {
                return Err("offline".to_string());
            }
            *self.active.lock().unwrap() = self.on_server.lock().unwrap().clone();
            Ok(())
        })
    }
}

fn logged(app: &AppRuntime, text: &str) -> bool {
    app.host.log.entries().any(|entry| entry.message.contains(text))
}

#[test]
fn a_plan_bought_in_the_browser_applies_when_the_user_comes_back() {
    let subscription = Arc::new(Subscription::default());
    let mut app = gated_builder(subscription.clone()).build().unwrap();
    settle(&mut app);
    assert_eq!(subscription.checks(), 1, "startup checks");
    assert!(!app.is_enabled("test.gated"));

    wb::CommandCtx::new(&mut app).open_purchase_page("https://example.test/upgrade");
    assert_eq!(app.host.ws.url_to_open.as_deref(), Some("https://example.test/upgrade"));

    // Back before the payment reached the product's server.
    app.window_activated();
    settle(&mut app);
    assert_eq!(subscription.checks(), 2, "a return is not held back by the gap");
    assert!(!app.is_enabled("test.gated"));

    app.frame_tick(4.0);
    settle(&mut app);
    assert_eq!(subscription.checks(), 3, "it keeps checking");

    subscription.sell(&["pro.export"]);
    app.frame_tick(4.0);
    settle(&mut app);
    assert!(app.is_enabled("test.gated"), "no restart needed");
    assert!(logged(&app, "The available features changed"));

    let checks = subscription.checks();
    app.frame_tick(4.0);
    settle(&mut app);
    assert_eq!(subscription.checks(), checks, "nothing left to wait for");
}

#[test]
fn a_failed_refresh_keeps_the_answers_and_only_the_user_hears_of_it() {
    let subscription = Arc::new(Subscription::default());
    subscription.sell(&["pro.export"]);
    let mut app = gated_builder(subscription.clone()).build().unwrap();
    settle(&mut app);
    assert!(app.is_enabled("test.gated"));

    subscription.offline.store(true, Ordering::SeqCst);
    subscription.sell(&[]);
    app.frame_tick(30.0);
    app.window_activated();
    settle(&mut app);
    assert_eq!(subscription.checks(), 2);
    assert!(app.is_enabled("test.gated"), "a lost connection takes nothing away");
    assert!(!logged(&app, "Could not refresh"), "the routine check stays quiet");

    let args = wb::CommandArgs::default();
    assert!(app.execute_command("app.license.refresh", &args).is_ok());
    settle(&mut app);
    assert!(logged(&app, "Could not refresh the license: offline"));
    assert!(app.is_enabled("test.gated"));

    subscription.offline.store(false, Ordering::SeqCst);
    subscription.sell(&["pro.export"]);
    assert!(!logged(&app, "up to date"));
    assert!(app.execute_command("app.license.refresh", &args).is_ok());
    settle(&mut app);
    assert!(logged(&app, "The license is up to date"));
}

/// Answers every poll the same way.
struct TestAccount {
    user_code: Option<String>,
    expires_in: u64,
    answer: wb::PollResult,
}

impl TestAccount {
    /// Signs in at once.
    fn instant() -> Arc<Self> {
        Arc::new(Self {
            user_code: Some("CODE".into()),
            expires_in: 600,
            answer: wb::PollResult::Success(wb::AccountUser {
                id: "u1".into(),
                name: "Test User".into(),
                email: None,
            }),
        })
    }

    /// Waits on a page the platform has to open.
    fn browser(expires_in: u64) -> Arc<Self> {
        Arc::new(Self { user_code: None, expires_in, answer: wb::PollResult::Pending })
    }
}

impl wb::AccountService for TestAccount {
    fn begin_login(&self) -> Result<wb::DeviceAuthRequest, String> {
        Ok(wb::DeviceAuthRequest {
            user_code: self.user_code.clone(),
            verification_uri: "https://example.test/sign-in".into(),
            expires_in: self.expires_in,
            interval: 0,
        })
    }
    fn poll(&self) -> Result<wb::PollResult, String> {
        Ok(self.answer.clone())
    }
    fn logout(&self) {}
    fn current_user(&self) -> Option<wb::AccountUser> {
        None
    }
}

/// Ticks until the sign-in reaches the phase `reached` looks for.
fn wait_for_sign_in(app: &mut AppRuntime, reached: impl Fn(&wb::AccountPhase) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !reached(&app.host.ws.account) {
        assert!(std::time::Instant::now() < deadline, "the sign-in never got there");
        app.frame_tick(0.0);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn signing_in_and_out_fetches_the_answers_for_the_new_user() {
    let subscription = Arc::new(Subscription::default());
    let mut app = gated_builder(subscription.clone())
        .with_account(TestAccount::instant())
        .build()
        .unwrap();
    settle(&mut app);
    let args = wb::CommandArgs::default();

    assert!(app.execute_command("app.account.login", &args).is_ok());
    wait_for_sign_in(&mut app, |phase| matches!(phase, wb::AccountPhase::LoggedIn(_)));
    settle(&mut app);
    assert_eq!(subscription.checks(), 2);

    assert!(app.execute_command("app.account.logout", &args).is_ok());
    settle(&mut app);
    assert_eq!(subscription.checks(), 3);
}

#[test]
fn a_lost_feature_stays_until_the_next_launch() {
    let dir = empty_dir("entitlements-grace");
    let subscription = Arc::new(Subscription::default());
    subscription.remember(&["pro.view", "pro.panel", "pro.export"]);
    subscription.sell(&["pro.view", "pro.panel", "pro.export"]);
    let session = || {
        gated_builder(subscription.clone())
            .with_layout_path(dir.join("layout.json"))
            .build()
            .unwrap()
    };

    let mut first = session();
    settle(&mut first);
    wb::CommandCtx::new(&mut first).open_view("test.gated_view", false).unwrap();
    assert!(first.is_enabled("test.gated"));
    assert!(panel_visible(&first, "test.gated_panel"));

    subscription.sell(&[]);
    first.frame_tick(1800.0);
    settle(&mut first);
    assert_eq!(subscription.checks(), 2, "the routine check found the lapse");
    first.frame_tick(0.0);
    assert!(first.is_enabled("test.gated"));
    assert!(tab_open(&first, "test.gated_view"));
    assert!(panel_visible(&first, "test.gated_panel"));
    first.save_layout(serde_json::json!({}), None).unwrap();
    drop(first);

    let mut next = session();
    assert!(next.load_layout().is_some());
    settle(&mut next);
    assert!(!next.is_enabled("test.gated"));
    assert!(!tab_open(&next, "test.gated_view"));
    assert!(!panel_visible(&next, "test.gated_panel"));
    drop(next);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_plan_that_lapsed_between_launches_ends_with_the_startup_check() {
    let subscription = Arc::new(Subscription::default());
    subscription.remember(&["pro.export"]);
    let mut app = gated_builder(subscription.clone()).build().unwrap();
    assert!(app.is_enabled("test.gated"), "the cached plan, until the check ends");
    settle(&mut app);
    assert!(!app.is_enabled("test.gated"));
}

#[test]
fn offline_at_launch_keeps_the_cached_plan_for_the_session() {
    let subscription = Arc::new(Subscription::default());
    subscription.remember(&["pro.export"]);
    subscription.offline.store(true, Ordering::SeqCst);
    let mut app = gated_builder(subscription.clone()).build().unwrap();
    settle(&mut app);
    app.frame_tick(0.0);
    assert!(app.is_enabled("test.gated"));

    subscription.offline.store(false, Ordering::SeqCst);
    app.frame_tick(1800.0);
    settle(&mut app);
    assert_eq!(subscription.checks(), 2);
    assert!(app.is_enabled("test.gated"), "the lapse is found mid-session");
}

/// Runs the sign-in command until the platform shows it as pending.
fn pending_sign_in(service: Arc<dyn wb::AccountService>) -> AppRuntime {
    let mut app = builder().with_account(service).build().unwrap();
    assert!(app.execute_command("app.account.login", &wb::CommandArgs::default()).is_ok());
    wait_for_sign_in(&mut app, |phase| matches!(phase, wb::AccountPhase::Pending(_)));
    app
}

#[test]
fn a_sign_in_with_nothing_to_type_opens_the_browser() {
    let mut app = pending_sign_in(TestAccount::browser(600));
    assert_eq!(app.host.ws.url_to_open.as_deref(), Some("https://example.test/sign-in"));
    assert!(app.execute_command("app.account.cancel_login", &wb::CommandArgs::default()).is_ok());
}

#[test]
fn a_sign_in_with_a_code_to_type_leaves_the_browser_alone() {
    let app = pending_sign_in(TestAccount::instant());
    assert_eq!(app.host.ws.url_to_open, None);
}

#[test]
fn a_sign_in_nobody_finishes_expires() {
    let mut app = pending_sign_in(TestAccount::browser(0));
    wait_for_sign_in(&mut app, |phase| matches!(phase, wb::AccountPhase::Failed(_)));
    assert_eq!(
        app.host.ws.account,
        wb::AccountPhase::Failed("The sign-in request has expired".to_string())
    );
}

#[test]
fn signing_out_ends_the_grace() {
    let subscription = Arc::new(Subscription::default());
    subscription.sell(&["pro.export"]);
    let mut app = gated_builder(subscription.clone())
        .with_account(TestAccount::instant())
        .build()
        .unwrap();
    settle(&mut app);
    app.frame_tick(0.0);
    assert!(app.is_enabled("test.gated"));

    subscription.sell(&[]);
    assert!(app.execute_command("app.account.logout", &wb::CommandArgs::default()).is_ok());
    settle(&mut app);
    assert!(!app.is_enabled("test.gated"));
}

#[test]
fn refresh_license_is_offered_only_when_the_product_limits_features() {
    let help_has_it = |app: &AppRuntime| {
        app.host.ws.ribbon_groups()
            .filter(|group| group.id.0 == "app.help")
            .flat_map(|group| &group.items)
            .any(|item| item.command.0 == "app.license.refresh")
    };
    let mut plain = app();
    assert!(plain.command_title("app.license.refresh").is_none());
    assert!(!help_has_it(&plain));
    plain.window_activated();
    assert_eq!(plain.pending_io(), 0, "nothing to fetch");

    let subscription = Arc::new(Subscription::default());
    let limited = gated_builder(subscription.clone()).build().unwrap();
    assert!(limited.is_enabled("app.license.refresh"));
    assert!(help_has_it(&limited));
}

// ---- Settings ----

#[test]
fn settings_open_as_a_dialog_from_the_view_group() {
    let mut app = app();
    assert_eq!(app.host.ws.dialog, None);
    assert!(app.is_enabled("app.settings.open"));
    assert!(app.execute_command("app.settings.open", &wb::CommandArgs::default()).is_ok());
    assert_eq!(app.host.ws.dialog, Some(wb::PlatformDialog::Settings));

    let view_group = app.host.ws.ribbon_groups()
        .find(|group| group.id.0 == "app.window")
        .expect("the View group");
    assert_eq!(view_group.items.last().unwrap().command.0, "app.settings.open");
}

// ---- Commands & Shortcuts ----

#[test]
fn the_command_listing_shows_what_the_user_can_run() {
    let mut app = app();
    assert!(app.execute_command("app.shortcuts.open", &wb::CommandArgs::default()).is_ok());
    assert_eq!(app.host.ws.dialog, Some(wb::PlatformDialog::Shortcuts));

    let mut tools = wb::ToolbarGroup::new("test.tools", "Tools");
    tools.items = vec![
        wb::ToolbarItem::labeled("test.counter", "Split Main")
            .split(vec![wb::ToolbarItem::labeled("app.undo", "Split Entry")]),
        wb::ToolbarItem::labeled("app.redo", "Menu Button")
            .menu(vec![wb::ToolbarItem::labeled("app.close_active_view", "Menu Entry")]),
        wb::ToolbarItem::labeled("test.cmd", "Combo Box").combo(),
        wb::ToolbarItem::labeled("test.counter", "Shown Twice"),
        wb::ToolbarItem::labeled("no.such.command", "Unregistered"),
    ];
    let mut tab = wb::RibbonTab::new("test.tab", "Test Tab");
    tab.groups.push(tools);
    app.host.ws.ribbon.push(tab);

    let listing = app.command_listing();
    let row = |label: &str| listing.iter().find(|row| row.label == label);
    let keys = |label: &str, group: &str, hotkey: Option<&str>| {
        let found = row(label).unwrap_or_else(|| panic!("{label} is listed"));
        assert_eq!(found.group, group, "{label}");
        assert_eq!(found.hotkey.as_deref(), hotkey, "{label}");
    };

    keys("About", "Help", None);
    keys("Split Main", "Tools", None);
    keys("Split Entry", "Tools", Some("Ctrl+Z"));
    keys("Menu Entry", "Tools", Some("Ctrl+W"));
    keys("Test Command", "Other", Some("Ctrl+T"));
    keys("Redo", "Other", Some("Ctrl+Y"));

    for hidden in [
        "Menu Button",
        "Combo Box",
        "Shown Twice",
        "Unregistered",
        "Change Setting",
        "Collapse/Expand Ribbon",
    ] {
        assert!(row(hidden).is_none(), "{hidden} is not listed");
    }

    let collapsible = builder().ribbon_collapse_enabled(true).build().unwrap();
    let listing = collapsible.command_listing();
    let collapse = listing.iter().find(|row| row.label == "Collapse/Expand Ribbon");
    assert_eq!(collapse.unwrap().hotkey.as_deref(), Some("Ctrl+F1"));

    // Command search: label/id matching and the empty result.
    let hits = app.search_commands("split", 10);
    assert!(
        hits.iter().any(|row| row.id == "test.counter" && row.label == "Split Main"),
        "a label match is found: {hits:?}"
    );
    let hits = app.search_commands("app.close_active_view", 10);
    assert_eq!(
        hits.first().map(|row| row.id.as_str()),
        Some("app.close_active_view"),
        "an id match is ranked first"
    );
    assert!(app.search_commands("no-such-needle", 10).is_empty());
}

#[test]
fn a_repaint_request_makes_one_tick_report_changed() {
    let mut app = app();
    app.frame_tick(0.0);
    app.frame_tick(0.0);
    app.host.ws.repaint_requested = true;
    assert!(app.frame_tick(0.0), "the request produces a redraw tick");
    assert!(!app.frame_tick(0.0), "the request is consumed once");
}

#[test]
fn hotkeys_wait_while_a_modal_overlay_is_open() {
    let mut app = app();
    let hotkey = wb::Hotkey::parse("Ctrl+T").unwrap();
    assert!(app.press_hotkey(hotkey));
    assert!(!app.press_hotkey(wb::Hotkey::parse("Ctrl+Shift+T").unwrap()), "bound to nothing");

    assert!(app.execute_command("app.about", &wb::CommandArgs::default()).is_ok());
    assert_eq!(app.host.ws.dialog, Some(wb::PlatformDialog::About));
    assert!(!app.press_hotkey(hotkey));

    app.host.ws.dialog = None;
    assert!(app.press_hotkey(hotkey));
}

#[test]
fn autosave_writes_a_document_only_when_it_changed() {
    let dir = empty_dir("autosave-unchanged");
    let mut app = builder().with_layout_path(dir.join("layout.json")).build().unwrap();
    let doc = app.host.docs.create(&wb::DocumentTypeId::new("test.shapes"), "Draft").unwrap();
    app.host.docs.commit(doc, "edit", true, Box::new(TestDoc)).unwrap();
    let written = |app: &AppRuntime| app.state().keys("autosave/");

    assert_eq!(app.autosave_now(), Ok(1));
    assert!(!written(&app).is_empty());

    for key in written(&app) {
        app.state().remove(&key);
    }
    assert_eq!(app.autosave_now(), Ok(1), "it still counts");
    assert!(written(&app).is_empty(), "nothing new to write");

    app.host.docs.commit(doc, "edit", true, Box::new(TestDoc)).unwrap();
    assert_eq!(app.autosave_now(), Ok(1));
    assert!(!written(&app).is_empty());
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- Closing with unsaved work ----

fn unsaved_doc(app: &mut AppRuntime, title: &str) -> wb::DocumentId {
    let doc = app.host.docs.create(&wb::DocumentTypeId::new("test.shapes"), title).unwrap();
    app.host.docs.commit(doc, "edit", true, Box::new(TestDoc)).unwrap();
    doc
}

fn app_on(memory: &Arc<MemoryStorage>) -> AppRuntime {
    builder().with_storage("mem", memory.clone()).build().unwrap()
}

fn tie_to_file(app: &mut AppRuntime, doc: wb::DocumentId, key: &str) {
    app.host.docs.get_mut(doc).unwrap().location = Some(wb::Location::new("mem", key));
}

fn save_all(app: &mut AppRuntime) {
    workbench_core::platform_cmds::save_all_and_close(&mut wb::CommandCtx::new(app));
    settle(app);
}

#[test]
fn a_window_with_nothing_unsaved_closes_without_asking() {
    let mut app = app();
    assert!(app.request_close());
    assert_eq!(app.host.ws.dialog, None);
}

#[test]
fn closing_with_unsaved_work_asks_first() {
    let mut app = app();
    unsaved_doc(&mut app, "Draft");
    app.host.ws.text_edit = Some(wb::TextEdit::setting("ui.accent".to_string(), String::new()));
    assert!(!app.request_close());
    assert_eq!(app.host.ws.dialog, Some(wb::PlatformDialog::UnsavedChanges));
    assert!(app.host.ws.text_edit.is_none(), "nothing hides the question");
}

#[test]
fn save_all_writes_every_document_then_lets_the_window_close() {
    let memory = Arc::new(MemoryStorage::default());
    let mut app = app_on(&memory);
    let tied = unsaved_doc(&mut app, "Tied");
    tie_to_file(&mut app, tied, "tied.shapes");
    let draft = unsaved_doc(&mut app, "Draft");
    app.host.ws.dialog = Some(wb::PlatformDialog::UnsavedChanges);

    save_all(&mut app);
    assert_eq!(app.host.ws.dialog, None);
    assert!(!app.host.docs.get(tied).unwrap().dirty, "the one with a file is written first");
    assert!(app.host.ws.file_picker.is_some(), "and the draft asks where to go");
    assert!(!app.host.ws.close_approved);

    app.finish_file_dialog(Some(wb::Location::new("mem", "draft.shapes")));
    settle(&mut app);
    assert!(!app.host.docs.get(draft).unwrap().dirty);
    assert!(app.host.ws.close_approved);
    assert!(memory.files.lock().unwrap().contains_key("tied.shapes"));
    assert!(memory.files.lock().unwrap().contains_key("draft.shapes"));
}

#[test]
fn cancelling_the_file_dialog_keeps_the_app_open() {
    let memory = Arc::new(MemoryStorage::default());
    let mut app = app_on(&memory);
    let draft = unsaved_doc(&mut app, "Draft");
    save_all(&mut app);
    app.finish_file_dialog(None);
    settle(&mut app);
    assert!(!app.host.ws.close_approved);
    assert!(app.host.docs.get(draft).unwrap().dirty);
}

#[test]
fn a_failed_save_keeps_the_app_open_and_stops_there() {
    let memory = Arc::new(MemoryStorage::default());
    memory.refused.lock().unwrap().push("first.shapes".to_string());
    let mut app = app_on(&memory);
    let first = unsaved_doc(&mut app, "First");
    tie_to_file(&mut app, first, "first.shapes");
    let second = unsaved_doc(&mut app, "Second");
    tie_to_file(&mut app, second, "second.shapes");

    save_all(&mut app);
    assert!(!app.host.ws.close_approved);
    assert!(app.host.docs.get(first).unwrap().dirty);
    assert!(app.host.docs.get(second).unwrap().dirty, "it stopped at the failure");
    assert!(logged(&app, "Refused"));
}

#[test]
fn an_edit_during_the_saves_is_asked_about_again() {
    let memory = Arc::new(MemoryStorage::default());
    let mut app = app_on(&memory);
    let draft = unsaved_doc(&mut app, "Draft");
    save_all(&mut app);
    app.finish_file_dialog(Some(wb::Location::new("mem", "draft.shapes")));
    app.host.docs.commit(draft, "edit", true, Box::new(TestDoc)).unwrap();
    settle(&mut app);
    assert!(!app.host.ws.close_approved);
    assert_eq!(app.host.ws.dialog, Some(wb::PlatformDialog::UnsavedChanges));
}

#[test]
fn closing_waits_for_a_file_dialog_in_flight() {
    let memory = Arc::new(MemoryStorage::default());
    let mut app = app_on(&memory);
    unsaved_doc(&mut app, "Draft");
    save_all(&mut app);
    assert!(app.host.ws.file_picker.is_some());
    assert!(!app.request_close());
    assert_eq!(app.host.ws.dialog, None);
}

// ---- Diagnostics ----

const SEND_CRASH_REPORTS: &str = "diagnostics.send_crash_reports";

#[derive(Default)]
struct RecordingReporter(std::sync::Mutex<Vec<(String, String)>>);

impl wb::CrashReporter for RecordingReporter {
    fn send(&self, name: &str, report: &str) -> Result<(), String> {
        self.0.lock().unwrap().push((name.to_string(), report.to_string()));
        Ok(())
    }
}

#[test]
fn crash_reports_are_sent_only_once_the_user_agrees() {
    let dir = empty_dir("crash-consent");
    let reporter = Arc::new(RecordingReporter::default());
    let session = || {
        builder()
            .with_layout_path(dir.join("layout.json"))
            .with_crash_reporter(reporter.clone())
            .build()
            .unwrap()
    };
    let app = session();
    assert!(app.host.setting_specs.iter().any(|spec| spec.key == SEND_CRASH_REPORTS));
    assert!(!app.host.settings.get_bool(SEND_CRASH_REPORTS, true), "off by default");
    let state = app.state().clone();
    state.write("crashes/crash-1.txt", b"first").unwrap();
    drop(app);

    let mut app = session();
    settle(&mut app);
    assert!(reporter.0.lock().unwrap().is_empty(), "nothing leaves without consent");
    app.host.settings.set(SEND_CRASH_REPORTS, serde_json::json!(true)).unwrap();
    state.write("crashes/crash-2.txt", b"second").unwrap();
    drop(app);

    let mut app = session();
    settle(&mut app);
    assert_eq!(
        *reporter.0.lock().unwrap(),
        [("crash-2.txt".to_string(), "second".to_string())],
        "only what is new since the last launch",
    );
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn no_crash_reporter_means_no_setting_for_one() {
    let app = app();
    assert!(!app.host.setting_specs.iter().any(|spec| spec.key == SEND_CRASH_REPORTS));
}

#[test]
fn only_the_newest_crash_reports_are_kept() {
    let dir = empty_dir("crash-retention");
    let session = || builder().with_layout_path(dir.join("layout.json")).build().unwrap();
    let state = session().state().clone();
    for n in 0..25 {
        state.write(&format!("crashes/crash-{n:02}.txt"), b"report").unwrap();
    }
    drop(session());
    let left = state.keys("crashes/");
    assert_eq!(left.len(), 20);
    assert_eq!(left[0], "crashes/crash-05.txt");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_diagnostics_report_gathers_what_support_needs() {
    let dir = empty_dir("diagnostics-report");
    let mut app = builder().with_layout_path(dir.join("layout.json")).build().unwrap();
    app.host.log.warn("a warning for support");
    app.host.docs.create(&wb::DocumentTypeId::new("test.shapes"), "Draft").unwrap();
    app.state().write("crashes/crash-1.txt", b"what the crash said").unwrap();

    let report = wb::CommandCtx::new(&mut app).diagnostics_report();
    assert!(report.starts_with("Test Product"), "{report}");
    assert!(report.contains(wb::VERSION), "{report}");
    assert!(report.contains(std::env::consts::OS), "{report}");
    assert!(report.contains("Documents: 1 open"), "{report}");
    assert!(report.contains("ui.locale"), "{report}");
    assert!(report.contains("a warning for support"), "{report}");
    assert!(report.contains("crash-1.txt") && report.contains("what the crash said"), "{report}");
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_diagnostics_writes_the_report_where_the_user_picks() {
    let memory = Arc::new(MemoryStorage::default());
    let mut app = builder().with_storage("mem", memory.clone()).build().unwrap();
    app.execute_command("app.export_diagnostics", &wb::CommandArgs::default());
    assert!(app.host.ws.file_picker.is_some(), "the save dialog asks where");

    app.finish_file_dialog(Some(wb::Location::new("mem", "support/diagnostics.txt")));
    settle(&mut app);
    let text = memory.files.lock().unwrap()["support/diagnostics.txt"].clone();
    assert!(String::from_utf8(text).unwrap().starts_with("Test Product"));
}

/// The names in the open picker's listing (folders end in `/`).
fn listing(app: &AppRuntime) -> Vec<String> {
    let picker = app.host.ws.file_picker.as_ref().expect("picker open");
    let entries = picker.listing.as_ref().expect("listed").as_ref().expect("listing ok");
    entries
        .iter()
        .map(|e| if e.is_dir { format!("{}/", e.name) } else { e.name.clone() })
        .collect()
}

#[test]
fn storage_in_app_picker_open_and_save_as() {
    use workbench_core::file_picker;

    let memory = Arc::new(MemoryStorage::with_files(&[
        "projects/part.shapes",
        "projects/notes.txt",
        "top.shapes",
    ]));
    // A provider without a native dialog: open/save use the in-app picker.
    let mut app = builder().with_storage("mem", memory.clone()).build().expect("assembly failed");

    // Open: the picker lists the root, folders first, files filtered by type.
    app.execute_command("app.open_document", &wb::CommandArgs::default());
    settle(&mut app);
    assert_eq!(listing(&app), ["projects/", "top.shapes"]);
    let picker = app.host.ws.file_picker.as_ref().unwrap();
    assert_eq!(picker.sources, [("mem".to_string(), "Memory".to_string())]);
    let folder = picker.listing.as_ref().unwrap().as_ref().unwrap()[0].clone();
    file_picker::navigate(&mut wb::CommandCtx::new(&mut app), |p| p.enter(&folder));
    settle(&mut app);
    assert_eq!(listing(&app), ["part.shapes"], "notes.txt is filtered out");
    let part = wb::Location::new("mem", "projects/part.shapes");
    app.finish_file_dialog(Some(part.clone()));
    settle(&mut app);
    assert!(app.host.ws.file_picker.is_none());
    let opened = app.host.docs.active().expect("opened");
    assert_eq!((opened.title.as_str(), opened.location.as_ref()), ("part", Some(&part)));

    // Save as: a new folder through the picker's prompt command, then a
    // typed name, completed with the type's extension.
    app.execute_command("app.save_document_as", &wb::CommandArgs::default());
    settle(&mut app);
    let picker = app.host.ws.file_picker.as_ref().expect("save picker");
    assert_eq!(picker.save.as_deref(), Some("part.shapes"));
    let created = app.execute_command(
        file_picker::NEW_FOLDER,
        &wb::CommandArgs::new().with("value", "copies"),
    );
    assert!(created.is_ok(), "{created:?}");
    settle(&mut app);
    assert_eq!(listing(&app), ["copies/", "projects/", "top.shapes"]);
    let target = app.host.ws.file_picker.as_ref().unwrap().target("copy").unwrap();
    assert_eq!(target, wb::Location::new("mem", "copy.shapes"));
    app.finish_file_dialog(Some(target.clone()));
    settle(&mut app);
    assert!(memory.files.lock().unwrap().contains_key("copy.shapes"));
    assert_eq!(app.host.docs.active().unwrap().location.as_ref(), Some(&target));

    // Cancel closes the picker and runs nothing.
    app.execute_command("app.open_document", &wb::CommandArgs::default());
    settle(&mut app);
    let docs = app.host.docs.docs().count();
    app.finish_file_dialog(None);
    settle(&mut app);
    assert!(app.host.ws.file_picker.is_none());
    assert_eq!(app.host.docs.docs().count(), docs);
}
