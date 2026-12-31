//! Platform built-in commands (design.md §12.1 document lifecycle + §12.2 undo/redo).
//!
//! Commands operate the platform through the AppServices facade and never touch the GUI;
//! hotkey bindings are registered here in one place.

use workbench_api as api;
use api::{
    CommandArgs, CommandCtx, CommandDef, CommandResult, Hotkey, KeyCode, Registry, SettingKind,
    SettingScope, SettingSpec, TextEdit,
};

pub const NEW_DOCUMENT: &str = "app.new_document";
pub const NEW_DOCUMENT_TYPE: &str = "app.new_document_type";
pub const NEW_DOCUMENT_TYPE_APPLY: &str = "app.new_document_type_apply";
pub const OPEN_DOCUMENT: &str = "app.open_document";
pub const OPEN_RECENT: &str = "app.open_recent";
pub const CLEAR_RECENT: &str = "app.recent.clear";
pub const SAVE_DOCUMENT: &str = "app.save_document";
pub const SAVE_DOCUMENT_AS: &str = "app.save_document_as";
pub const REVERT_DOCUMENT: &str = "app.revert_document";
pub const IMPORT_DOCUMENT: &str = "app.import_document";
pub const EXPORT_DOCUMENT: &str = "app.export_document";
pub const SAVE_CONFLICT_OVERWRITE: &str = "app.save_conflict.overwrite";
pub const SAVE_CONFLICT_COPY: &str = "app.save_conflict.copy";
pub const SAVE_CONFLICT_CANCEL: &str = "app.save_conflict.cancel";
pub const UNDO: &str = "app.undo";
pub const REDO: &str = "app.redo";
pub const CLOSE_ACTIVE_VIEW: &str = "app.close_active_view";
pub const OPEN_DOCUMENT_TAB: &str = "app.open_document_tab";
pub const CLOSE_DOCUMENT: &str = "app.close_document";
pub const ACTIVATE_TAB: &str = "app.activate_tab";
pub const CLOSE_TAB: &str = "app.close_tab";
pub const PROJECT_SWITCH_CONTINUE: &str = "app.project_switch.continue";
pub const PROJECT_SWITCH_CANCEL: &str = "app.project_switch.cancel";
pub const NEXT_TAB: &str = "app.next_tab";
pub const PREV_TAB: &str = "app.prev_tab";
pub const RENAME_ACTIVE_TAB: &str = "app.rename_active_tab";
pub const RENAME_ACTIVE_TAB_APPLY: &str = "app.rename_active_tab_apply";
pub const CLOSE_OTHER_TABS: &str = "app.close_other_tabs";
pub const CLOSE_ALL_TABS: &str = "app.close_all_tabs";
pub const TOGGLE_PANEL_PREFIX: &str = "app.toggle_panel.";
pub const ABOUT: &str = "app.about";
pub const EXPORT_DIAGNOSTICS: &str = "app.export_diagnostics";
pub const OPEN_SETTINGS: &str = "app.settings.open";
pub const OPEN_SHORTCUTS: &str = "app.shortcuts.open";
pub const REFRESH_LICENSE: &str = "app.license.refresh";
pub const TOGGLE_RIBBON_COLLAPSE: &str = "app.toggle_ribbon_collapse";
pub const SETTINGS_SET: &str = "app.settings.set";
pub const SETTINGS_EDIT_BEGIN: &str = "app.settings.edit_begin";
#[cfg(feature = "account")]
pub const ACCOUNT_LOGIN: &str = "app.account.login";
#[cfg(feature = "account")]
pub const ACCOUNT_CANCEL_LOGIN: &str = "app.account.cancel_login";
#[cfg(feature = "account")]
pub const ACCOUNT_LOGOUT: &str = "app.account.logout";

/// The built-in Chinese UI (`ui.locale = "zh-CN"`). The English strings at
/// the call sites are the keys (Qt tr() style): display sites call
/// `host.tr(key)`, and a key without an entry renders as written.
fn register_builtin_locales(registry: &mut Registry) {
    registry.register_locales(
        "zh-CN",
        [
            // Document lifecycle commands.
            ("New Document", "新建文档"),
            ("Open Document…", "打开文档…"),
            ("Open Document", "打开文档"),
            ("Save Document", "保存文档"),
            ("Save", "保存"),
            ("Save As…", "另存为…"),
            ("Import…", "导入…"),
            ("Export…", "导出…"),
            ("Export Diagnostics…", "导出诊断信息…"),
            ("Send crash reports", "发送崩溃报告"),
            ("Undo", "撤销"),
            ("Redo", "重做"),
            ("Close Tab", "关闭当前标签"),
            ("Collapse/Expand Ribbon", "折叠/展开 Ribbon"),
            // Plugin & settings commands.
            ("Disable Plugin", "禁用插件"),
            ("Autosave Now", "立即自动保存"),
            ("Change Setting", "修改设置"),
            ("About", "关于"),
            ("Commands & Shortcuts", "快捷键命令表"),
            ("Save your changes before closing?", "关闭前保存更改吗？"),
            ("Don't Save", "不保存"),
            ("Refresh License", "刷新许可"),
            ("Other", "其他"),
            ("Show/Hide ", "显示/隐藏 "),
            // Ribbon groups & tabs.
            ("View", "窗口"),
            ("Help", "帮助"),
            ("Home", "主页"),
            ("General", "常规"),
            ("Appearance", "外观"),
            // Panel titles.
            ("Diagnostics", "诊断"),
            ("Plugins", "插件"),
            ("Documents", "文档"),
            ("No open documents", "没有打开的文档"),
            ("Settings", "设置"),
            ("Welcome", "欢迎"),
            // Project switch and document management.
            ("Switch project with unsaved documents?", "切换到其他工程？以下文档尚未保存"),
            ("Dirty documents stay open in the document list; only the central tabs switch.",
             "未保存的文档仍会保留在文档列表中，只会切换中央标签布局。"),
            ("Switch Anyway", "仍要切换"),
            ("Continue Project Switch", "继续切换工程"),
            ("Cancel Project Switch", "取消切换工程"),
            ("Close Document", "关闭文档"),
            ("Open Document Tab", "打开文档标签"),
            ("New Document of Type…", "新建指定类型文档…"),
            ("Apply New Document of Type", "应用新建指定类型文档"),
            ("New Tab", "新建标签"),
            ("Duplicate View", "复制视图"),
            ("Split Right", "向右分屏"),
            ("Split Down", "向下分屏"),
            ("Copy View Link", "复制视图链接"),
            ("Close Other Tabs", "关闭其他标签"),
            ("Close All Tabs", "关闭所有标签"),
            ("Activate Tab", "激活标签"),
            ("Close Tab", "关闭标签"),
            // Command search palette.
            ("Type a command name or keyword", "输入命令名或关键词"),
            ("No matching commands", "没有匹配的命令"),
            ("Enter to run · Esc to cancel · Up/Down to choose",
             "Enter 运行 · Esc 取消 · ↑↓ 选择"),
            // Floating command panel (live preview value prompts).
            ("OK", "确定"),
            ("Apply", "应用"),
            ("Type a value · Enter to apply · Esc to cancel",
             "输入数值 · Enter 应用 · Esc 取消"),
            // Settings dialog rows.
            ("Language", "语言"),
            ("Theme", "主题"),
            ("Dark", "深色"),
            ("Light", "浅色"),
            ("Accent color", "强调色"),
            ("Autosave interval (s)", "自动保存间隔（秒）"),
            // Settings values / controls.
            ("On", "开"),
            ("Off", "关"),
            // Diagnostics panel.
            ("Runtime", "运行时"),
            ("Product", "产品"),
            ("(see window title)", "（见窗口标题）"),
            ("GUI backend", "GUI 后端"),
            ("(unlabeled)", "（未标注）"),
            ("Uptime", "运行时长"),
            ("s", "秒"),
            ("Frame stats", "帧统计"),
            ("ms/frame (recent ", "ms/帧（最近 "),
            ("Documents & tasks", "文档与任务"),
            ("Documents", "文档数"),
            ("Unsaved", "未保存"),
            ("Background tasks", "后台任务"),
            ("running ", "运行 "),
            (" / total ", " / 累计 "),
            ("Autosave", "自动保存"),
            ("Interval", "间隔"),
            ("s (tunable in settings.json)", "秒（settings.json 可调）"),
            ("Autosaved", "已自动保存"),
            // Plugins panel.
            ("No plugins registered", "没有已注册的插件"),
            ("Loaded", "已装载"),
            ("Disabled", "已禁用"),
            ("Rejected", "已拒绝"),
            ("Disable", "禁用"),
            // About dialog.
            ("Version", "版本"),
            ("Support", "支持"),
            ("Close", "关闭"),
            // Window-state log lines.
            ("Collapsed", "已折叠"),
            ("Expanded", "已展开"),
            // Status bar.
            ("Doc: ", "文档："),
            ("(none)", "（无）"),
            (" · rev r", " · 修订 r"),
            ("Mode: ", "模式："),
            ("Cancel", "取消"),
            // Account chip.
            ("Sign in", "登录"),
            ("Sign out", "登出"),
            ("Waiting for the browser…", "等待浏览器登录…"),
            // File picker.
            ("Open", "打开"),
            ("Overwrite", "覆盖"),
            ("New Folder", "新建文件夹"),
            ("Browser storage", "浏览器存储"),
            ("Local files", "本地文件"),
            ("Click a file to open it", "单击文件打开"),
            ("Loading…", "正在读取…"),
            ("(empty)", "（空）"),
            // Other frontend text.
            ("Edit Setting", "编辑设置"),
            ("No open views", "没有打开的视图"),
            ("Enter to save · Esc to cancel", "Enter 保存 · Esc 取消"),
        ],
    );
}

