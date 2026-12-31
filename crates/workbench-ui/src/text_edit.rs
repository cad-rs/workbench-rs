//! Text-edit overlay: hosts a gpui-component `Input` while `ws.text_edit` is
//! active — a settings value (started by `app.settings.edit_begin` from the
//! settings dialog's string rows) or a value prompt any command opens
//! (`wb::TextEdit::prompt`).
//!
//! The Input component provides caret/selection/IME/clipboard/undo; this
//! module owns the lifecycle: create the state entity on open (seeded from
//! the edit buffer), focus it, commit on `InputEvent::PressEnter` through the
//! edit's commit command (`app.settings.set` for settings), discard on the
//! `Escape` action (which the Input propagates to its parent) or the close
//! button. Hotkeys wait while an edit is open (`WorkspaceState::is_modal`).

use gpui::{
    AppContext as _, ClickEvent, Context, Div, Entity, InteractiveElement as _,
    ParentElement as _, SharedString, Styled as _, Subscription, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Escape, InputEvent, InputState};
use gpui_component::Sizable as _;
use workbench_api as wb;

use crate::{SharedCore, col, dialog, lock, theme};

/// What the overlay needs to mount (or re-mount) the Input for the open edit.
pub(crate) struct EditMount {
    pub key: String,
    pub seed: String,
    /// The command Enter runs (with `key` + `value`).
    pub commit: String,
    /// The optional live-preview command (run once with the seed, then on
    /// every input change).
    pub preview: Option<String>,
}

/// Snapshot the open edit, if any and not yet mounted under `mounted_key`.
pub(crate) fn mount_for(core: &SharedCore, mounted_key: Option<&str>) -> Option<EditMount> {
    let guard = lock(core);
    let edit = guard.host.ws.text_edit.as_ref()?;
    if mounted_key == Some(edit.key.as_str()) {
        return None;
    }
    Some(EditMount {
        key: edit.key.clone(),
        seed: edit.buffer.clone(),
        commit: edit.commit_command().to_string(),
        preview: edit.preview.clone(),
    })
}

/// The caption of the open edit (shown above the input).
pub(crate) fn caption(core: &SharedCore) -> String {
    lock(core)
        .host
        .ws
        .text_edit
        .as_ref()
        .map(|edit| edit.caption().to_string())
        .unwrap_or_default()
}

/// Close the open edit (Escape / close button / backdrop click).
pub(crate) fn close(core: &SharedCore) {
    if let Ok(mut guard) = core.lock() {
        let cancel = guard
            .host
            .ws
            .text_edit
            .as_ref()
            .and_then(|edit| edit.cancel.clone());
        guard.host.ws.text_edit = None;
        if let Some(cancel_cmd) = cancel {
            let _ = guard.execute_command(&cancel_cmd, &wb::CommandArgs::default());
        }
    }
}

/// Create the Input state for a freshly opened edit, seeded with the current
/// value and focused.
pub(crate) fn create_input(
    seed: &str,
    window: &mut Window,
    cx: &mut Context<crate::RootView>,
) -> Entity<InputState> {
    let state = cx.new(|cx| InputState::new(window, cx).default_value(seed));
    state.update(cx, |state, cx| state.focus(window, cx));
    state
}

/// Commit the Input's current value through the edit's commit command and
/// close.
pub(crate) fn commit(
    core: &SharedCore,
    command: &str,
    key: &str,
    input: &Entity<InputState>,
    cx: &mut Context<'_, crate::RootView>,
) {
    let value = input.read(cx).value().to_string();
    if let Ok(mut guard) = core.lock() {
        let _ = guard.execute_command(
            command,
            &wb::CommandArgs::new()
                .with("key", key)
                .with("value", value),
        );
        // A command may chain the next prompt by replacing ws.text_edit with a
        // different key (multi-field inputs); keep that prompt open. Otherwise
        // the edit closes and runs its optional cancel command.
        let next_key = guard
            .host
            .ws
            .text_edit
            .as_ref()
            .map(|edit| edit.key.clone());
        if next_key.as_deref() == Some(key) || next_key.is_none() {
            let cancel = guard
                .host
                .ws
                .text_edit
                .as_ref()
                .and_then(|edit| edit.cancel.clone());
            guard.host.ws.text_edit = None;
            if let Some(cancel_cmd) = cancel {
                let _ = guard.execute_command(&cancel_cmd, &wb::CommandArgs::default());
            }
        }
    }
}

/// Commit the open edit with the Input's current value (the command panel's
/// OK button).
pub(crate) fn commit_current(
    core: &SharedCore,
    input: &Entity<InputState>,
    cx: &mut Context<'_, crate::RootView>,
) {
    let (command, key) = {
        let guard = lock(core);
        let Some(edit) = guard.host.ws.text_edit.as_ref() else {
            return;
        };
        (edit.commit_command().to_string(), edit.key.clone())
    };
    commit(core, &command, &key, input, cx);
}

