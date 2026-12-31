//! workbench-rs platform contract layer.
//!
//! This crate defines the GUI-agnostic platform APIs: IDs, geometry, commands,
//! tasks, documents, the workspace model, and Workbench extension points.
//! Workbench modules build on this crate; one with views also uses gpui's
//! element types for their content, and never touches wgpu.
//!
//! A view's *content* is a frontend element tree, so the view contract hands
//! the frontend a type-erased element handle rather than a drawing interface;
//! see [`view::ViewInstance`].
//!
//! # Quick reference by downstream role
//!
//! | You are... | Look at |
//! |---|---|
//! | a product developer | workbench-core's WorkbenchAppBuilder and the cli module |
//! | a Workbench developer | workbench::Workbench + registry::Registry + command::CommandDef |
//! | a view/panel author | view::ViewInstance (content is a frontend element tree) |
//! | a plugin host | the workbench-rhai crate (Host API v1, layered on this crate) |

#[cfg(feature = "account")]
pub mod account;
pub mod asyncrt;
pub mod command;
pub mod command_panel;
pub mod dispatch;
pub mod documents;
pub mod geo;
pub mod ids;
pub mod i18n;
pub mod entitlements;
pub mod log;
pub mod product;
pub mod registry;
pub mod services;
pub mod settings;
pub mod state;
pub mod tasks;
pub mod view;
pub mod workbench;
pub mod workspace;

/// Platform contract version (bumped per release; the plugin Host API version
/// is managed separately — see workbench-rhai)..
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(feature = "account")]
pub use account::{
    AccountService, AccountUser, DeviceAuthRequest, PollResult, SLOW_DOWN_INTERVAL_SECS,
};
// The asset loading contract is the shared product-kit module (batch 1-4); the
// names stay so existing `wb::AssetSource` paths keep working.
pub use product_kit::assets;
pub use assets::{AssetSource, ChainedAssets, StaticAssets};
pub use asyncrt::{sleep, BoxFuture};
pub use command::{
    AsyncJob, AsyncJobFactory, AsyncSpec, AsyncStarter, BackgroundStarter, ComboState, CommandArgs,
    CommandCtx, CommandDef, CommandExecution, CommandInvocation, CommandKind, CommandResult,
    CtxSnapshot, DocSummary, Hotkey, InvocationRecord, InvocationStatus, KeyCode, SyncHandler,
};
pub use command_panel::{
    CommandButton, CommandChoice, CommandField, CommandFieldKind, CommandPanel, COMMAND_PANEL_ID,
};
pub use dispatch::{clear_dispatcher, dispatch, publish_dispatcher, Dispatcher};
pub use documents::{
    Document, DocumentContent, DocumentFormat, DocumentRef, DocumentService, DocumentTypeDef,
    FormatUpgrade, OpenHook, PendingSave, SaveHook, SaveOutcome, StableIdFn, UndoHooks, ViewRef,
};
pub use geo::{Color, Point, Rect, Size};
pub use i18n::Localizer;
pub use entitlements::Entitlements;
pub use ids::{
    CommandId, DocumentId, DocumentTypeId, PanelId, StableId, TabInstanceId, TaskId, ToolbarGroupId,
    ViewTypeId, WorkbenchId,
};
pub use log::{LogEntry, LogLevel, LogStore};
pub use product::{I18nSection, ProductProfile, ProductToml};
pub use registry::Registry;
pub use services::{
    AppServices, CommandSink, CrashReporter, FileDialogAction, FileThen, IoTask, PluginEntry,
    RuntimeStats, ServiceHost, TickHook, TickHookId, UiThen,
};
pub use settings::{load_settings, SettingKind, SettingScope, SettingSpec, Settings};
pub use state::StateStore;
// The storage contracts and the in-app picker state are the shared product-kit
// modules (batch 3-3); the names stay so existing `wb::storage` / `wb::picker`
// paths keep working.
pub use product_kit::{picker, storage};
pub use product_kit::compute::{
    ComputeEvent, ComputeOutcome, RequestId, WasmTaskPolicy, WorkerEvent, WorkerEventSink,
    WorkerJob, WorkerTaskHost,
};
pub use picker::FilePicker;
pub use storage::{Entry, FileStamp, Location, Storage, StorageFuture, StorageProvider};
pub use tasks::{
    task_channel, DocCommit, PluginResultMap, PluginRun, PluginTaskResult, PluginTaskSpec,
    ProgressHandle, TaskCtx, TaskEvent, TaskEventRx, TaskFailure, TaskInfo, TaskJob, TaskKind,
    TaskManager, TaskOutcome, TaskSession, TaskSpec, TaskStatus,
};
pub use view::ViewInstance;
pub use workbench::{boxed, Workbench};
#[cfg(feature = "account")]
pub use workspace::AccountPhase;
pub use workspace::{
    DockArea, FileConflict, ItemSize, LayoutFile, PanelDef, PanelSlot, PlatformDialog,
    RibbonItemKind, RibbonTab,
    SavedPanel, SavedTab, SendAction, SplitDirection, TabSlot, TextEdit, ToolbarGroup, ToolbarItem,
    ViewDef, ViewFactory, WorkspaceState, LAYOUT_VERSION,
};