/// Built-in setting specs: the settings dialog renders rows from these and
/// `app.settings.set` validates writes against them.
fn register_builtin_settings(registry: &mut Registry) {
    // English is the source language; products can default to another one
    // through product.toml's `[i18n] default_locale`.
    registry.register_setting(SettingSpec {
        key: "ui.locale".into(),
        label: "Language".into(),
        group: "Appearance".into(),
        kind: SettingKind::Enum(vec!["en".into(), "zh-CN".into()]),
        default: serde_json::json!("en"),
        scope: SettingScope::User,
    });
    registry.register_setting(SettingSpec {
        key: "ui.theme".into(),
        label: "Theme".into(),
        group: "Appearance".into(),
        kind: SettingKind::Enum(vec!["dark".into(), "light".into()]),
        default: serde_json::json!("dark"),
        scope: SettingScope::User,
    });
    // Brand accent (`#RRGGBB`), seeded from product.toml's branding.accent at
    // build time when the product ships one.
    registry.register_setting(SettingSpec {
        key: "ui.accent".into(),
        label: "Accent color".into(),
        group: "Appearance".into(),
        kind: SettingKind::Str,
        default: serde_json::json!("#338CF2"),
        scope: SettingScope::User,
    });
    registry.register_setting(SettingSpec {
        key: "autosave.interval_secs".into(),
        label: "Autosave interval (s)".into(),
        group: "General".into(),
        kind: SettingKind::Int { min: 5, max: 3600, step: 5 },
        default: serde_json::json!(30),
        scope: SettingScope::User,
    });
    // Where the file dialogs open. Empty = the folder used last.
    registry.register_setting(SettingSpec {
        key: "files.last_folder".into(),
        label: "Last folder".into(),
        group: "Files".into(),
        kind: SettingKind::Str,
        default: serde_json::json!(""),
        scope: SettingScope::User,
    });
    registry.register_setting(SettingSpec {
        key: "files.designs_folder".into(),
        label: "Designs folder".into(),
        group: "Files".into(),
        kind: SettingKind::Str,
        default: serde_json::json!(""),
        scope: SettingScope::User,
    });
    registry.register_setting(SettingSpec {
        key: "files.exports_folder".into(),
        label: "Exports folder".into(),
        group: "Files".into(),
        kind: SettingKind::Str,
        default: serde_json::json!(""),
        scope: SettingScope::User,
    });
    // A JSON array of local paths, newest first (bounded by the recorder).
    registry.register_setting(SettingSpec {
        key: "files.recent".into(),
        label: "Recent files".into(),
        group: "Files".into(),
        kind: SettingKind::Str,
        default: serde_json::json!("[]"),
        scope: SettingScope::User,
    });
}

/// The settings key of the recent-files list (a JSON array of local paths).
const RECENT_KEY: &str = "files.recent";
/// How many recent files are kept.
const RECENT_MAX: usize = 20;

/// The recent local files, newest first.
pub fn recent_files(settings: &api::Settings) -> Vec<String> {
    serde_json::from_str(&settings.get_str(RECENT_KEY, "[]")).unwrap_or_default()
}

/// Put `path` at the front of the recent list (deduplicated, bounded).
fn record_recent(settings: &mut api::Settings, path: &str) {
    let mut recent = recent_files(settings);
    recent.retain(|entry| entry != path);
    recent.insert(0, path.to_string());
    recent.truncate(RECENT_MAX);
    if let Ok(text) = serde_json::to_string(&recent) {
        let _ = settings.set(RECENT_KEY, serde_json::Value::String(text));
    }
}

/// Remember the folder of a picked local file as the next dialog's start.
pub(crate) fn remember_folder(settings: &mut api::Settings, location: &api::Location) {
    if location.provider != api::storage::LOCAL {
        return;
    }
    let path = std::path::Path::new(&location.key);
    let folder = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let _ = settings.set(
        "files.last_folder",
        serde_json::Value::String(folder.to_string_lossy().into_owned()),
    );
}

fn all_extensions(ctx: &mut CommandCtx) -> Vec<String> {
    ctx.host()
        .docs
        .types()
        .iter()
        .flat_map(|t| t.extensions.iter().cloned())
        .collect()
}

fn preferred_view_of(ctx: &mut CommandCtx, doc_id: api::DocumentId) -> Option<api::ViewTypeId> {
    let host = ctx.host();
    let doc = host.docs.get(doc_id)?;
    let def = host.docs.type_of(&doc.type_id)?;
    let open_view = def.open_view?;
    open_view(doc.content.as_ref())
}

