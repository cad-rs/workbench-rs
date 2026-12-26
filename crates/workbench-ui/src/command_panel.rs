//! The built-in dock renderer for a modeless command-parameter panel: draws
//! [`workbench_api::CommandPanel`] and dispatches field edits and footer
//! commands back to the owning workbench.
//!
//! The owner keeps the draft and its live preview; this module owns only the
//! presentation state (one gpui-component `InputState` per numeric field) and
//! remounts the inputs when the owner bumps `CommandPanel::session`.

use std::collections::{HashMap, HashSet};

use gpui::{
    div, prelude::*, px, AnyElement, Context, Entity, IntoElement, SharedString, Subscription,
    Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Escape, Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::Sizable as _;
use workbench_api as wb;

use crate::dock_panel::WbPanel;
use crate::{col, lock, theme, SharedCore};

/// Presentation state carried by the command-panel dock entity.
#[derive(Default)]
pub(crate) struct CommandPanelUi {
    /// The session the mounted inputs belong to.
    session: u64,
    has_panel: bool,
    inputs: HashMap<String, FieldInput>,
}

struct FieldInput {
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl CommandPanelUi {
    fn reset(&mut self) {
        self.session = 0;
        self.has_panel = false;
        self.inputs.clear();
    }
}

fn accent_bg() -> gpui::Rgba {
    // Match the workbench's selected-control blue.
    gpui::rgb(0x2F4A6B)
}

fn control_bg() -> gpui::Rgba {
    gpui::rgb(0x26282E)
}

fn label_color() -> gpui::Rgba {
    gpui::rgb(0x9A9AA2)
}

fn body_color() -> gpui::Rgba {
    gpui::rgb(0xC8C8D0)
}

fn fire(core: &SharedCore, command: &str, args: &wb::CommandArgs) {
    let mut guard = lock(core);
    let result = guard.execute_command(command, args);
    guard.host.ws.repaint_requested = true;
    if let wb::CommandResult::Failed { error } = result {
        guard.host.log.error(format!("Command {command} failed: {error}"));
    }
}

fn action_args(action: &wb::CommandButton) -> wb::CommandArgs {
    let mut args = wb::CommandArgs::default();
    for (key, value) in &action.args {
        args.values.insert(key.clone(), value.clone());
    }
    args
}

/// Render the open command panel. Returns an empty placeholder when no
/// command panel is open (the dock hides the panel in that state anyway).
pub(crate) fn render(
    core: &SharedCore,
    ui: &mut CommandPanelUi,
    window: &mut Window,
    cx: &mut Context<WbPanel>,
) -> AnyElement {
    let panel = { lock(core).host.ws.command_panel.clone() };
    let Some(panel) = panel else {
        if ui.has_panel {
            ui.reset();
        }
        return div().size_full().into_any_element();
    };

    if ui.session != panel.session || !ui.has_panel {
        ui.inputs.clear();
        ui.session = panel.session;
        ui.has_panel = true;
    }

    // Mount one InputState per numeric field. Values are seeded once per
    // session; field edits dispatch through `panel.change` and the Input keeps
    // the typed text/caret. A field that disappears (e.g. Distance hidden for
    // Through All) drops its Input and re-seeds from the model when it returns.
    let number_ids: HashSet<String> = panel
        .fields
        .iter()
        .filter_map(|field| match field.kind {
            wb::CommandFieldKind::Number { .. } => Some(field.id.clone()),
            _ => None,
        })
        .collect();
    ui.inputs.retain(|id, _| number_ids.contains(id));

    for field in &panel.fields {
        let wb::CommandFieldKind::Number { value, .. } = &field.kind else {
            continue;
        };
        if ui.inputs.contains_key(&field.id) {
            continue;
        }
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value.clone()));
        let core_c = core.clone();
        let change_cmd = panel.change.clone();
        let field_id = field.id.clone();
        let subscription = cx.subscribe(
            &input,
            move |_this: &mut WbPanel, input, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    let value = input.read(cx).value().to_string();
                    let args = wb::CommandArgs::new()
                        .with("field", field_id.clone())
                        .with("value", value);
                    fire(&core_c, &change_cmd, &args);
                    cx.notify();
                }
            },
        );
        ui.inputs.insert(
            field.id.clone(),
            FieldInput { input, _subscription: subscription },
        );
    }

    // External edits (a drag handle in the host, a preset, …) update the
    // model value while the panel is open; mirror them into the InputState.
    for field in &panel.fields {
        let wb::CommandFieldKind::Number { value, .. } = &field.kind else {
            continue;
        };
        if let Some(existing) = ui.inputs.get(&field.id) {
            if existing.input.read(cx).value().as_ref() != value.as_str() {
                existing
                    .input
                    .update(cx, |state, cx| state.set_value(value.clone(), window, cx));
            }
        }
    }

    let theme = theme::ui_theme();
    let mut rows: Vec<AnyElement> = Vec::new();

    {
        let mut header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_1();
        let title = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1();
        let title = match &panel.icon {
            Some(icon) => title
                .child(svg_icon(icon))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(gpui::rgb(0xE6E6EA))
                        .child(SharedString::from(panel.title.clone())),
                ),
            None => title.child(
                div()
                    .text_size(px(13.0))
                    .text_color(gpui::rgb(0xE6E6EA))
                    .child(SharedString::from(panel.title.clone())),
            ),
        };
        header = header.child(title);
        if panel.flyout_panel.is_some() {
            let core_f = core.clone();
            let label = panel
                .flyout_label
                .clone()
                .unwrap_or_else(|| lock(core).host.tr("Panel"));
            header = header.child(
                Button::new("wb-command-panel-flyout")
                    .outline()
                    .small()
                    .child(SharedString::from(label))
                    .on_click(cx.listener(
                        move |_this: &mut WbPanel,
                              _: &gpui::ClickEvent,
                              window: &mut Window,
                              cx: &mut Context<WbPanel>| {
                            {
                                let mut guard = lock(&core_f);
                                guard.host.ws.command_flyout_open =
                                    !guard.host.ws.command_flyout_open;
                                guard.host.ws.repaint_requested = true;
                            }
                            cx.notify();
                            window.refresh();
                        },
                    )),
            );
        }
        rows.push(header.into_any_element());
    }

    for field in &panel.fields {
        let control: AnyElement = match &field.kind {
            wb::CommandFieldKind::Number { unit, .. } => {
                let Some(field_input) = ui.inputs.get(&field.id) else {
                    continue;
                };
                let input = Input::new(&field_input.input);
                let mut row = div().flex().flex_row().items_center().gap(px(6.0));
                row = row.child(
                    div()
                        .flex_1()
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(col(theme.placeholder))
                        .child(input),
                );
                if let Some(unit) = unit {
                    row = row.child(
                        div()
                            .text_size(px(11.0))
                            .text_color(col(wb::Color::GRAY))
                            .child(SharedString::from(unit.clone())),
                    );
                }
                row.into_any_element()
            }
            wb::CommandFieldKind::Choice { value, options } => {
                let mut row = div().flex().flex_row().flex_wrap().gap(px(4.0));
                for option in options {
                    let selected = option.value == *value;
                    let core_c = core.clone();
                    let change_cmd = panel.change.clone();
                    let field_id = field.id.clone();
                    let option_value = option.value.clone();
                    let option_id = SharedString::from(format!(
                        "cmd-panel-choice-{}-{}",
                        field.id, option.value
                    ));
                    row = row.child(
                        div()
                            .id(option_id)
                            .px_2()
                            .py(px(3.0))
                            .rounded(px(3.0))
                            .text_size(px(11.0))
                            .text_color(if selected {
                                gpui::rgb(0xFFFFFF)
                            } else {
                                body_color()
                            })
                            .bg(if selected { accent_bg() } else { control_bg() })
                            .child(SharedString::from(option.label.clone()))
                            .on_click(cx.listener(
                                move |_this: &mut WbPanel,
                                      _: &gpui::ClickEvent,
                                      window: &mut Window,
                                      cx: &mut Context<WbPanel>| {
                                    let args = wb::CommandArgs::new()
                                        .with("field", field_id.clone())
                                        .with("value", option_value.clone());
                                    fire(&core_c, &change_cmd, &args);
                                    cx.notify();
                                    window.refresh();
                                },
                            )),
                    );
                }
                row.into_any_element()
            }
            wb::CommandFieldKind::Bool { value } => {
                let core_c = core.clone();
                let change_cmd = panel.change.clone();
                let field_id = field.id.clone();
                let next = if *value { "false" } else { "true" };
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id(SharedString::from(format!("cmd-panel-bool-{}", field.id)))
                            .px_2()
                            .py(px(3.0))
                            .rounded(px(3.0))
                            .text_size(px(11.0))
                            .text_color(gpui::rgb(0xFFFFFF))
                            .bg(if *value { accent_bg() } else { control_bg() })
                            .child(SharedString::from(if *value { "✓" } else { "" }))
                            .on_click(cx.listener(
                                move |_this: &mut WbPanel,
                                      _: &gpui::ClickEvent,
                                      window: &mut Window,
                                      cx: &mut Context<WbPanel>| {
                                    let args = wb::CommandArgs::new()
                                        .with("field", field_id.clone())
                                        .with("value", next);
                                    fire(&core_c, &change_cmd, &args);
                                    cx.notify();
                                    window.refresh();
                                },
                            )),
                    )
                    .into_any_element()
            }
            wb::CommandFieldKind::Selection { value, hint, action } => {
                let mut row = div().flex().flex_col().gap(px(2.0)).child(
                    div()
                        .px_2()
                        .py(px(3.0))
                        .rounded(px(3.0))
                        .bg(control_bg())
                        .text_size(px(12.0))
                        .text_color(gpui::rgb(0xE6E6EA))
                        .child(SharedString::from(value.clone())),
                );
                if let Some(hint) = hint {
                    row = row.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(col(wb::Color::GRAY))
                            .child(SharedString::from(hint.clone())),
                    );
                }
                if let Some(action) = action {
                    let core_c = core.clone();
                    let action = action.clone();
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("cmd-panel-action-{}", field.id)))
                            .px_2()
                            .py(px(3.0))
                            .rounded(px(3.0))
                            .text_size(px(11.0))
                            .text_color(gpui::rgb(0xFFFFFF))
                            .bg(accent_bg())
                            .child(SharedString::from(action.label.clone()))
                            .on_click(cx.listener(
                                move |_this: &mut WbPanel,
                                      _: &gpui::ClickEvent,
                                      window: &mut Window,
                                      cx: &mut Context<WbPanel>| {
                                    fire(&core_c, &action.command, &action_args(&action));
                                    cx.notify();
                                    window.refresh();
                                },
                            )),
                    );
                }
                row.into_any_element()
            }
            wb::CommandFieldKind::Note(text) => div()
                .text_size(px(11.0))
                .text_color(col(wb::Color::GRAY))
                .child(SharedString::from(text.clone()))
                .into_any_element(),
        };
        rows.push(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(label_color())
                        .child(SharedString::from(field.label.clone())),
                )
                .child(control)
                .into_any_element(),
        );
    }

    if let Some(error) = &panel.error {
        rows.push(
            div()
                .px_2()
                .py(px(4.0))
                .rounded(px(3.0))
                .bg(gpui::rgb(0x4A2E2E))
                .text_size(px(11.0))
                .text_color(gpui::rgb(0xF0B8B8))
                .child(SharedString::from(error.clone()))
                .into_any_element(),
        );
    }

    let body = div()
        .flex_1()
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .overflow_y_scrollbar()
        .children(rows);

    let (apply_label, cancel_label, ok_label) = {
        let guard = lock(core);
        (
            guard.host.tr("Apply"),
            guard.host.tr("Cancel"),
            guard.host.tr("OK"),
        )
    };
    let hint = panel.hint.clone().unwrap_or_default();
    let cancel_cmd = panel.cancel.clone();
    let ok_cmd = panel.ok.clone();
    let apply_cmd = panel.apply.clone();
    let apply_button = apply_cmd.map(|command| {
        let core_c = core.clone();
        Button::new("cmd-panel-apply")
            .outline()
            .small()
            .child(SharedString::from(apply_label))
            .on_click(cx.listener(move |_this, _: &gpui::ClickEvent, window, cx| {
                fire(&core_c, &command, &wb::CommandArgs::default());
                cx.notify();
                window.refresh();
            }))
    });
    let cancel_button = {
        let core_c = core.clone();
        Button::new("cmd-panel-cancel")
            .outline()
            .small()
            .child(SharedString::from(cancel_label))
            .on_click(cx.listener(move |_this, _: &gpui::ClickEvent, window, cx| {
                fire(&core_c, &cancel_cmd, &wb::CommandArgs::default());
                cx.notify();
                window.refresh();
            }))
    };
    let ok_button = {
        let core_c = core.clone();
        let can_ok = panel.can_ok;
        Button::new("cmd-panel-ok")
            .primary()
            .small()
            .child(SharedString::from(ok_label))
            .opacity(if can_ok { 1.0 } else { 0.45 })
            .on_click(cx.listener(move |_this, _: &gpui::ClickEvent, window, cx| {
                if !can_ok {
                    return;
                }
                fire(&core_c, &ok_cmd, &wb::CommandArgs::default());
                cx.notify();
                window.refresh();
            }))
    };

    let mut footer_buttons = div().flex().flex_row().items_center().gap_1().child(cancel_button);
    if let Some(button) = apply_button {
        footer_buttons = footer_buttons.child(button);
    }
    footer_buttons = footer_buttons.child(ok_button);

    let footer = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .pt(px(6.0))
        .border_t_1()
        .border_color(col(theme.placeholder))
        .child(
            div()
                .text_size(px(10.5))
                .text_color(col(wb::Color::GRAY))
                .child(SharedString::from(hint)),
        )
        .child(div().flex().justify_end().child(footer_buttons));

    let core_esc = core.clone();
    div()
        .id("wb-command-panel")
        .size_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(10.0))
        .text_color(col(wb::Color::LIGHT_GRAY))
        .on_action(cx.listener(
            move |_this: &mut WbPanel,
                  _: &Escape,
                  _window: &mut Window,
                  cx: &mut Context<WbPanel>| {
                let action = {
                    let guard = lock(&core_esc);
                    guard
                        .host
                        .ws
                        .command_panel
                        .as_ref()
                        .map(|panel| panel.cancel.clone())
                };
                if let Some(cancel) = action {
                    fire(&core_esc, &cancel, &wb::CommandArgs::default());
                }
                cx.notify();
            },
        ))
        .child(body)
        .child(footer)
        .into_any_element()
}

fn svg_icon(path: &str) -> impl IntoElement {
    gpui::svg().path(path.to_string()).size(px(14.0))
}
