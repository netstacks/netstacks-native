//! The Terminal page of the session and profile forms (`docs/11` M2-T1).
//!
//! Scrollback, terminal colours, font, local echo, automatic reconnection and
//! the commands sent after connecting. An empty field inherits: the form shows
//! what it falls back to as "Default (from Staging: 10 000)", and a change of
//! the profile a session names changes those texts at once.

use gpui::{App, AppContext, Context, Entity, FocusHandle, Focusable, Window};
use nsn_core::limits;

use super::form::{
    CheckRow, CommandList, DirtyHook, FormState, field, parse_inherited, theme_options,
};
use crate::session_settings::Labels;
use crate::terminal_settings::font_family_options;
use crate::tokens::Theme;
use crate::widgets::{Field, Form, Picker, PickerOption, TextField};

/// The label of the scrollback row, which a refusal names.
pub(crate) const SCROLLBACK: &str = "Scrollback lines";
/// The label of the font size row, which a refusal names.
pub(crate) const FONT_SIZE: &str = "Font size";
/// The label of the reconnect delay row, which a refusal names.
pub(crate) const RECONNECT_DELAY: &str = "Reconnect delay";

/// What the Terminal page holds. Each `None` inherits.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct TerminalValues {
    /// Scrollback lines.
    pub(crate) scrollback_lines: Option<i64>,
    /// Built-in terminal theme id.
    pub(crate) theme_id: Option<String>,
    /// Terminal font family.
    pub(crate) font_family: Option<String>,
    /// Terminal font size in points.
    pub(crate) font_size: Option<i64>,
    /// Whether typed input is also shown in the terminal.
    pub(crate) local_echo: bool,
    /// Whether a lost transport reconnects by itself.
    pub(crate) auto_reconnect: bool,
    /// Seconds between reconnection attempts.
    pub(crate) reconnect_delay: Option<i64>,
    /// Commands sent after connecting.
    pub(crate) auto_commands: Vec<String>,
}

/// The controls of the Terminal page.
pub(crate) struct TerminalFields {
    scrollback: Entity<TextField>,
    theme: Entity<Picker>,
    font_family: Entity<Picker>,
    font_size: Entity<TextField>,
    echo: CheckRow,
    reconnect: CheckRow,
    reconnect_delay: Entity<TextField>,
    commands: CommandList,
}

/// The theme choices, the first standing for "use the default".
fn theme_choices(default: &str) -> Vec<PickerOption> {
    let mut options = theme_options();
    if let Some(first) = options.first_mut() {
        default.clone_into(&mut first.label);
    }
    options
}