/// Register the platform commands. A panel's toggle command inherits its icon,
/// so the Home tab's "View" group shows the same glyph the panel header does,
/// and the feature it requires, so the toggle is disabled with the panel.
pub fn register(registry: &mut Registry, ribbon_collapse: bool) {
    // The built-in platform panels (diagnostics / plugins) are view
    // implementations, so the frontend registers them before this runs; their
    // ids therefore already appear in `registry.panels` below.

    // ---- Platform built-in settings ----
    register_builtin_settings(registry);

    // ---- Platform built-in translations (zh-CN) ----
    register_builtin_locales(registry);

    // ---- Plugin management commands ----
    registry.register_command(
        CommandDef::sync(
            "app.plugins.disable",
            "Disable Plugin",
            |ctx: &mut CommandCtx, args: &CommandArgs| {
                let Some(id) = args.get("id") else {
                    return CommandResult::failed("Missing argument: id");
                };
                match ctx.disable_plugin(id) {
                    Ok(removed) => CommandResult::done_with(format!(
                        "Disabled {id} ({} commands removed)",
                        removed.len()
                    )),
                    Err(e) => CommandResult::failed(e),
                }
            },
        ),
    );

    // ---- Autosave command ----
    registry.register_command(
        CommandDef::sync(
            "app.autosave.now",
            "Autosave Now",
            |ctx: &mut CommandCtx, _args: &CommandArgs| match ctx.autosave_now() {
                Ok(n) => CommandResult::done_with(format!("Autosaved {n} documents")),
                Err(e) => CommandResult::failed(e),
            },
        ),
    );

    // Document lifecycle commands.
    registry.register_command(
        CommandDef::sync(NEW_DOCUMENT, "New Document", |ctx: &mut CommandCtx, args: &CommandArgs| {
            // `type` names a specific document type (the welcome page offers one
            // entry per type); without it the product's default type is used.
            let wanted = args
                .get("type")
                .map(str::to_string)
                .or_else(|| ctx.host().ws.default_document_type.clone());
            let type_id = {
                let types = ctx.host().docs.types();
                wanted
                    .and_then(|id| types.iter().find(|t| t.id.0 == id).map(|t| t.id.clone()))
                    .or_else(|| types.first().map(|t| t.id.clone()))
            };
            let Some(type_id) = type_id else {
                return CommandResult::failed("The product registers no document types");
            };
            let count = ctx.host().docs.docs().count();
            let title = if count == 0 {
                "Untitled".to_string()
            } else {
                format!("Untitled {}", count + 1)
            };
            let doc_id = match ctx.host().docs.create(&type_id, &title) {
                Ok(id) => id,
                Err(e) => return CommandResult::failed(e),
            };
            ctx.host().docs.set_active(Some(doc_id));
            if let Some(vt) = preferred_view_of(ctx, doc_id) {
                if let Err(e) = ctx.open_view(vt.as_str(), true) {
                    ctx.host().log.warn(format!("Failed to open the view: {e}"));
                }
            }
            ctx.host().log.info(format!("Created document \"{title}\""));
            CommandResult::done()
        })
        .icon(crate::assets::icons::NEW)
        .hotkey(Hotkey::new(KeyCode::N).ctrl(true)),
    );

    // New document of a specific type: a prompt that lists the registered
    // document types and delegates to `app.new_document` with `type`.
    registry.register_command(
        CommandDef::sync(
            NEW_DOCUMENT_TYPE,
            "New Document of Type…",
            |ctx: &mut CommandCtx, _args: &CommandArgs| {
                let (list, default_type) = {
                    let types = ctx.host().docs.types();
                    if types.is_empty() {
                        return CommandResult::failed("The product registers no document types");
                    }
                    let list = types
                        .iter()
                        .map(|t| format!("{}={}", t.id.0, t.title))
                        .collect::<Vec<_>>()
                        .join("  ");
                    (list, types.first().map(|t| t.id.0.clone()))
                };
                let default = ctx
                    .host()
                    .ws
                    .default_document_type
                    .clone()
                    .or(default_type)
                    .unwrap_or_default();
                ctx.host().ws.text_edit = Some(TextEdit::prompt(
                    "doc_type",
                    default,
                    NEW_DOCUMENT_TYPE_APPLY,
                    format!("文档类型 id：{list}"),
                ));
                CommandResult::done()
            },
        ),
    );
    registry.register_command(
        CommandDef::sync(
            NEW_DOCUMENT_TYPE_APPLY,
            "Apply New Document of Type",
            |ctx: &mut CommandCtx, args: &CommandArgs| {
                let raw = args.get("value").map(str::trim).unwrap_or_default();
                if raw.is_empty() {
                    return CommandResult::failed("缺少文档类型 id");
                }
                if !ctx.host().docs.types().iter().any(|t| t.id.0 == raw) {
                    return CommandResult::failed(format!("未注册的文档类型：{raw}"));
                }
                ctx.run_with(NEW_DOCUMENT, CommandArgs::new().with("type", raw))
            },
        ),
    );

    // Open document
    registry.register_command(
        CommandDef::sync(OPEN_DOCUMENT, "Open Document…", |ctx: &mut CommandCtx, _args: &CommandArgs| {
            request_open_dialog(ctx);
            CommandResult::done_with("Opened the file dialog")
        })
        .icon(crate::assets::icons::OPEN)
        .hotkey(Hotkey::new(KeyCode::O).ctrl(true)),
    );
    registry.register_command(CommandDef::sync(
        OPEN_RECENT,
        "Open Recent",
        |ctx: &mut CommandCtx, args: &CommandArgs| {
            let Some(path) = args.get("path") else {
                return CommandResult::failed("Missing argument: path");
            };
            open_document(ctx, api::Location::local(path));
            CommandResult::done()
        },
    ));
    registry.register_command(CommandDef::sync(
        CLEAR_RECENT,
        "Clear Recent Files",
        |ctx: &mut CommandCtx, _args: &CommandArgs| {
            let _ = ctx
                .host()
                .settings
                .set(RECENT_KEY, serde_json::Value::String("[]".into()));
            ctx.host().log.info("Recent files cleared");
            CommandResult::done()
        },
    ));

    // Save
    registry.register_command(
        CommandDef::sync(SAVE_DOCUMENT, "Save", |ctx: &mut CommandCtx, _args: &CommandArgs| {
            let Some(doc_id) = ctx.active_document() else {
                return CommandResult::failed("No active document");
            };
            save_or_ask_then(ctx, doc_id, |_| {})
        })
        .icon(crate::assets::icons::SAVE)
        .hotkey(Hotkey::new(KeyCode::S).ctrl(true))
        .enabled_when(|snap| snap.active_document.is_some()),
    );

    // Save as
    registry.register_command(
        CommandDef::sync(SAVE_DOCUMENT_AS, "Save As…", |ctx: &mut CommandCtx, _args: &CommandArgs| {
            let Some(doc_id) = ctx.active_document() else {
                return CommandResult::failed("No active document");
            };
            request_save_as_dialog_then(ctx, doc_id, |_| {})
        })
        .hotkey(Hotkey::new(KeyCode::S).ctrl(true).shift(true))
        .enabled_when(|snap| snap.active_document.is_some()),
    );

    // Revert to Saved: drop unsaved changes and reopen the file.
    registry.register_command(
        CommandDef::sync(REVERT_DOCUMENT, "Revert to Saved", |ctx: &mut CommandCtx, _args: &CommandArgs| {
            let Some(doc) = ctx.host().docs.active() else {
                return CommandResult::failed("No active document");
            };
            let Some(location) = doc.location.clone() else {
                return CommandResult::failed("The document has no file to revert to");
            };
            let doc_id = doc.id;
            ctx.read_file(location.clone(), Box::new(move |app, bytes| {
                match bytes.and_then(|bytes| {
                    let stamp = api::FileStamp::from_bytes(&bytes, false);
                    app.host().docs.revert_bytes(doc_id, &bytes)?;
                    app.host().docs.set_file_stamp(doc_id, stamp);
                    Ok(())
                }) {
                    Ok(()) => app
                        .host()
                        .log
                        .info(format!("Reverted {location} to its saved contents")),
                    Err(e) => app.host().log.error(e),
                }
            }));
            CommandResult::done_with("Reading the saved file")
        })
        .enabled_when(|snap| snap.active_document.is_some()),
    );

    // Import / export: move a copy to or from the user's device (the browser's file chooser
    // and downloads on the web)
    registry.register_command(CommandDef::sync(
        IMPORT_DOCUMENT,
        "Import…",
        |ctx: &mut CommandCtx, _args: &CommandArgs| {
            request_import(ctx);
            CommandResult::done()
        },
    ));
    registry.register_command(
        CommandDef::sync(EXPORT_DOCUMENT, "Export…", |ctx: &mut CommandCtx, _args: &CommandArgs| {
            let Some(doc_id) = ctx.active_document() else {
                return CommandResult::failed("No active document");
            };
            request_export(ctx, doc_id)
        })
        .enabled_when(|snap| snap.active_document.is_some()),
    );
    registry.register_command(CommandDef::sync(
        SAVE_CONFLICT_OVERWRITE,
        "Overwrite the changed file",
        |ctx: &mut CommandCtx, _args: &CommandArgs| {
            let Some(conflict) = ctx.host().ws.file_conflict.take() else {
                return CommandResult::failed("No save conflict is open");
            };
            ctx.host().ws.dialog = None;
            let mut save = conflict.save;
            let then = conflict.then;
            // The user chose to replace the changed file: skip the guard.
            save.expected_stamp = None;
            ctx.write_save(save, conflict.bytes, Box::new(move |app, saved| match saved {
                Ok(location) => {
                    app.host().log.info(format!("Saved to {location}"));
                    if let Some(then) = then {
                        then(app);
                    }
                }
                Err(e) => app.host().log.error(e),
            }));
            CommandResult::done()
        },
    ));
    registry.register_command(CommandDef::sync(
        SAVE_CONFLICT_COPY,
        "Save a copy",
        |ctx: &mut CommandCtx, _args: &CommandArgs| {
            let Some(conflict) = ctx.host().ws.file_conflict.take() else {
                return CommandResult::failed("No save conflict is open");
            };
            ctx.host().ws.dialog = None;
            let doc_id = conflict.save.doc;
            let then = conflict.then;
            let _ = ctx
                .host()
                .docs
                .finish_save(conflict.save, Err("cancelled".to_string()));
            let then = move |app: &mut dyn api::AppServices| {
                if let Some(then) = then {
                    then(app);
                }
            };
            request_save_as_dialog_then(ctx, doc_id, then);
            CommandResult::done()
        },
    ));
    registry.register_command(CommandDef::sync(
        SAVE_CONFLICT_CANCEL,
        "Cancel the save",
        |ctx: &mut CommandCtx, _args: &CommandArgs| {
            if let Some(conflict) = ctx.host().ws.file_conflict.take() {
                let _ = ctx
                    .host()
                    .docs
                    .finish_save(conflict.save, Err("cancelled".to_string()));
            }
            ctx.host().ws.dialog = None;
            CommandResult::done()
        },
    ));
    crate::file_picker::register(registry);

    // Undo / redo
    registry.register_command(
        CommandDef::sync(UNDO, "Undo", |ctx: &mut CommandCtx, _args: &CommandArgs| {
            let Some(doc_id) = ctx.active_document() else {
                return CommandResult::failed("No active document");
            };
            match ctx.host().undo_document(doc_id) {
                Ok(label) => {
                    ctx.host().log.info(format!("Undid \"{label}\""));
                    CommandResult::done_with(label)
                }
                Err(e) => CommandResult::failed(e),
            }
        })
        .icon(crate::assets::icons::UNDO)
        .hotkey(Hotkey::new(KeyCode::Z).ctrl(true))
        .enabled_when(|snap| {
            snap.active_document.as_ref().map(|d| d.can_undo).unwrap_or(false)
        }),
    );

    registry.register_command(
        CommandDef::sync(REDO, "Redo", |ctx: &mut CommandCtx, _args: &CommandArgs| {
            let Some(doc_id) = ctx.active_document() else {
                return CommandResult::failed("No active document");
            };
            match ctx.host().redo_document(doc_id) {
                Ok(label) => {
                    ctx.host().log.info(format!("Redid \"{label}\""));
                    CommandResult::done_with(label)
                }
                Err(e) => CommandResult::failed(e),
            }
        })
        .icon(crate::assets::icons::REDO)
        .hotkey(Hotkey::new(KeyCode::Y).ctrl(true))
        .enabled_when(|snap| {
            snap.active_document.as_ref().map(|d| d.can_redo).unwrap_or(false)
        }),
    );

    // Close the active center tab
    registry.register_command(
        CommandDef::sync(CLOSE_ACTIVE_VIEW, "Close Tab", |ctx: &mut CommandCtx, _args: &CommandArgs| {
            match ctx.close_active_view() {
                Ok(_) => CommandResult::done(),
                Err(e) => CommandResult::failed(e),
            }
        })
        .hotkey(Hotkey::new(KeyCode::W).ctrl(true)),
    );

    // Activate an already-open document and show it in its preferred view.
    // The document panel (and command palette) use this to focus a tab.
    registry.register_command(
        CommandDef::sync(
            OPEN_DOCUMENT_TAB,
            "Open Document Tab",
            |ctx: &mut CommandCtx, args: &CommandArgs| {
                let Some(document_id) = args
                    .get("id")
                    .and_then(|raw| raw.parse::<u64>().ok())
                    .map(api::DocumentId)
                else {
                    return CommandResult::failed("Missing or invalid document id");
                };
                let view = {
                    let docs = &ctx.host().docs;
                    let Some(document) = docs.get(document_id) else {
                        return CommandResult::failed("No such document");
                    };
                    docs.type_of(&document.type_id)
                        .and_then(|def| def.open_view)
                        .and_then(|open| open(document.content.as_ref()))
                };
                ctx.host().docs.set_active(Some(document_id));
                match view {
                    Some(view) => match ctx.open_view(view.as_str(), true) {
                        Ok(()) => CommandResult::done_with("Activated document"),
                        Err(e) => CommandResult::failed(e),
                    },
                    None => CommandResult::done_with("Activated document (no default view)"),
                }
            },
        ),
    );

    // Close a document, refusing dirty work. Bound tabs close with it.
    registry.register_command(
        CommandDef::sync(
            CLOSE_DOCUMENT,
            "Close Document",
            |ctx: &mut CommandCtx, args: &CommandArgs| {
                let Some(document_id) = args
                    .get("id")
                    .and_then(|raw| raw.parse::<u64>().ok())
                    .map(api::DocumentId)
                else {
                    return CommandResult::failed("Missing or invalid document id");
                };
                let Some(document) = ctx.host().docs.get(document_id) else {
                    return CommandResult::failed("No such document");
                };
                if document.dirty {
                    return CommandResult::failed(format!(
                        "Document \"{}\" has unsaved changes; save it first",
                        document.title
                    ));
                }
                let title = document.title.clone();
                while let Some(index) = ctx
                    .host()
                    .ws
                    .tabs
                    .iter()
                    .position(|tab| tab.document == Some(document_id))
                {
                    ctx.host().ws.close_tab(index);
                }
                match ctx.host().docs.close(document_id) {
                    Some(_) => CommandResult::done_with(format!("Closed document \"{title}\"")),
                    None => CommandResult::failed("No such document"),
                }
            },
        ),
    );

    registry.register_command(
        CommandDef::sync(
            ACTIVATE_TAB,
            "Activate Tab",
            |ctx: &mut CommandCtx, args: &CommandArgs| {
                let Some(tab_id) = args
                    .get("id")
                    .and_then(|raw| raw.parse::<u64>().ok())
                    .map(api::TabInstanceId)
                else {
                    return CommandResult::failed("Missing or invalid tab id");
                };
                ctx.host().ws.activate_tab_by_instance(tab_id);
                if let Some(document) = ctx.host().ws.active_tab().and_then(|tab| tab.document) {
                    ctx.host().docs.set_active(Some(document));
                }
                CommandResult::done()
            },
        ),
    );
    registry.register_command(
        CommandDef::sync(
            CLOSE_TAB,
            "Close Tab",
            |ctx: &mut CommandCtx, args: &CommandArgs| {
                let Some(tab_id) = args
                    .get("id")
                    .and_then(|raw| raw.parse::<u64>().ok())
                    .map(api::TabInstanceId)
                else {
                    return CommandResult::failed("Missing or invalid tab id");
                };
                let index = ctx
                    .host()
                    .ws
                    .tabs
                    .iter()
                    .position(|tab| tab.instance_id == tab_id);
                match index {
                    Some(index) => {
                        ctx.host().ws.close_tab(index);
                        CommandResult::done()
                    }
                    None => CommandResult::failed("No such tab"),
                }
            },
        ),
    );
    registry.register_command(
        CommandDef::sync(
            PROJECT_SWITCH_CONTINUE,
            "Continue Project Switch",
            |ctx: &mut CommandCtx, _args: &CommandArgs| {
                match ctx.continue_project_switch() {
                    Ok(()) => CommandResult::done_with("Project layout switched"),
                    Err(e) => CommandResult::failed(e),
                }
            },
        ),
    );
    registry.register_command(
        CommandDef::sync(
            PROJECT_SWITCH_CANCEL,
            "Cancel Project Switch",
            |ctx: &mut CommandCtx, _args: &CommandArgs| {
                ctx.host().ws.pending_project_scope = None;
                ctx.host().ws.dialog = None;
                CommandResult::done()
            },
        ),
    );

    // Tab navigation / rename / bulk close.
    registry.register_command(
        CommandDef::sync(NEXT_TAB, "Next Tab", |ctx: &mut CommandCtx, _args: &CommandArgs| {
            match ctx.next_tab() {
                Ok(_) => CommandResult::done(),
                Err(e) => CommandResult::failed(e),
            }
        })
        .hotkey(Hotkey::new(KeyCode::Tab).ctrl(true)),
    );
    registry.register_command(
        CommandDef::sync(PREV_TAB, "Previous Tab", |ctx: &mut CommandCtx, _args: &CommandArgs| {
            match ctx.prev_tab() {
                Ok(_) => CommandResult::done(),
                Err(e) => CommandResult::failed(e),
            }
        })
        .hotkey(Hotkey::new(KeyCode::Tab).ctrl(true).shift(true)),
    );
    registry.register_command(
        CommandDef::sync(
            RENAME_ACTIVE_TAB,
            "Rename Tab…",
            |ctx: &mut CommandCtx, _args: &CommandArgs| {
                let seed = ctx
                    .host()
                    .ws
                    .active_tab()
                    .map(|tab| tab.title.clone())
                    .unwrap_or_default();
                ctx.host().ws.text_edit = Some(TextEdit::prompt(
                    "rename_tab",
                    seed,
                    RENAME_ACTIVE_TAB_APPLY,
                    "Tab title",
                ));
                CommandResult::done()
            },
        ),
    );
    registry.register_command(
        CommandDef::sync(
            RENAME_ACTIVE_TAB_APPLY,
            "Apply Tab Rename",
            |ctx: &mut CommandCtx, args: &CommandArgs| {
                let title = args.get("value").map(str::trim).unwrap_or_default();
                match ctx.rename_active_tab(title) {
                    Ok(_) => CommandResult::done_with(title.to_string()),
                    Err(e) => CommandResult::failed(e),
                }
            },
        ),
    );
    registry.register_command(
        CommandDef::sync(
            CLOSE_OTHER_TABS,
            "Close Other Tabs",
            |ctx: &mut CommandCtx, _args: &CommandArgs| match ctx.close_other_tabs() {
                Ok(closed) => CommandResult::done_with(format!("Closed {closed} tab(s)")),
                Err(e) => CommandResult::failed(e),
            },
        ),
    );
    registry.register_command(
        CommandDef::sync(
            CLOSE_ALL_TABS,
            "Close All Tabs",
            |ctx: &mut CommandCtx, _args: &CommandArgs| match ctx.close_all_tabs() {
                Ok(closed) => CommandResult::done_with(format!("Closed {closed} tab(s)")),
                Err(e) => CommandResult::failed(e),
            },
        ),
    );

    // Ribbon collapse toggle (Ctrl+F1, ribbon-bar.md §4.5)
    if ribbon_collapse {
        registry.register_command(
            CommandDef::sync(
                TOGGLE_RIBBON_COLLAPSE,
                "Collapse/Expand Ribbon",
                |ctx: &mut CommandCtx, _args: &CommandArgs| {
                    let host = ctx.host();
                    host.ws.ribbon_collapsed = !host.ws.ribbon_collapsed;
                    CommandResult::done_with(if host.ws.ribbon_collapsed {
                        "Collapsed"
                    } else {
                        "Expanded"
                    })
                },
            )
            .hotkey(Hotkey::new(KeyCode::F1).ctrl(true)),
        );
    }

    // Settings writes: type-checked and range-clamped against the registered spec, written and
    // persisted at once. CommandArgs is a string table; the string is parsed into a Value by
    // the spec's type, then validated.
    registry.register_command(
        CommandDef::sync(
            SETTINGS_SET,
            "Change Setting",
            |ctx: &mut CommandCtx, args: &CommandArgs| {
                let Some(key) = args.get("key") else {
                    return CommandResult::failed("Missing argument: key");
                };
                let Some(raw) = args.get("value") else {
                    return CommandResult::failed("Missing argument: value");
                };
                let host = ctx.host();
                let Some(spec) = host.setting_specs.iter().find(|s| s.key == key).cloned() else {
                    return CommandResult::failed(format!("Unregistered setting: {key}"));
                };
                let parsed = match &spec.kind {
                    SettingKind::Bool => match raw {
                        "true" => serde_json::Value::Bool(true),
                        "false" => serde_json::Value::Bool(false),
                        _ => return CommandResult::failed(format!("{raw} is not a boolean")),
                    },
                    SettingKind::Int { .. } => match raw.parse::<i64>() {
                        Ok(n) => serde_json::Value::Number(n.into()),
                        Err(_) => return CommandResult::failed(format!("{raw} is not an integer")),
                    },
                    SettingKind::Enum(_) | SettingKind::Str => {
                        serde_json::Value::String(raw.to_string())
                    }
                };
                let normalized = match spec.validate(parsed) {
                    Ok(v) => v,
                    Err(e) => return CommandResult::failed(e),
                };
                let host = ctx.host();
                match host.settings.set(&spec.key, normalized.clone()) {
                    Ok(()) => {
                        host.log.info(format!("[Settings] {} = {normalized}", spec.key));
                        CommandResult::done_with(format!("{} = {normalized}", spec.label))
                    }
                    Err(e) => CommandResult::failed(e),
                }
            },
        ),
    );

    // Settings text edit: seed the buffer from the current value and open
    // the frontend's input overlay (Enter commits via app.settings.set).
    registry.register_command(
        CommandDef::sync(
            SETTINGS_EDIT_BEGIN,
            "Edit Setting",
            |ctx: &mut CommandCtx, args: &CommandArgs| {
                let Some(key) = args.get("key") else {
                    return CommandResult::failed("Missing argument: key");
                };
                let host = ctx.host();
                let Some(spec) = host.setting_specs.iter().find(|s| s.key == key).cloned() else {
                    return CommandResult::failed(format!("Unregistered setting: {key}"));
                };
                // Free-form strings are the only editable-by-hand kind for
                // now (bool/enum/int have dedicated controls).
                if !matches!(spec.kind, SettingKind::Str) {
                    return CommandResult::failed(format!("{} is not a text setting", spec.key));
                }
                let buffer = host
                    .settings
                    .get(&spec.key)
                    .cloned()
                    .unwrap_or_else(|| spec.effective_default())
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                host.ws.text_edit = Some(api::TextEdit::setting(spec.key.clone(), buffer));
                CommandResult::done()
            },
        ),
    );

    use crate::assets::icons;
    registry.register_command(dialog_command(ABOUT, "About", icons::ABOUT, api::PlatformDialog::About));
    registry.register_command(dialog_command(
        OPEN_SETTINGS,
        "Settings",
        icons::SETTINGS,
        api::PlatformDialog::Settings,
    ));
    registry.register_command(dialog_command(
        OPEN_SHORTCUTS,
        "Commands & Shortcuts",
        icons::KEYBOARD,
        api::PlatformDialog::Shortcuts,
    ));

    // Refresh License: only for a product that limits features.
    let limits_features = registry.entitlements.is_some();
    if limits_features {
        registry.register_command(
            CommandDef::sync(
                REFRESH_LICENSE,
                "Refresh License",
                |ctx: &mut CommandCtx, _args: &CommandArgs| {
                    ctx.refresh_entitlements();
                    CommandResult::done()
                },
            )
            .icon(crate::assets::icons::REFRESH),
        );
    }

    registry.register_command(
        CommandDef::sync(
            EXPORT_DIAGNOSTICS,
            "Export Diagnostics…",
            |ctx: &mut CommandCtx, _args: &CommandArgs| {
                save_copy(ctx, "diagnostics.txt".to_string(), vec!["txt".to_string()], |ctx| {
                    Ok(ctx.diagnostics_report().into_bytes())
                })
            },
        )
        .icon(crate::assets::icons::DIAGNOSTICS),
    );

    // A show/hide command per panel + the "View" toolbar group (including the platform's own
    // panels). A plugin panel's toggle carries the panel's source so disabling the plugin removes
    // the toggle command and its View-group button with the panel.
    let panels: Vec<_> = registry
        .panels
        .iter()
        .map(|p| {
            (
                p.id.0.clone(),
                p.title.clone(),
                p.icon.clone(),
                p.requires.clone(),
                p.source.clone(),
            )
        })
        .collect();
    let mut window_group = api::ToolbarGroup::new("app.window", "View");
    for (id, title, icon, requires, source) in panels {
        let command = format!("{TOGGLE_PANEL_PREFIX}{id}");
        let mut def = CommandDef::sync(
            command.clone(),
            format!("Show/Hide {title}"),
            move |ctx: &mut CommandCtx, _args: &CommandArgs| match ctx.toggle_panel(&id) {
                Ok(_) => CommandResult::done(),
                Err(e) => CommandResult::failed(e),
            },
        );
        // The panel's own icon (wb-std/* for the platform panels, the owning
        // workbench's path for theirs) — the ribbon toggle shows it too.
        if let Some(icon) = icon {
            def = def.icon(icon);
        }
        if let Some(feature) = requires {
            def = def.requires(feature);
        }
        if let Some(source) = source {
            def = def.from_source(source);
        }
        registry.register_command(def);
        window_group.items.push(api::ToolbarItem::labeled(command, title));
    }
    window_group.items.push(api::ToolbarItem::command(OPEN_SETTINGS));
    registry.add_toolbar_group(window_group);

    // The "Help" toolbar group: the About dialog (product branding info) and what support needs.
    let mut help_group = api::ToolbarGroup::new("app.help", "Help");
    help_group
        .items
        .extend([OPEN_SHORTCUTS, ABOUT, EXPORT_DIAGNOSTICS].map(api::ToolbarItem::command));
    if limits_features {
        help_group.items.push(api::ToolbarItem::command(REFRESH_LICENSE));
    }
    registry.add_toolbar_group(help_group);
}

