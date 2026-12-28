//! The file changed on disk while the document was open: a save was refused.
//! The overlay offers Overwrite (replace the other version), Save a Copy
//! (keep both) and Cancel (write nothing).

use gpui::{AnyElement, ClickEvent, Context, Window, div, prelude::*, px};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::Sizable as _;
use workbench_api as wb;
use workbench_core::platform_cmds;

use crate::dialog::{self, DialogFocus};
use crate::{RootView, SharedCore, lock};

pub(crate) fn overlay(
    core: &SharedCore,
    focus: &DialogFocus,
    cx: &mut Context<RootView>,
) -> AnyElement {
    let (name, heading, overwrite, copy, cancel) = {
        let guard = lock(core);
        let host = &guard.host;
        let name = host
            .ws
            .file_conflict
            .as_ref()
            .map(|conflict| conflict.save.location.file_name().to_string())
            .unwrap_or_default();
        (
            name,
            host.tr("The file changed on disk"),
            host.tr("Overwrite"),
            host.tr("Save a Copy"),
            host.tr("Cancel"),
        )
    };

    let core_overwrite = core.clone();
    let overwrite = button("file-changed-overwrite", overwrite, cx, move || {
        wb::dispatch(
            platform_cmds::SAVE_CONFLICT_OVERWRITE,
            wb::CommandArgs::default(),
        );
        let _ = &core_overwrite;
    })
    .primary();
    let core_copy = core.clone();
    let copy = button("file-changed-copy", copy, cx, move || {
        wb::dispatch(
            platform_cmds::SAVE_CONFLICT_COPY,
            wb::CommandArgs::default(),
        );
        let _ = &core_copy;
    })
    .outline();
    let core_cancel = core.clone();
    let cancel = button("file-changed-cancel", cancel, cx, move || {
        wb::dispatch(
            platform_cmds::SAVE_CONFLICT_CANCEL,
            wb::CommandArgs::default(),
        );
        let _ = &core_cancel;
    })
    .outline();

    let body = format!(
        "{name} changed since it was opened. Overwrite replaces the other version; \
         Save a Copy keeps both; Cancel writes nothing."
    );
    let (backdrop, card) = dialog::platform_shell("file-changed", 460.0, core, focus, cx);
    let card = card
        .p(px(20.0))
        .gap(px(12.0))
        .child(
            div()
                .text_size(px(16.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(heading),
        )
        .child(div().text_size(px(13.0)).child(body))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(cancel)
                .child(div().flex().gap_2().child(copy).child(overwrite)),
        );
    backdrop.child(card).into_any_element()
}

fn button(
    id: &'static str,
    label: String,
    cx: &mut Context<RootView>,
    on_press: impl Fn() + 'static,
) -> Button {
    Button::new(id).small().child(label).on_click(cx.listener(
        move |_: &mut RootView, _: &ClickEvent, _: &mut Window, cx| {
            on_press();
            cx.notify();
        },
    ))
}