impl TerminalFields {
    /// The controls, filled from `values`, with each empty one saying what it falls back to.
    pub(crate) fn new<T: 'static>(
        values: &TerminalValues,
        labels: &Labels,
        id: &'static str,
        hook: &DirtyHook,
        theme: Theme,
        cx: &mut Context<T>,
    ) -> Self {
        let scrollback = field(
            format!("{id}-scrollback"),
            SCROLLBACK,
            labels.scrollback.clone(),
            theme,
            cx,
        );
        let font_size = field(
            format!("{id}-font-size"),
            FONT_SIZE,
            labels.font_size.clone(),
            theme,
            cx,
        );
        if let Some(lines) = values.scrollback_lines {
            scrollback.update(cx, |field, field_cx| {
                field.set_text(&lines.to_string(), field_cx);
            });
        }
        if let Some(size) = values.font_size {
            font_size.update(cx, |field, field_cx| {
                field.set_text(&size.to_string(), field_cx);
            });
        }
        let reconnect_delay = field(
            format!("{id}-reconnect-delay"),
            RECONNECT_DELAY,
            labels.reconnect_delay.clone(),
            theme,
            cx,
        );
        if let Some(delay) = values.reconnect_delay {
            reconnect_delay.update(cx, |field, field_cx| {
                field.set_text(&delay.to_string(), field_cx);
            });
        }
        let theme_picker = cx.new(|picker_cx| {
            Picker::new(
                format!("{id}-theme"),
                "Terminal theme",
                theme_choices(&labels.theme),
                values.theme_id.as_deref().unwrap_or(""),
                theme,
                picker_cx,
            )
        });
        let chosen = values.font_family.clone().unwrap_or_default();
        let options = font_family_options(cx, &chosen, &labels.font_family);
        let font_picker = cx.new(|picker_cx| {
            Picker::new(
                format!("{id}-font"),
                "Font family",
                options,
                &chosen,
                theme,
                picker_cx,
            )
        });
        Self {
            scrollback,
            theme: theme_picker,
            font_family: font_picker,
            font_size,
            echo: CheckRow::new("terminal-local-echo", "Local echo", values.local_echo, cx)
                .with_hook(hook),
            reconnect: CheckRow::new(
                "terminal-auto-reconnect",
                "Auto-reconnect",
                values.auto_reconnect,
                cx,
            )
            .with_hook(hook),
            reconnect_delay,
            commands: CommandList::new(
                "terminal-auto-commands",
                values.auto_commands.clone(),
                hook,
                theme,
                cx,
            ),
        }
    }

    /// The values typed, or the label of the row to flag and why they were refused.
    pub(crate) fn read(&self, cx: &App) -> Result<TerminalValues, (&'static str, String)> {
        let scrollback_lines = parse_inherited(
            self.scrollback.read(cx).text(),
            &limits::SCROLLBACK,
            "Scrollback",
        )
        .map_err(|text| (SCROLLBACK, text))?;
        let font_size = parse_inherited(
            self.font_size.read(cx).text(),
            &limits::FONT_SIZE,
            "The font size",
        )
        .map_err(|text| (FONT_SIZE, text))?;
        let reconnect_delay = parse_inherited(
            self.reconnect_delay.read(cx).text(),
            &limits::RECONNECT_DELAY,
            "The reconnect delay",
        )
        .map_err(|text| (RECONNECT_DELAY, text))?;
        let chosen = |picker: &Entity<Picker>| {
            let value = picker.read(cx).selected();
            (!value.is_empty()).then(|| value.to_owned())
        };
        Ok(TerminalValues {
            scrollback_lines,
            theme_id: chosen(&self.theme),
            font_family: chosen(&self.font_family),
            font_size,
            local_echo: self.echo.is_on(),
            auto_reconnect: self.reconnect.is_on(),
            reconnect_delay,
            auto_commands: self.commands.commands(),
        })
    }

    /// The font the page shows, for the live preview in an open tab.
    pub(crate) fn font(&self, cx: &App) -> (Option<String>, Option<i64>) {
        let family = self.font_family.read(cx).selected();
        let size = self
            .font_size
            .read(cx)
            .text()
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|size| limits::FONT_SIZE.contains(size));
        ((!family.is_empty()).then(|| family.to_owned()), size)
    }

    /// Say what each empty control falls back to now.
    pub(crate) fn relabel<T: 'static>(
        &self,
        labels: &Labels,
        window: &mut Window,
        cx: &mut Context<T>,
    ) {
        self.scrollback.update(cx, |field, field_cx| {
            field.set_placeholder(labels.scrollback.clone(), field_cx);
        });
        self.font_size.update(cx, |field, field_cx| {
            field.set_placeholder(labels.font_size.clone(), field_cx);
        });
        self.reconnect_delay.update(cx, |field, field_cx| {
            field.set_placeholder(labels.reconnect_delay.clone(), field_cx);
        });
        self.theme.update(cx, |picker, picker_cx| {
            picker.set_default_label(labels.theme.clone(), window, picker_cx);
        });
        self.font_family.update(cx, |picker, picker_cx| {
            picker.set_default_label(labels.font_family.clone(), window, picker_cx);
        });
    }

    /// The controls in Tab order. The delay is skipped while it is not shown.
    pub(crate) fn controls(&self, cx: &App) -> Vec<FocusHandle> {
        let mut controls = vec![
            self.scrollback.read(cx).focus_handle(cx),
            self.theme.read(cx).focus_handle(cx),
            self.font_family.read(cx).focus_handle(cx),
            self.font_size.read(cx).focus_handle(cx),
            self.echo.focus(),
            self.reconnect.focus(),
        ];
        if self.reconnect.is_on() {
            controls.push(self.reconnect_delay.read(cx).focus_handle(cx));
        }
        controls.push(self.commands.input().read(cx).focus_handle(cx));
        controls
    }

    /// The text fields, which report edits and Enter.
    pub(crate) fn text_fields(&self) -> [&Entity<TextField>; 4] {
        [
            &self.scrollback,
            &self.font_size,
            &self.reconnect_delay,
            self.commands.input(),
        ]
    }

    /// The pickers, which report choices.
    pub(crate) fn pickers(&self) -> [&Entity<Picker>; 2] {
        [&self.theme, &self.font_family]
    }

    /// The command list, whose input adds a command on Enter.
    pub(crate) fn commands(&self) -> &CommandList {
        &self.commands
    }

    /// The scrollback field.
    pub(crate) fn scrollback_field(&self) -> Entity<TextField> {
        self.scrollback.clone()
    }

    /// The font size field.
    pub(crate) fn font_size_field(&self) -> Entity<TextField> {
        self.font_size.clone()
    }

    /// The terminal theme picker.
    pub(crate) fn theme_picker(&self) -> Entity<Picker> {
        self.theme.clone()
    }

    /// The font family picker.
    pub(crate) fn font_picker(&self) -> Entity<Picker> {
        self.font_family.clone()
    }

    /// The local echo check row.
    pub(crate) fn echo(&self) -> &CheckRow {
        &self.echo
    }

    /// The reconnect delay field.
    pub(crate) fn reconnect_delay_field(&self) -> Entity<TextField> {
        self.reconnect_delay.clone()
    }

    /// The fields of the page, under the page switcher.
    pub(crate) fn render(&self, form: Form, state: &FormState, theme: Theme) -> Form {
        let mut form = form
            .field(
                Field::new(SCROLLBACK, self.scrollback.clone())
                    .error(state.field_error(SCROLLBACK)),
            )
            .field(Field::new("Terminal theme", self.theme.clone()))
            .field(Field::new("Font family", self.font_family.clone()))
            .field(
                Field::new(FONT_SIZE, self.font_size.clone()).error(state.field_error(FONT_SIZE)),
            )
            .checkbox(self.echo.checkbox())
            .checkbox(self.reconnect.checkbox());
        // The delay only means anything while the switch is on (`docs/00` §16.9.8).
        if self.reconnect.is_on() {
            form = form.field(
                Field::new(RECONNECT_DELAY, self.reconnect_delay.clone())
                    .error(state.field_error(RECONNECT_DELAY))
                    .help("Seconds between attempts, 1 to 60. Attempts do not stop by themselves."),
            );
        }
        for row in self.commands.rows(theme) {
            form = form.field(row);
        }
        form.field(
            Field::new("Commands after connecting", self.commands.input().clone()).help(
                "Sent in order, each with Enter, once the device shows a prompt. Never sent to a console.",
            ),
        )
    }
}