/// A command that opens a platform dialog, which the frontend renders.
fn dialog_command(id: &str, title: &str, icon: &str, dialog: api::PlatformDialog) -> CommandDef {
    CommandDef::sync(id, title, move |ctx: &mut CommandCtx, _args: &CommandArgs| {
        ctx.host().ws.dialog = Some(dialog);
        CommandResult::done()
    })
    .icon(icon)
}

/// Open the document at `location`: its storage provider reads the file off
/// the UI thread, then the document is decoded, made active and shown in its
/// preferred view. Failures go to the log.
pub fn open_document(ctx: &mut CommandCtx, location: api::Location) {
    read_document(ctx, location, true);
}

/// Read the document at `location` off the UI thread and add it: tied to
/// that file, or as an untied copy (`keep_file == false`: an import). A file
/// of an unknown type is refused before it is read.
fn read_document(ctx: &mut CommandCtx, location: api::Location, keep_file: bool) {
    if keep_file {
        if let Some(id) = ctx.host().docs.find_by_location(&location) {
            ctx.host().docs.set_active(Some(id));
            ctx.host()
                .log
                .info(format!("Activated {location} (already open)"));
            if let Some(vt) = preferred_view_of(ctx, id) {
                if let Err(e) = ctx.open_view(vt.as_str(), true) {
                    ctx.host().log.warn(format!("Failed to open the view: {e}"));
                }
            }
            return;
        }
    }
    if let Err(e) = ctx.host().docs.type_for(location.file_name()) {
        return ctx.host().log.error(e);
    }
    let lock_path = if keep_file && location.provider == api::storage::LOCAL {
        let path = std::path::PathBuf::from(&location.key);
        Some(std::fs::canonicalize(&path).unwrap_or(path))
    } else {
        None
    };
    let read_only = lock_path.as_deref().is_some_and(|path| {
        matches!(
            product_kit::design_lock::inspect(path),
            product_kit::design_lock::LockStatus::Live(info)
                if info.pid != std::process::id()
        )
    });
    if read_only {
        ctx.host().log.warn(format!(
            "{location} is being edited by another app; opening read-only"
        ));
    }
    ctx.read_file(location.clone(), Box::new(move |app, bytes| {
        let name = location.file_name().to_string();
        let (location, done) = match keep_file {
            true => (Some(location.clone()), format!("Opened {location}")),
            false => (None, format!("Imported {name}")),
        };
        add_document(
            &mut CommandCtx::new(app),
            &name,
            location,
            bytes,
            done,
            read_only,
            lock_path,
        );
    }));
}

