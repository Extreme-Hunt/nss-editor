//! What the icon picker is open for: a field of an entry, a declaration, a key, or the value of a
//! property that is about to be added. It knows the image that is there now and writes the new one,
//! through the code of its form.

use std::path::Path;

use eframe::egui::{self, Id};
use nss_model::edit::{EditError, TextEdit, set_decl_value};
use nss_model::form::{FieldSpec, FieldState};
use nss_model::image_raw::{ImageChoice, image_raw};
use nss_model::keys::KeyField;
use nss_model::locate::entry_at;
use nss_model::{Entry, Root};

use super::add::AddPage;
use super::fields::{self, decl_value};
use super::{FormCx, InMenu, edit, entry_name, keys, live_root, settle_draft, trial};
use crate::app::App;
use crate::document::EditKind;
use crate::ui::image_picker::IconPage;
use crate::ui::over::{Next, Over};

pub(crate) struct IconFor {
    to: To,
    /// What it is called.
    name: String,
}

enum To {
    Field(FormCx, &'static FieldSpec),
    /// An image declaration.
    Decl(FormCx),
    Key(&'static str, &'static KeyField, Box<keys::Row>),
    /// The page of a property that is about to be added.
    Adding(Box<AddPage>),
}

impl IconFor {
    pub(super) fn field(app: &mut App, cx: &FormCx, spec: &'static FieldSpec) -> IconFor {
        let name = entry_name(app, cx);
        IconFor {
            to: To::Field(cx.clone(), spec),
            name,
        }
    }

    pub(super) fn decl(app: &mut App, cx: &FormCx) -> IconFor {
        let name = entry_name(app, cx);
        IconFor {
            to: To::Decl(cx.clone()),
            name,
        }
    }

    pub(super) fn key(section: &'static str, field: &'static KeyField, row: &keys::Row) -> IconFor {
        IconFor {
            to: To::Key(section, field, Box::new(row.clone())),
            name: field.key.to_string(),
        }
    }

    /// For the value of the property that is chosen on `page`.
    pub(super) fn adding(page: Box<AddPage>) -> IconFor {
        IconFor {
            name: page.name().to_string(),
            to: To::Adding(page),
        }
    }

    /// Opens the picker; `opener` is what was pressed for it.
    pub(super) fn open(self, app: &mut App, opener: Id) {
        let page = IconPage::new(app, self);
        app.open_over(Over::Icon(Box::new(page)), opener);
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn file(&self) -> &Path {
        match &self.to {
            To::Field(cx, _) | To::Decl(cx) => &cx.file,
            To::Key(_, _, row) => &row.file,
            To::Adding(page) => page.file(),
        }
    }

    /// See `Over::follow`.
    pub(crate) fn follow(&mut self, root: &Root, edits: &[TextEdit]) -> bool {
        match &mut self.to {
            To::Field(cx, _) | To::Decl(cx) => cx.follow(root, edits),
            To::Key(section, field, row) => match row.moved(section, field, root, edits) {
                Some(moved) => {
                    **row = moved;
                    true
                }
                None => false,
            },
            To::Adding(page) => page.follow(root, edits),
        }
    }

    /// The image that is there now, as written; empty when there is none.
    pub(crate) fn current(&self) -> String {
        match &self.to {
            To::Field(cx, spec) => {
                let value = cx.entry.prop(spec.name).and_then(|p| p.value_text());
                value.unwrap_or_default()
            }
            To::Decl(cx) => decl_value(&cx.entry).map_or(String::new(), |v| v.text().to_string()),
            To::Key(_, _, row) => row.value_text(),
            To::Adding(page) => page.raw().to_string(),
        }
    }

    /// The entry in the menu the icon is of, for a picture of it. A rule, a key or a declaration
    /// is none.
    pub(crate) fn in_menu(&self, app: &mut App) -> InMenu {
        match &self.to {
            To::Field(cx, _) => cx.in_menu(app),
            To::Adding(page) => page.in_menu(app),
            _ => InMenu::No,
        }
    }

    /// Why nothing can be written there now.
    pub(crate) fn refusal(&self, app: &App) -> Option<String> {
        match &self.to {
            To::Field(cx, _) => fields::refusal(app, cx),
            To::Key(section, field, row) => keys::refusal(app, section, row, field),
            _ => None,
        }
    }

    /// The statement as it is with `choice` in it.
    pub(crate) fn written(&self, app: &mut App, choice: &ImageChoice) -> Result<String, EditError> {
        let raw = |app: &mut App| {
            let root = live_root(app, self.file()).ok_or(EditError::UnknownFile)?;
            Ok(image_raw(&root, choice))
        };
        match &self.to {
            To::Field(cx, spec) => {
                let new = FieldState::Expr(raw(app)?);
                fields::trial(app, cx, spec, &new).map(|t| t.written)
            }
            To::Key(section, field, row) => {
                let new = FieldState::Expr(raw(app)?);
                keys::trial(app, section, field, row, &new).map(|t| t.written)
            }
            To::Adding(page) => {
                let raw = raw(app)?;
                page.try_image(app, raw).map(|t| t.written)
            }
            To::Decl(cx) => {
                let raw = raw(app)?;
                let (root, _) = trial(app, &cx.file, |root| plan_decl(root, cx, &raw))?;
                let entry = entry_at(&root, cx.at).ok_or(EditError::BrokenValue)?;
                Ok(entry.syntax().text().to_string().trim().to_string())
            }
        }
    }

    /// Writes `choice`, when it is another one than there is.
    pub(crate) fn write(self, app: &mut App, ui: &egui::Ui, choice: &ImageChoice) -> Next {
        let current = self.current();
        let new = |root: &Root| {
            let raw = image_raw(root, choice);
            (raw != current.trim()).then_some(FieldState::Expr(raw))
        };
        match self.to {
            To::Field(cx, spec) => {
                app.here.inspector.drop_draft(&cx.key(spec.name));
                fields::commit(app, ui, &cx, spec, EditKind::Other, new);
            }
            To::Key(section, field, row) => {
                app.here.inspector.drop_draft(&row.key(field));
                keys::commit(app, ui, section, field, &row, EditKind::Other, new);
            }
            To::Decl(cx) => {
                let key = cx.key("value");
                app.here.inspector.drop_draft(&key);
                let result = edit(app, &cx.file, EditKind::Other, |root| {
                    let raw = image_raw(root, choice);
                    if raw == current.trim() {
                        return Ok(Vec::new());
                    }
                    plan_decl(root, &cx, &raw)
                });
                settle_draft(app, ui, &key, result);
            }
            To::Adding(mut page) => {
                if let Some(root) = live_root(app, page.file()) {
                    page.set_image(app, image_raw(&root, choice));
                }
                return Next::Open(Over::AddProperty(page));
            }
        }
        Next::Leave
    }

    /// See [`AddPage::forget`].
    pub(crate) fn forget(&self, app: &mut App) {
        if let To::Adding(page) = &self.to {
            page.forget(app);
        }
    }

    /// Leaves everything as it is.
    pub(crate) fn cancel(self) -> Next {
        match self.to {
            To::Adding(mut page) => {
                page.focus_value();
                Next::Open(Over::AddProperty(page))
            }
            _ => Next::Leave,
        }
    }
}

fn plan_decl(root: &Root, cx: &FormCx, raw: &str) -> Result<Vec<TextEdit>, EditError> {
    match entry_at(root, cx.at) {
        Some(e @ Entry::ImageDecl(_)) => set_decl_value(&e, raw),
        _ => Ok(Vec::new()),
    }
}
