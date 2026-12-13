//! Settings > General > Layouts (`docs/11` M2-T14): the layouts the user
//! saved, with a filter, Open, Rename in place (Enter saves, Escape keeps the
//! name) and Delete…, and Settings > Security > Wipe Vault….

use gpui::{AppContext, Context, Entity, Focusable, SharedString, Window};
use nsn_backend::SavedLayoutInfo;

use super::{Hosted, HostedDialog, SettingsWindow, SettingsWindowEvent};
use crate::shell::format_date;
use crate::widgets::{
    Button, ButtonVariant, Field, Form, Modal, ModalEvent, TextField, TextFieldEvent, Tone,
};

/// What the user types to confirm wiping the vault.
pub const WIPE_CONFIRMATION: &str = "wipe vault";

/// Whether `layout` matches the lower-case `filter` by name or date.
fn matches(layout: &SavedLayoutInfo, filter: &str) -> bool {
    filter.is_empty()
        || layout.name.to_lowercase().contains(filter)
        || format_date(layout.updated_at)
            .to_lowercase()
            .contains(filter)
}

impl SettingsWindow {
    /// The saved layouts as last read.
    #[must_use]
    pub fn layouts(&self) -> &[SavedLayoutInfo] {
        &self.layouts
    }

    /// The field that narrows the Layouts list.
    #[must_use]
    pub fn layout_filter(&self) -> Entity<TextField> {
        self.layout_filter.clone()
    }

    /// The name field of the layout being renamed, if one is.
    #[must_use]
    pub fn layout_rename_field(&self) -> Option<Entity<TextField>> {
        self.layout_renaming
            .as_ref()
            .map(|(_, field)| field.clone())
    }

    /// The Layouts group of the General page, when the backend keeps layouts.
    pub(super) fn layouts_extras(&mut self, form: Form, cx: &mut Context<Self>) -> Form {
        if self.services.workspace.is_none() {
            return form;
        }
        let mut rows = Form::new();
        if self.layouts.is_empty() {
            rows = rows.status(
                "settings-no-layouts",
                Tone::Muted,
                "No saved layouts yet. Choose Save Layout… in the Window menu to keep this window's tabs and splits.",
            );
            return form.section(Some("Layouts"), rows);
        }
        rows = rows.field(Field::new("Filter", self.layout_filter.clone()));
        let filter = self.layout_filter.read(cx).text().trim().to_lowercase();
        let shown = self
            .layouts
            .iter()
            .filter(|layout| matches(layout, &filter))
            .cloned()
            .collect::<Vec<_>>();
        if shown.is_empty() {
            rows = rows.status(
                "settings-no-layout-match",
                Tone::Muted,
                "No layout matches the filter.",
            );
        }
        for layout in shown {
            rows = rows.field(self.layout_row(&layout, cx));
        }
        form.section(Some("Layouts"), rows)
    }