/// Decode `bytes` from a file called `name` into a new document — tied to
/// `location`, or untied when None so its first save asks where to put it —
/// make it active and show it in its preferred view. Failures go to the log.
fn add_document(
    ctx: &mut CommandCtx,
    name: &str,
    location: Option<api::Location>,
    bytes: Result<Vec<u8>, String>,
    done: String,
    read_only: bool,
    lock_path: Option<std::path::PathBuf>,
) {
    let recent = location.clone();
    let opened = bytes.and_then(|bytes| {
        let type_id = ctx.host().docs.type_for(name)?;
        let title = api::storage::split_file_name(name).0;
        let id = ctx.host().docs.open_bytes(&type_id, title, location, &bytes)?;
        ctx.host()
            .docs
            .set_file_stamp(id, api::FileStamp::from_bytes(&bytes, read_only));
        Ok(id)
    });
    let doc_id = match opened {
        Ok(id) => id,
        Err(e) => {
            ctx.host().log.error(e);
            return;
        }
    };
    if read_only {
        ctx.host().docs.set_read_only(doc_id, true);
    } else if let Some(path) = lock_path {
        match product_kit::design_lock::acquire(&path) {
            Ok(_) => {}
            Err(product_kit::design_lock::AcquireError::Held(info)) => {
                ctx.host().docs.set_read_only(doc_id, true);
                ctx.host().log.warn(format!(
                    "{name} is being edited by another app (pid {}); opened read-only",
                    info.pid
                ));
            }
            Err(product_kit::design_lock::AcquireError::Io(e)) => {
                ctx.host().log.warn(format!(
                    "{name} could not be locked ({e}); editing without a lock"
                ));
            }
        }
    }
    ctx.host().docs.set_active(Some(doc_id));
    if let Some(location) = &recent {
        if location.provider == api::storage::LOCAL {
            record_recent(&mut ctx.host().settings, &location.key);
        }
    }
    ctx.host().log.info(done);
    if let Some(from) = ctx.host().docs.get(doc_id).and_then(|doc| doc.upgraded_from) {
        ctx.host().log.info(format!("Upgraded {name} from file format {from}"));
    }
    if let Some(vt) = preferred_view_of(ctx, doc_id) {
        if let Err(e) = ctx.open_view(vt.as_str(), true) {
            ctx.host().log.warn(format!("Failed to open the view: {e}"));
        }
    }
}