/// Subscribe to the Input's Enter event (commit and close) and to input
/// changes (run the edit's optional live-preview command).
pub(crate) fn subscribe_enter(
    core: SharedCore,
    input: Entity<InputState>,
    key: String,
    command: String,
    cx: &mut Context<crate::RootView>,
) -> Subscription {
    let preview_key = key.clone();
    cx.subscribe(&input, move |this: &mut crate::RootView, input, ev: &InputEvent, cx| match ev {
        InputEvent::PressEnter { .. } => {
            commit(&core, &command, &key, &input, cx);
            this.repaint(cx);
        }
        InputEvent::Change => {
            let preview = {
                let guard = lock(&core);
                guard
                    .host
                    .ws
                    .text_edit
                    .as_ref()
                    .and_then(|edit| edit.preview.clone())
            };
            if let Some(preview_cmd) = preview {
                let value = input.read(cx).value().to_string();
                if let Ok(mut guard) = core.lock() {
                    let _ = guard.execute_command(
                        &preview_cmd,
                        &wb::CommandArgs::new()
                            .with("key", preview_key.clone())
                            .with("value", value),
                    );
                }
                this.repaint(cx);
            }
        }
        _ => {}
    })
}

/// Renders the edit overlay shell for the given open edit: a backdrop (click
/// discards), the caption, the seeded Input, and Enter/Esc hints plus a
/// close button. The caller mounts the actual `Input` element inside
/// `input_slot`.
pub(crate) fn overlay_shell(
    caption: &str,
    core: &SharedCore,
    input: &Entity<InputState>,
    input_slot: Div,
    cx: &mut Context<crate::RootView>,
) -> gpui::Stateful<Div> {
    let theme = theme::ui_theme();
    let modeless = lock(core)
        .host
        .ws
        .text_edit
        .as_ref()
        .is_some_and(|edit| edit.preview.is_some());

    if modeless {
        // Live-preview commands use a floating command panel instead of the
        // modal backdrop: the viewport stays interactive, so the user can
        // orbit/pan while tuning the value and watch the preview follow.
        let (hint, cancel, ok) = {
            let guard = lock(core);
            (
                guard.host.tr("Type a value · Enter to apply · Esc to cancel"),
                guard.host.tr("Cancel"),
                guard.host.tr("OK"),
            )
        };
        let core_esc = core.clone();
        let core_cancel = core.clone();
        let core_ok = core.clone();
        let input_ok = input.clone();
        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(col(wb::Color::GRAY))
                    .child(hint),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("text-edit-close")
                            .outline()
                            .small()
                            .child(cancel)
                            .on_click(cx.listener(
                                move |this: &mut crate::RootView,
                                      _: &ClickEvent,
                                      _: &mut Window,
                                      cx: &mut Context<'_, crate::RootView>| {
                                    close(&core_cancel);
                                    this.repaint(cx);
                                },
                            )),
                    )
                    .child(
                        Button::new("command-panel-ok")
                            .primary()
                            .small()
                            .child(ok)
                            .on_click(cx.listener(
                                move |this: &mut crate::RootView,
                                      _: &ClickEvent,
                                      _: &mut Window,
                                      cx: &mut Context<'_, crate::RootView>| {
                                    commit_current(&core_ok, &input_ok, cx);
                                    this.repaint(cx);
                                },
                            )),
                    ),
            );
        let card = div()
            .id("command-panel-card")
            .w_full()
            .flex()
            .flex_col()
            .p(px(12.0))
            .gap(px(8.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(col(theme.placeholder))
            .bg(col(theme.bg))
            .text_color(col(wb::Color::LIGHT_GRAY))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(col(wb::Color::ACCENT))
                            .child("●"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.0))
                            .child(SharedString::from(caption.to_string())),
                    ),
            )
            .child(input_slot)
            .child(footer);
        let layer = div()
            .id("command-panel-layer")
            .absolute()
            .top(px(158.0))
            .right(px(340.0))
            .w(px(380.0))
            .on_action(cx.listener(
                move |this: &mut crate::RootView,
                      _: &Escape,
                      _window: &mut Window,
                      cx: &mut Context<'_, crate::RootView>| {
                    close(&core_esc);
                    this.repaint(cx);
                },
            ))
            .child(card);
        return layer;
    }

    let core_bg = core.clone();
    let core_esc = core.clone();
    let (backdrop, card) = dialog::centered("text-edit", 420.0, move || close(&core_bg), cx);
    let overlay = backdrop
        .items_start()
        .pt(px(120.0))
        .bg(gpui::rgba(0x0000_0030))
        // Escape propagates out of the Input; catch it here (and only here:
        // the backdrop click covers the pointer case).
        .on_action(cx.listener(
            move |this: &mut crate::RootView, _: &Escape, _window: &mut Window, cx: &mut Context<'_, crate::RootView>| {
                close(&core_esc);
                this.repaint(cx);
            },
        ));

    let mut card = card.p(px(16.0)).gap(px(8.0)).border_color(col(theme.placeholder));

    card = card.child(
        div()
            .text_size(px(12.0))
            .text_color(col(wb::Color::GRAY))
            .child(SharedString::from(caption.to_string())),
    );

    card = card.child(input_slot);

    // Hints + close.
    let (hint, cancel) = {
        let guard = lock(core);
        (guard.host.tr("Enter to save · Esc to cancel"), guard.host.tr("Cancel"))
    };
    let core_btn = core.clone();
    let footer = div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(11.0))
                .text_color(col(wb::Color::GRAY))
                .child(hint),
        )
        .child(
            Button::new("text-edit-close")
                .outline()
                .small()
                .child(cancel)
                .on_click(cx.listener(
                    move |this: &mut crate::RootView, _: &ClickEvent, _: &mut Window, cx: &mut Context<'_, crate::RootView>| {
                        close(&core_btn);
                        this.repaint(cx);
                    },
                )),
        );
    card = card.child(footer);

    overlay.child(card)
}