    /// One row of the list: the name with Open, Rename and Delete…, or the
    /// name field while that layout is being renamed.
    fn layout_row(&mut self, layout: &SavedLayoutInfo, cx: &mut Context<Self>) -> Field {
        let theme = self.theme;
        let id = layout.id.clone();
        let renaming = self
            .layout_renaming
            .as_ref()
            .filter(|(editing, _)| *editing == id)
            .map(|(_, field)| field.clone());
        let button = |key: &str, label: &'static str, name: SharedString| {
            Button::labelled(
                SharedString::from(format!("layout-{key}-{id}")),
                label,
                name,
                theme,
            )
        };
        if let Some(field) = renaming {
            return Field::new("Name", field)
                .help("Enter saves the name; Escape keeps the old one.")
                .accessory(
                    button("save", "Save", "Save".into())
                        .variant(ButtonVariant::Primary)
                        .on_click(cx.listener(move |this, _event, window, cx| {
                            this.save_layout_name(window, cx);
                        })),
                )
                .accessory(
                    button("cancel", "Cancel", "Cancel".into()).on_click(cx.listener(
                        |this, _event, window, cx| {
                            this.cancel_layout_rename(window, cx);
                        },
                    )),
                );
        }
        let (open, rename, delete) = (layout.clone(), layout.clone(), layout.clone());
        Field::row(layout.name.clone())
            .help(format!("Saved {}", format_date(layout.updated_at)))
            .accessory(
                button("open", "Open", format!("Open {}", layout.name).into()).on_click(
                    cx.listener(move |_this, _event, _window, cx| {
                        cx.emit(SettingsWindowEvent::OpenLayout(open.id.clone()));
                    }),
                ),
            )
            .accessory(
                button("rename", "Rename", format!("Rename {}", layout.name).into()).on_click(
                    cx.listener(move |this, _event, window, cx| {
                        this.rename_layout(&rename, window, cx);
                    }),
                ),
            )
            .accessory(
                button(
                    "delete",
                    "Delete…",
                    format!("Delete {}", layout.name).into(),
                )
                .variant(ButtonVariant::Danger)
                .on_click(cx.listener(move |this, _event, window, cx| {
                    this.confirm_delete_layout(&delete, window, cx);
                })),
            )
    }

    /// Read the saved layouts again.
    pub fn reload_layouts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.services.workspace.clone() else {
            return;
        };
        let reply = source.layouts();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update(cx, |this, cx| {
                match outcome {
                    Ok(Ok(layouts)) => this.layouts = layouts,
                    Ok(Err(failure)) => this.list_error = Some(failure.text),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Put a name field in `layout`'s row, with the keyboard in it.
    fn rename_layout(
        &mut self,
        layout: &SavedLayoutInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme;
        let field = cx.new(|field_cx| {
            let mut field = TextField::new(
                format!("layout-name-{}", layout.id),
                "Layout name",
                "",
                theme,
                field_cx,
            );
            field.set_text(&layout.name, field_cx);
            field
        });
        cx.subscribe_in(
            &field,
            window,
            |this, _field, event: &TextFieldEvent, window, cx| match event {
                TextFieldEvent::Submit | TextFieldEvent::SubmitBackward => {
                    this.save_layout_name(window, cx);
                }
                TextFieldEvent::Cancelled => this.cancel_layout_rename(window, cx),
                TextFieldEvent::Changed => {}
            },
        )
        .detach();
        let focus = field.read(cx).focus_handle(cx);
        self.layout_renaming = Some((layout.id.clone(), field));
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Save the name being typed, when it is a new one.
    fn save_layout_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, field)) = self.layout_renaming.take() else {
            return;
        };
        let name = field.read(cx).text().trim().to_owned();
        let unchanged = self
            .layouts
            .iter()
            .any(|layout| layout.id == id && layout.name == name);
        let focus = self.root_focus.clone();
        window.focus(&focus, cx);
        cx.notify();
        let Some(source) = self.services.workspace.clone() else {
            return;
        };
        if name.is_empty() || unchanged {
            return;
        }
        let reply = source.rename_layout(&id, name.clone());
        cx.spawn_in(window, async move |this, cx| {
            let outcome = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.note = Some(SharedString::from(match outcome {
                    Ok(Ok(())) => format!("Renamed the layout to {name}"),
                    Ok(Err(failure)) => failure.text,
                    Err(_) => "The layouts did not answer.".to_owned(),
                }));
                this.reload_layouts(window, cx);
            });
        })
        .detach();
    }

    /// Leave the name field and keep the old name.
    fn cancel_layout_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.layout_renaming = None;
        let focus = self.root_focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Ask before deleting `layout`.
    fn confirm_delete_layout(
        &mut self,
        layout: &SavedLayoutInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.services.workspace.clone() else {
            return;
        };
        if !self.can_open() {
            return;
        }
        let (id, name) = (layout.id.clone(), layout.name.clone());
        let consequence = format!("The layout {name} is deleted. Its sessions stay as they are.");
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                format!("settings-delete-layout-{id}"),
                "Delete this layout?",
                "Cancel",
                "Delete",
                move |_window, _cx| Form::new().text(consequence.clone()),
                self.theme,
                modal_cx,
            )
            .with_danger()
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            move |this, _modal, event: &ModalEvent, window, cx| {
                if *event == ModalEvent::Confirmed {
                    let reply = source.delete_layout(&id);
                    let name = name.clone();
                    cx.spawn_in(window, async move |this, cx| {
                        let outcome = reply.await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.note = Some(SharedString::from(match outcome {
                                Ok(Ok(())) => format!("Deleted the layout {name}"),
                                Ok(Err(failure)) => failure.text,
                                Err(_) => "The layouts did not answer.".to_owned(),
                            }));
                            this.reload_layouts(window, cx);
                        });
                    })
                    .detach();
                }
                this.dialog_finished(window, cx);
            },
        );
        let opener = self.root_focus.clone();
        modal.update(cx, |modal, modal_cx| modal.open(&opener, window, modal_cx));
        self.dialog = Some(HostedDialog {
            kind: Hosted::Alert(modal),
            _subscription: subscription,
        });
        cx.notify();
    }

    /// The Wipe group of the Security page.
    pub(super) fn wipe_extras(&mut self, form: Form, cx: &mut Context<Self>) -> Form {
        if !self.vault.as_ref().is_some_and(|info| info.state.exists) {
            return form;
        }
        let theme = self.theme;
        form.section(
            Some("Wipe"),
            Form::new().field(
                Field::row("Wipe vault")
                    .help("Delete the vault, every secret in it and its key in the system keychain. Credential profiles keep their names and users but lose their secrets. This cannot be undone.")
                    .accessory(
                        Button::new("vault-wipe", "Wipe Vault…", theme)
                            .variant(ButtonVariant::Danger)
                            .on_click(cx.listener(|this, _event, window, cx| {
                                this.confirm_wipe_vault(window, cx);
                            })),
                    ),
            ),
        )
    }

    /// Ask, with a typed confirmation, before wiping the vault.
    pub fn confirm_wipe_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.services.vault.clone() else {
            return;
        };
        if !self.can_open() {
            return;
        }
        let consequence = format!(
            "The vault, every password, key passphrase and secret command in it, and its key in the system keychain are deleted. Credential profiles keep their names and users but lose their secrets. This cannot be undone. Type \u{201c}{WIPE_CONFIRMATION}\u{201d} to confirm."
        );
        let modal = cx.new(|modal_cx| {
            Modal::alert(
                "settings-wipe-vault",
                "Wipe the vault?",
                "Cancel",
                "Wipe Vault",
                move |_window, _cx| Form::new().text(consequence.clone()),
                self.theme,
                modal_cx,
            )
            .with_danger()
            .with_typed_confirmation(
                WIPE_CONFIRMATION,
                format!("Type \u{201c}{WIPE_CONFIRMATION}\u{201d} to confirm"),
                WIPE_CONFIRMATION,
                modal_cx,
            )
        });
        let subscription = cx.subscribe_in(
            &modal,
            window,
            move |this, _modal, event: &ModalEvent, window, cx| {
                if *event == ModalEvent::Confirmed {
                    let reply = vault.wipe();
                    cx.spawn_in(window, async move |this, cx| {
                        let outcome = reply.await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.note = Some(SharedString::from(match outcome {
                                Ok(Ok(())) => "The vault was wiped".to_owned(),
                                Ok(Err(failure)) => failure.detail,
                                Err(_) => "The vault did not answer.".to_owned(),
                            }));
                            this.reload_lists(window, cx);
                            cx.emit(SettingsWindowEvent::CatalogChanged);
                        });
                    })
                    .detach();
                }
                this.dialog_finished(window, cx);
            },
        );
        let opener = self.root_focus.clone();
        modal.update(cx, |modal, modal_cx| modal.open(&opener, window, modal_cx));
        self.dialog = Some(HostedDialog {
            kind: Hosted::Alert(modal),
            _subscription: subscription,
        });
        cx.notify();
    }
}
