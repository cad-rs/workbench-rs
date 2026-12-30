//! The dialog shown when switching to another project's workspace while
//! documents are dirty. The dirty documents stay open in the document list;
//! only the central tab layout switches.

use gpui::{AnyElement, ClickEvent, Context, Window, div, prelude::*, px};
use gpui_component::Sizable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::scroll::ScrollableElement as _;
use workbench_api as wb;

use crate::dialog::{self, DialogFocus};
use crate::{RootView, SharedCore, lock};

pub(crate) fn overlay(
    core: &SharedCore,
    focus: &DialogFocus,
    cx: &mut Context<RootView>,
) -> AnyElement {
    let (titles, heading, note, switch_anyway, cancel) = {
        let guard = lock(core);
        let host = &guard.host;
        let titles: Vec<String> = host
            .docs
            .docs()
            .filter(|doc| doc.dirty)
            .map(|doc| doc.title.clone())
            .collect();
        (
            titles,
            host.tr("Switch project with unsaved documents?"),
            host.tr("Dirty documents stay open in the document list; only the central tabs switch."),
            host.tr("Switch Anyway"),
            host.tr("Cancel"),
        )
    };

    let names = titles.into_iter().map(dialog::row);
    let switch = button("project-switch-continue", switch_anyway, cx, || {
        let _ = wb::dispatch("app.project_switch.continue", wb::CommandArgs::default());
    })
    .primary();
    let cancel = button("project-switch-cancel", cancel, cx, || {
        let _ = wb::dispatch("app.project_switch.cancel", wb::CommandArgs::default());
    })
    .outline();

    let (backdrop, card) = dialog::platform_shell("project-switch", 420.0, core, focus, cx);
    let card = card
        .p(px(20.0))
        .gap(px(12.0))
        .child(
            div()
                .text_size(px(16.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(heading),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(crate::col(wb::Color::GRAY))
                .child(note),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .max_h(px(160.0))
                .children(names)
                .overflow_y_scrollbar(),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(cancel)
                .child(switch),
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
