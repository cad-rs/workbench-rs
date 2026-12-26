//! The modeless command-parameter panel contract: a workbench opens a panel
//! while a command is collecting form values, the platform frontend renders
//! it in a dock and dispatches field changes and the footer commands back to
//! the owning workbench.
//!
//! The description is a plain data snapshot rebuilt by the owner on every
//! draft change. The frontend owns only presentation state (text-input
//! packets, focus, scroll); the draft itself and its live preview stay with
//! the workbench, keyed by its [`CommandPanel::session`].

use std::collections::BTreeMap;

/// Well-known panel id of the command-parameter panel. A workbench registers
/// it hidden (`visible_by_default(false)`) and shows it with
/// [`WorkspaceState::show_panel`](crate::workspace::WorkspaceState::show_panel)
/// while its command is active.
pub const COMMAND_PANEL_ID: &str = "wb.command.panel";

/// A modeless command-parameter panel description.
///
/// `change` runs with arguments `field` and `value` on every field edit;
/// `ok` commits the draft, `cancel` discards it, and `apply` (optional)
/// commits while keeping the panel open. Those commands take no arguments:
/// the owner keeps the draft in its own service.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommandPanel {
    /// Bumped whenever the panel opens for a new draft; the frontend remounts
    /// its text inputs when this changes.
    pub session: u64,
    /// Command that owns the draft (diagnostics/idempotency).
    pub command: String,
    /// Panel header title, such as "拉伸".
    pub title: String,
    /// Optional icon asset path for the header.
    pub icon: Option<String>,
    /// Fields in display order.
    pub fields: Vec<CommandField>,
    /// Command run with `(field, value)` whenever a field changes.
    pub change: String,
    /// Command run by the OK button.
    pub ok: String,
    /// Command run by the Cancel button.
    pub cancel: String,
    /// Optional command run by an Apply button (commit and keep open).
    pub apply: Option<String>,
    /// Short keyboard hint shown in the footer.
    pub hint: Option<String>,
    /// Validation/preview error; the footer shows it and OK is refused.
    pub error: Option<String>,
    /// Whether OK may commit the draft.
    pub can_ok: bool,
    /// The field currently owning the keyboard or a host pick (highlight).
    pub active_field: Option<String>,
    /// Optional registered dock-panel id to show as a flyout beside the
    /// panel (a host-provided companion view, e.g. an object tree).
    pub flyout_panel: Option<String>,
    /// Label of the flyout button; `None` shows a default caption.
    pub flyout_label: Option<String>,
}

/// One labelled row of a [`CommandPanel`].
#[derive(Clone, Debug, PartialEq)]
pub struct CommandField {
    /// Field id handed back to the owner in the `change` command's `field`
    /// argument.
    pub id: String,
    /// Row label shown above/beside the control.
    pub label: String,
    /// The control description and current value.
    pub kind: CommandFieldKind,
}

impl CommandField {
    pub fn new(id: impl Into<String>, label: impl Into<String>, kind: CommandFieldKind) -> Self {
        Self { id: id.into(), label: label.into(), kind }
    }

    /// A numeric text field (the value is the current edit buffer, kept as
    /// written so expressions/units can be typed later).
    pub fn number(id: impl Into<String>, label: impl Into<String>, value: impl Into<String>, unit: Option<&str>) -> Self {
        Self::new(
            id,
            label,
            CommandFieldKind::Number { value: value.into(), unit: unit.map(str::to_string) },
        )
    }

    /// A segmented choice row.
    pub fn choice(
        id: impl Into<String>,
        label: impl Into<String>,
        value: impl Into<String>,
        options: impl IntoIterator<Item = (&'static str, &'static str)>,
    ) -> Self {
        Self::new(
            id,
            label,
            CommandFieldKind::Choice {
                value: value.into(),
                options: options
                    .into_iter()
                    .map(|(value, label)| CommandChoice { value: value.to_string(), label: label.to_string() })
                    .collect(),
            },
        )
    }

    /// A read-only selection summary with an optional action button.
    pub fn selection(
        id: impl Into<String>,
        label: impl Into<String>,
        value: impl Into<String>,
        hint: Option<&str>,
        action: Option<CommandButton>,
    ) -> Self {
        Self::new(
            id,
            label,
            CommandFieldKind::Selection { value: value.into(), hint: hint.map(str::to_string), action },
        )
    }

    /// A plain caption/note row.
    pub fn note(id: impl Into<String>, label: impl Into<String>, text: impl Into<String>) -> Self {
        Self::new(id, label, CommandFieldKind::Note(text.into()))
    }
}

/// The control kind and current value of a [`CommandField`].
#[derive(Clone, Debug, PartialEq)]
pub enum CommandFieldKind {
    /// A numeric text field: `value` is the current text; `unit` is shown
    /// beside it (e.g. `mm`).
    Number { value: String, unit: Option<String> },
    /// A small set of mutually exclusive choices rendered as a segmented row.
    Choice { value: String, options: Vec<CommandChoice> },
    /// A toggle.
    Bool { value: bool },
    /// A read-only selection summary (a chosen target, …) with an optional
    /// action button (e.g. "Pick").
    Selection { value: String, hint: Option<String>, action: Option<CommandButton> },
    /// A static note/caption.
    Note(String),
}

/// One choice of a [`CommandFieldKind::Choice`] row.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandChoice {
    pub value: String,
    pub label: String,
}

/// A button shown beside a [`CommandFieldKind::Selection`]: clicking it runs
/// `command` with `args` (empty by default).
#[derive(Clone, Debug, PartialEq)]
pub struct CommandButton {
    pub label: String,
    pub command: String,
    pub args: BTreeMap<String, String>,
}

impl CommandButton {
    pub fn new(label: impl Into<String>, command: impl Into<String>) -> Self {
        Self { label: label.into(), command: command.into(), args: BTreeMap::new() }
    }

    pub fn with(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.args.insert(key.into(), value.into());
        self
    }
}