/// Save a document to `target`, or to its own file when None. It is encoded
/// now and written off the UI thread; how the write went goes to the log.
pub fn save_document(
    ctx: &mut CommandCtx,
    doc_id: api::DocumentId,
    target: Option<api::Location>,
) -> CommandResult {
    save_document_then(ctx, doc_id, target, |_| {})
}

/// [`save_document`], then `then` on the UI thread once the file is written.
fn save_document_then(
    ctx: &mut CommandCtx,
    doc_id: api::DocumentId,
    target: Option<api::Location>,
    then: impl FnOnce(&mut dyn api::AppServices) + Send + 'static,
) -> CommandResult {
    let save_as = target.is_some();
    let (save, bytes) = match ctx.host().docs.begin_save(doc_id, target) {
        Ok(started) => started,
        Err(e) => return CommandResult::failed(e),
    };
    let kept = save.keep_old_at.clone();
    let expected = save.expected_stamp.clone();
    ctx.write_save_checked(save, bytes, Box::new(move |app, outcome| {
        match outcome {
            Ok(api::SaveOutcome::Saved(location)) => {
                let host = app.host();
                let saved = if save_as { "Saved as" } else { "Saved to" };
                host.log.info(format!("{saved} {location}"));
                if location.provider == api::storage::LOCAL {
                    record_recent(&mut host.settings, &location.key);
                }
                if let Some(kept) = kept {
                    host.log.info(format!("The file's older format is kept as {kept}"));
                }
                then(app);
            }
            Ok(api::SaveOutcome::Conflict {
                save,
                bytes,
                current,
            }) => {
                app.host().ws.dialog = Some(api::PlatformDialog::FileChanged);
                app.host().ws.file_conflict = Some(api::FileConflict {
                    save: *save,
                    bytes,
                    current,
                    expected,
                    then: Some(Box::new(then)),
                });
            }
            Err(e) => app.host().log.error(e),
        }
    }));
    CommandResult::done()
}

/// Save to the document's own file, asking where if it has none, then `then`.
fn save_or_ask_then(
    ctx: &mut CommandCtx,
    doc_id: api::DocumentId,
    then: impl FnOnce(&mut dyn api::AppServices) + Send + 'static,
) -> CommandResult {
    if ctx.host().docs.get(doc_id).is_some_and(|doc| doc.location.is_some()) {
        save_document_then(ctx, doc_id, None, then)
    } else {
        request_save_as_dialog_then(ctx, doc_id, then)
    }
}

/// Save every unsaved document, asking where for those without a file, then
/// let the window close. A cancelled file dialog or a failed save stops there
/// and the app stays open.
pub fn save_all_and_close(ctx: &mut CommandCtx) {
    let host = ctx.host();
    host.ws.dialog = None;
    let unsaved: Vec<_> = host.docs.docs().filter(|doc| doc.dirty).map(|doc| doc.id).collect();
    save_next_then_close(ctx, unsaved.into_iter());
}

fn save_next_then_close(ctx: &mut CommandCtx, mut remaining: std::vec::IntoIter<api::DocumentId>) {
    let Some(doc_id) = remaining.next() else {
        // An edit made while the files were written gets asked about again.
        let host = ctx.host();
        if host.docs.has_unsaved() {
            host.ws.dialog = Some(api::PlatformDialog::UnsavedChanges);
        } else {
            host.ws.close_approved = true;
        }
        return;
    };
    let then = move |app: &mut dyn api::AppServices| {
        save_next_then_close(&mut CommandCtx::new(app), remaining);
    };
    if let CommandResult::Failed { error } = save_or_ask_then(ctx, doc_id, then) {
        ctx.host().log.error(error);
    }
}

/// Ask the user for a document to open, then open it.
fn request_open_dialog(ctx: &mut CommandCtx) {
    let exts = all_extensions(ctx);
    ctx.request_file_dialog(exts, None, Box::new(|ctx, picked| {
        if let Some(location) = picked {
            open_document(&mut CommandCtx::new(ctx), location);
        }
    }));
}

/// A document's file name (its title with one of its type's extensions, the
/// rule the in-app picker applies too) and its type's extensions.
fn file_name_of(ctx: &mut CommandCtx, doc_id: api::DocumentId) -> Option<(String, Vec<String>)> {
    let host = ctx.host();
    let doc = host.docs.get(doc_id)?;
    let exts = host
        .docs
        .type_of(&doc.type_id)
        .map(|t| t.extensions.clone())
        .unwrap_or_default();
    Some((api::storage::with_extension(&doc.title, &exts), exts))
}

/// Ask the user where to save a document, write it there, then `then`.
/// Cancelling the dialog never reaches it.
fn request_save_as_dialog_then(
    ctx: &mut CommandCtx,
    doc_id: api::DocumentId,
    then: impl FnOnce(&mut dyn api::AppServices) + Send + 'static,
) -> CommandResult {
    let Some((default_name, exts)) = file_name_of(ctx, doc_id) else {
        return CommandResult::failed("No such document");
    };
    ctx.request_file_dialog(exts, Some(default_name), Box::new(move |ctx, picked| {
        let Some(location) = picked else {
            return;
        };
        let mut cmd = CommandCtx::new(ctx);
        if let CommandResult::Failed { error } =
            save_document_then(&mut cmd, doc_id, Some(location), then)
        {
            cmd.host().log.error(error);
        }
    }));
    CommandResult::done_with("Opened the file dialog")
}

/// Import: bring in a copy of a file from the user's device (the browser's
/// file chooser on the web, the file dialog on the desktop). The document is
/// not tied to the file.
fn request_import(ctx: &mut CommandCtx) {
    let exts = all_extensions(ctx);
    #[cfg(target_arch = "wasm32")]
    ctx.spawn_io(Box::pin(async move {
        let picked = crate::web_files::pick(&exts).await;
        Box::new(move |app: &mut dyn api::AppServices| {
            let mut ctx = CommandCtx::new(app);
            match picked {
                Ok((name, bytes)) => {
                    let done = format!("Imported {name}");
                    add_document(&mut ctx, &name, None, Ok(bytes), done, false, None);
                }
                Err(e) => ctx.host().log.info(e),
            }
        }) as api::UiThen
    }));
    #[cfg(not(target_arch = "wasm32"))]
    ctx.request_file_dialog(exts, None, Box::new(|app, picked| {
        if let Some(location) = picked {
            read_document(&mut CommandCtx::new(app), location, false);
        }
    }));
}

/// Export: hand a copy of a document to the user's device (a download on the
/// web, the file dialog on the desktop). The document stays where it is.
fn request_export(ctx: &mut CommandCtx, doc_id: api::DocumentId) -> CommandResult {
    let Some((name, exts)) = file_name_of(ctx, doc_id) else {
        return CommandResult::failed("No such document");
    };
    save_copy(ctx, name, exts, move |ctx| ctx.host().docs.encode(doc_id))
}

/// Hand a copy of some bytes to the user's device as `name`: a download on
/// the web, the file dialog on the desktop. `bytes` makes them once they are
/// wanted, so a cancelled dialog costs nothing.
fn save_copy(
    ctx: &mut CommandCtx,
    name: String,
    exts: Vec<String>,
    bytes: impl FnOnce(&mut CommandCtx) -> Result<Vec<u8>, String> + 'static,
) -> CommandResult {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = exts;
        match bytes(ctx).and_then(|bytes| crate::web_files::download(&name, &bytes)) {
            Ok(()) => CommandResult::done_with(format!("Exported {name}")),
            Err(e) => CommandResult::failed(e),
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        ctx.request_file_dialog(exts, Some(name), Box::new(move |app, picked| {
            let Some(location) = picked else {
                return;
            };
            let mut ctx = CommandCtx::new(app);
            let bytes = match bytes(&mut ctx) {
                Ok(bytes) => bytes,
                Err(e) => return ctx.host().log.error(e),
            };
            ctx.write_file(location.clone(), bytes, Box::new(move |app, written| {
                match written {
                    Ok(()) => app.host().log.info(format!("Exported to {location}")),
                    Err(e) => app.host().log.error(e),
                }
            }));
        }));
        CommandResult::done_with("Opened the file dialog")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::CommandArgs;

    /// A minimal runtime (no product workbench): build() registers the
    /// platform commands and built-in setting specs.
    fn runtime() -> crate::AppRuntime {
        crate::WorkbenchAppBuilder::new("test.settings", "Settings test")
            .build()
            .expect("runtime builds")
    }

    #[test]
    fn edit_begin_opens_buffer_for_string_settings() {
        let mut rt = runtime();
        rt.host
            .settings
            .set("ui.accent", serde_json::json!("#112233"))
            .unwrap();
        let result = rt.execute_command(
            SETTINGS_EDIT_BEGIN,
            &CommandArgs::new().with("key", "ui.accent"),
        );
        assert!(result.is_ok(), "command succeeds: {result:?}");
        let edit = rt.host.ws.text_edit.as_ref().expect("edit open");
        assert_eq!(edit.key, "ui.accent");
        assert_eq!(edit.buffer, "#112233", "buffer seeded from current value");
    }

    #[test]
    fn edit_begin_rejects_non_string_settings() {
        let mut rt = runtime();
        let result = rt.execute_command(
            SETTINGS_EDIT_BEGIN,
            &CommandArgs::new().with("key", "ui.theme"),
        );
        assert!(rt.host.ws.text_edit.is_none(), "enum has its own control");
        let _ = result;
    }

    #[test]
    fn settings_set_validates_and_persists() {
        let mut rt = runtime();
        // Enum membership is validated.
        let bad = rt.execute_command(
            SETTINGS_SET,
            &CommandArgs::new()
                .with("key", "ui.theme")
                .with("value", "blue"),
        );
        assert!(!bad.is_ok(), "invalid enum rejected: {bad:?}");
        // Int values are clamped into the spec range.
        rt.execute_command(
            SETTINGS_SET,
            &CommandArgs::new()
                .with("key", "autosave.interval_secs")
                .with("value", "1"),
        );
        assert_eq!(
            rt.host.settings.get_f64("autosave.interval_secs", 0.0),
            5.0,
            "clamped to spec min"
        );
    }
}
