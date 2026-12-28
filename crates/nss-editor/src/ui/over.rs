//! Pages over the open tab: each fills everything under the top bar until it is left. One more is
//! a variant of [`Over`] with an arm in each of its methods; it is opened with [`App::open_over`].
//!
//! For all of them, here: no key reaches what is behind the page (see `App::handle_shortcuts`),
//! Esc and "Back" go a step back and in the end close it, the focus then returns to the control
//! that opened it, and a file that changes behind it closes it with a note; the app's own
//! formatting (on save) carries it over instead ([`Over::follow`]). A page itself draws its
//! columns ([`columns`]) and lists ([`list`]), and says how it goes on ([`Next`]).

use std::path::Path;
use std::time::Instant;

use eframe::egui::{
    self, Align, EventFilter, FontSelection, Id, Key, Label, Layout, Modifiers, Rangef, Rect,
    RichText, ScrollArea, Sense, Stroke, TextStyle, UiBuilder, Vec2, WidgetInfo, accesskit::Role,
    pos2, text::LayoutJob, vec2,
};

use nss_model::Root;
use nss_model::edit::{EditError, TextEdit, apply_edits};

use crate::app::{App, MIN_WIDTH_WITH_COLUMNS};
use crate::document::EditKind;
use crate::ui::apply::ApplyPage;
use crate::ui::direction::{cut, fit, line, shown};
use crate::ui::image_picker::IconPage;
use crate::ui::inspector::{AddPage, doc_version};
use crate::ui::situation::{self, SituationPage};
use crate::ui::style::{self, palette, subheading};
use crate::ui::top_bar::flat;
use crate::ui::{find, focus_ring, start};

/// The heights of a page's own heading and of that of a column.
pub(crate) const HEADING: f32 = 52.0;
pub(crate) const COLUMN_HEADING: f32 = 44.0;
/// The heights of a row with one line and with two.
const ROW: f32 = 38.0;
pub(crate) const TALL_ROW: f32 = 50.0;
/// The height of a small heading between the rows of a list.
const HEADING_ROW: f32 = 28.0;
/// From the edge of a column to what is behind its rows, and from there to their text.
pub(crate) const INSET: f32 = 8.0;
pub(crate) const MARGIN: f32 = 10.0;

/// The page that is open.
pub(crate) enum Over {
    /// Apply, and Switch back's Restore. It can't be left while its plan runs.
    Apply(Box<ApplyPage>),
    AddProperty(Box<AddPage>),
    Icon(Box<IconPage>),
    /// Find in the project. What is searched for stays in the app, for the next time.
    Find,
    Situation(Box<SituationPage>),
    /// Another project to open. What is chosen is in the app, as without a project it is no page.
    Start,
}

/// How a page goes on after a frame.
pub(crate) enum Next {
    Stay(Over),
    /// Closes it; the focus goes back to what opened it.
    Leave,
    /// It has done what it is for, and says itself where the focus goes.
    Done,
    /// Another page takes its place.
    Open(Over),
}

impl Over {
    /// The file it is about, if it is about one.
    fn file(&self) -> Option<&Path> {
        match self {
            Over::AddProperty(p) => Some(p.file()),
            Over::Icon(p) => Some(p.file()),
            Over::Apply(_) | Over::Find | Over::Situation(_) | Over::Start => None,
        }
    }

    /// The version of the file it is about.
    fn version(&self, app: &App) -> Option<u64> {
        self.file().and_then(|file| doc_version(app, file))
    }

    /// Finds what the page is about again in `root`, its file's text after `edits`, which only
    /// format it. `false`: it can't, and is as it was.
    fn follow(&mut self, root: &Root, edits: &[TextEdit]) -> bool {
        match self {
            Over::AddProperty(p) => p.follow(root, edits),
            Over::Icon(p) => p.follow(root, edits),
            Over::Apply(_) | Over::Find | Over::Situation(_) | Over::Start => true,
        }
    }

    /// What the page is called: its heading, and its name for assistive technology.
    fn name(&self) -> String {
        match self {
            Over::Apply(p) => p.name().into(),
            Over::AddProperty(p) => format!("Add to '{}'", p.name()),
            Over::Icon(p) => format!("Icon for '{}'", p.name()),
            Over::Find => find::PAGE.into(),
            Over::Situation(_) => situation::PAGE.into(),
            Over::Start => start::PAGE.into(),
        }
    }

    /// Whether a text field of its own takes this Esc, which empties it, or a prompt, which closes.
    fn empties_a_field(&mut self) -> bool {
        match self {
            Over::AddProperty(p) => p.empty_search(),
            Over::Icon(p) => p.empty_filter(),
            // What was searched for is kept.
            Over::Apply(_) | Over::Find | Over::Start => false,
            Over::Situation(p) => p.stop_saving(),
        }
    }

    /// One step back: a narrow window's column before this one, else out of the page.
    fn back(self, app: &mut App, narrow: bool) -> Next {
        match self {
            Over::Apply(p) => p.back(app, narrow),
            Over::AddProperty(p) => p.back(app, narrow),
            Over::Icon(p) => p.back(narrow),
            Over::Find => find::back(app, narrow),
            Over::Situation(p) => p.back(app, narrow),
            Over::Start => start::back(app, narrow),
        }
    }

    /// Drops what it keeps in the app's own state.
    fn forget(&mut self, app: &mut App) {
        match self {
            Over::Apply(p) => p.forget(app),
            Over::AddProperty(p) => p.forget(app),
            Over::Icon(p) => p.forget(app),
            Over::Find | Over::Start => {}
            Over::Situation(p) => p.forget(app),
        }
    }

    /// Whether it has to stay: there is no way out of it then.
    pub(crate) fn is_busy(&self) -> bool {
        matches!(self, Over::Apply(p) if p.is_running())
    }

    fn show(self, app: &mut App, ui: &mut egui::Ui) -> Next {
        match self {
            Over::Apply(p) => p.show(app, ui),
            Over::AddProperty(p) => p.show(app, ui),
            Over::Icon(p) => p.show(app, ui),
            Over::Find => find::page(app, ui),
            Over::Situation(p) => p.show(app, ui),
            Over::Start => start::page(app, ui),
        }
    }
}

impl App {
    /// Whether an Apply or Restore runs: its page can't be left then, and the window not closed.
    pub(crate) fn is_applying(&self) -> bool {
        self.over.as_ref().is_some_and(Over::is_busy)
    }

    /// Opens `page`; `opener` (if any) gets the focus back when it is left.
    pub(crate) fn open_over(&mut self, page: Over, opener: impl Into<Option<Id>>) {
        if self.is_applying() {
            return;
        }
        self.end_typing();
        self.over_version = page.version(self);
        self.over = Some(page);
        self.over_opener = opener.into();
    }

    /// Closes the page, if one is open, and has the focus go back to what opened it. What was
    /// chosen on it and not written is dropped.
    pub(crate) fn close_over(&mut self) {
        if self.drop_over() {
            self.return_focus(self.over_opener);
        }
    }

    /// [`Self::close_over`] when the page's opener is out of sight; whether one was open.
    pub(crate) fn drop_over(&mut self) -> bool {
        if self.is_applying() {
            return false;
        }
        let mut page = self.over.take();
        if let Some(page) = &mut page {
            page.forget(self);
        }
        page.is_some()
    }

    /// Formats `file` with `edits`. An open page about something in it stays, with what is typed
    /// there. `Ok(false)`: it could not, so nothing was changed.
    pub(crate) fn apply_format(
        &mut self,
        file: &Path,
        edits: &[TextEdit],
        now: Instant,
    ) -> Result<bool, EditError> {
        let doc = self.ws.as_ref().and_then(|ws| ws.doc(file));
        let about = |page: &Over| {
            let of = self.ws.as_ref().and_then(|ws| ws.doc(page.file()?));
            of.zip(doc).is_some_and(|(of, doc)| of.path() == doc.path())
        };
        // One that is stale already is about to close.
        let current = self.over_version == doc_version(self, file);
        let stays = current && self.over.as_ref().is_some_and(about);
        if let Some(page) = self.over.as_mut().filter(|_| stays)
            && let Some(doc) = doc
        {
            let (root, _) = Root::parse(&apply_edits(doc.text(), edits)?);
            if !page.follow(&root, edits) {
                return Ok(false);
            }
            // Were the edits refused, it would be about the wrong place: it closes then.
            self.over_version = None;
        }
        self.apply_planned(file, edits, EditKind::Other, now)?;
        if stays {
            self.over_version = doc_version(self, file);
        }
        Ok(true)
    }
}

/// Whether the window has room for one column of a page only.
pub(crate) fn is_narrow(ctx: &egui::Context) -> bool {
    ctx.content_rect().width() < MIN_WIDTH_WITH_COLUMNS
}

/// Closes the page when its file changed behind it (another program wrote it): what it is about
/// may be another entry now, and that would be written to. Call before anything is drawn.
pub(crate) fn close_stale(app: &mut App) {
    let Some(page) = &app.over else { return };
    if app.over_version == page.version(app) {
        return;
    }
    app.status_note = Some(format!(
        "The file changed, so \"{}\" closed; nothing was written",
        page.name()
    ));
    app.close_over();
}

/// Esc, while a page is open. An open list or menu closes first, by itself.
pub(crate) fn escape(app: &mut App, ctx: &egui::Context) {
    if egui::Popup::is_any_open(ctx) || app.complete.is_open(ctx) {
        return;
    }
    let Some(page) = &mut app.over else { return };
    let escape = |i: &mut egui::InputState| i.consume_key(Modifiers::NONE, Key::Escape);
    if !ctx.input_mut(escape) || page.empties_a_field() {
        return;
    }
    if let Some(page) = app.over.take() {
        let next = page.back(app, is_narrow(ctx));
        go_on(app, ctx, next);
    }
}

/// What `next` asks for; the page was taken out of the app.
fn go_on(app: &mut App, ctx: &egui::Context, next: Next) {
    match next {
        Next::Stay(page) => {
            app.over = Some(page);
            return;
        }
        Next::Leave => {
            surrender_focus(ctx);
            app.return_focus(app.over_opener);
        }
        Next::Done => surrender_focus(ctx),
        Next::Open(page) => app.over = Some(page),
    }
    ctx.request_repaint();
}

/// Takes the focus off what is about to go, so that something else can get it.
pub(crate) fn surrender_focus(ctx: &egui::Context) {
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
}

/// The open page, in all of `ui`.
pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let Some(page) = app.over.take() else { return };
    let ctx = ui.ctx().clone();
    let all = ui.available_rect_before_wrap();
    let label = UiBuilder::new().max_rect(all).id_salt("over");
    let label = label.accessibility_label(page.name());
    let next = ui
        .scope_builder(label, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let (top, rest) = all.split_top_bottom_at_y(all.top() + HEADING);
            let back = heading(ui, top, &page.name(), !page.is_busy());
            if back {
                return page.back(app, is_narrow(&ctx));
            }
            let mut body = ui.new_child(UiBuilder::new().id_salt("body").max_rect(rest));
            body.shrink_clip_rect(rest);
            page.show(app, &mut body)
        })
        .inner;
    go_on(app, &ctx, next);
}

/// "Back", when there is a way back, and what the page is about; whether Back was pressed.
pub(crate) fn heading(ui: &mut egui::Ui, rect: Rect, text: &str, has_back: bool) -> bool {
    let line = Stroke::new(1.0, palette(ui.visuals()).hairline);
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, line);
    let place = UiBuilder::new()
        .max_rect(rect.shrink2(vec2(INSET, 0.0)))
        .layout(Layout::left_to_right(Align::Center));
    let mut ui = ui.new_child(place);
    let mut back = false;
    if has_back {
        let button = ui.add(flat("← Back"));
        button.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Back"));
        back = button.clicked();
    }
    ui.add_space(if has_back { INSET } else { MARGIN });
    cut(&mut ui, subheading(text));
    back
}

/// Columns beside each other, the first ones with the given widths and the last with the rest, on
/// the panel's colour. A narrow window has only number `step`.
pub(crate) fn columns(
    ui: &mut egui::Ui,
    widths: &[f32],
    step: usize,
    mut draw: impl FnMut(&mut egui::Ui, usize),
) {
    let look = palette(ui.visuals());
    let mut left = ui.max_rect();
    let narrow = is_narrow(ui.ctx());
    for i in 0..=widths.len() {
        if narrow && i != step {
            continue;
        }
        let mut rect = left;
        if !narrow && let Some(width) = widths.get(i) {
            (rect, left) = left.split_left_right_at_x(left.left() + width.round());
            let line = Stroke::new(1.0, look.hairline);
            ui.painter().vline(rect.right() - 0.5, rect.y_range(), line);
            rect.max.x -= 1.0;
        } else if i == widths.len() {
            ui.painter().rect_filled(rect, 0.0, look.panel);
        }
        let place = UiBuilder::new().id_salt(("column", i)).max_rect(rect);
        let mut ui = ui.new_child(place);
        ui.shrink_clip_rect(rect);
        draw(&mut ui, i);
    }
}

/// The heading of a column.
pub(crate) fn column_heading(ui: &mut egui::Ui, text: &str) {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), COLUMN_HEADING));
    let place = rect.shrink2(vec2(INSET + MARGIN, 0.0));
    let place = UiBuilder::new()
        .max_rect(place)
        .layout(Layout::left_to_right(Align::Center));
    cut(&mut ui.new_child(place), subheading(text));
}

/// A small label above the field it names; its id.
pub(crate) fn field_label(ui: &mut egui::Ui, text: &str) -> Id {
    let label = ui.label(RichText::new(text).small().weak());
    ui.add_space(4.0 - ui.spacing().item_spacing.y);
    label.id
}

/// Text of the file, whole, and scrolled when it is long.
pub(crate) fn source_text(ui: &mut egui::Ui, text: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(RichText::new("Written as").weak());
        if !text.contains('\n') {
            ui.add(Label::new(shown(ui, RichText::new(text).monospace())).wrap());
        }
    });
    if text.contains('\n') {
        ui.add_space(4.0);
        ScrollArea::vertical()
            .id_salt("written")
            .max_height(140.0)
            .show(ui, |ui| {
                ui.label(shown(ui, RichText::new(text).monospace()))
            });
    }
}

/// `content` with room for [`end_buttons`] below it, which are in sight however low the window is:
/// it scrolls when it is higher.
pub(crate) fn above_buttons<R>(
    ui: &mut egui::Ui,
    id: &str,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    const SPACE: f32 = 16.0;
    let room = ui.available_height() - SPACE - ui.spacing().interact_size.y;
    let shown = ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, true])
        .max_height(room)
        .min_scrolled_height(0.0)
        .show(ui, content);
    ui.add_space(SPACE);
    shown.inner
}

/// The button that does what the page is for, and "Cancel"; which was pressed. `why_not`: why the
/// first can't be yet.
pub(crate) fn end_buttons(ui: &mut egui::Ui, text: &str, why_not: Option<&str>) -> (bool, bool) {
    let [done, cancel] = both_end_buttons(ui, text, why_not);
    (done.clicked(), cancel.clicked())
}

/// The buttons of [`end_buttons`].
pub(crate) fn both_end_buttons(
    ui: &mut egui::Ui,
    text: &str,
    why_not: Option<&str>,
) -> [egui::Response; 2] {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = INSET;
        [main_button(ui, text, why_not), ui.add(flat("Cancel"))]
    })
    .inner
}

/// The button that does what a page or dialog is for. `why_not`: why it can't be yet.
pub(crate) fn main_button(ui: &mut egui::Ui, text: &str, why_not: Option<&str>) -> egui::Response {
    let button = ui.scope(|ui| {
        if why_not.is_none() {
            style::primary(ui.style_mut());
        }
        ui.add_enabled(why_not.is_none(), egui::Button::new(subheading(text)))
    });
    let button = button.inner;
    if let Some(why) = why_not {
        ui.ctx()
            .accesskit_node_builder(button.id, |n| n.set_description(why));
    }
    button.on_disabled_hover_text(shown(ui, why_not.unwrap_or_default()))
}

/// A row of a [`list`].
#[derive(Default)]
pub(crate) struct Item<'a> {
    pub title: &'a str,
    /// What assistive technology calls it, and says of it.
    pub name: String,
    pub description: String,
    /// The line below the title.
    pub about: Option<&'a str>,
    /// Small, at the right end.
    pub aside: Option<String>,
    /// Room for a picture before the text.
    pub picture: f32,
    /// What else its tooltip says.
    pub hint: Option<&'a str>,
    /// The title with its own fonts and colours.
    pub job: Option<LayoutJob>,
    /// A small heading above it, over it and those that follow. A list has at most one.
    pub heading: Option<&'a str>,
}

/// What a frame of a [`list`] ended with.
#[derive(Default)]
pub(crate) struct Listed {
    /// The keyboard is at one of its rows.
    pub focused: bool,
    /// The row that is chosen now, when that is another one.
    pub chosen: Option<usize>,
    /// Tab came to this row, which isn't chosen.
    pub entered: Option<usize>,
    /// Enter or a double click on the chosen row.
    pub enter: bool,
    /// A click on it.
    pub click: bool,
}

/// A list to choose one of `items` from, named `name`. Tab gets to the chosen row, or the first;
/// the arrows, Home and End go through them and choose. `focus`: that row gets the focus now.
pub(crate) fn list(
    ui: &mut egui::Ui,
    name: &str,
    items: &[Item],
    chosen: Option<usize>,
    focus: bool,
) -> Listed {
    let tall = items.iter().any(|item| item.about.is_some());
    let list = Rows {
        heading: items
            .iter()
            .enumerate()
            .find_map(|(i, item)| Some((i, item.heading?))),
        ..all_rows(name, items.len(), tall, chosen, focus)
    };
    choose(ui, &list, chosen, focus, |ui, place| {
        let i = place.index;
        row(ui, place, &items[i], chosen == Some(i), Sense::CLICK)
    })
}

/// [`list`] of `count` rows that `draw` makes: only those in sight are.
pub(crate) fn list_of(
    ui: &mut egui::Ui,
    name: &str,
    count: usize,
    tall: bool,
    chosen: Option<usize>,
    focus: bool,
    draw: impl FnMut(&mut egui::Ui, &Place) -> egui::Response,
) -> Listed {
    let list = all_rows(name, count, tall, chosen, focus);
    choose(ui, &list, chosen, focus, draw)
}

fn all_rows(name: &str, count: usize, tall: bool, chosen: Option<usize>, focus: bool) -> Rows<'_> {
    let stop = chosen.unwrap_or(0);
    Rows {
        name,
        count,
        tall: if tall { count } else { 0 },
        stop,
        reveal: focus.then_some(stop),
        heading: None,
    }
}

fn choose(
    ui: &mut egui::Ui,
    list: &Rows,
    chosen: Option<usize>,
    focus: bool,
    mut draw: impl FnMut(&mut egui::Ui, &Place) -> egui::Response,
) -> Listed {
    let first = focus && list.count > 0;
    if first {
        ui.memory_mut(|m| m.request_focus(row_id(list.name, list.stop)));
    }
    let mut out = rows(ui, list, |ui, place| draw(ui, &place));
    if first {
        out.chosen = out.chosen.or(Some(list.stop));
    }
    out.chosen = out.chosen.filter(|to| chosen != Some(*to));
    out.entered = out.entered.filter(|i| chosen != Some(*i));
    out
}

/// The rows of a list that are to be drawn.
pub(crate) struct Rows<'a> {
    /// What the list is called.
    pub name: &'a str,
    pub count: usize,
    /// The first so many have two lines.
    pub tall: usize,
    /// The row that Tab gets to.
    pub stop: usize,
    /// Scrolls to this one.
    pub reveal: Option<usize>,
    /// A small heading, and the row it is above.
    pub heading: Option<(usize, &'a str)>,
}

/// Where a row of a list is drawn.
pub(crate) struct Place {
    pub index: usize,
    pub rect: Rect,
    id: Id,
    stop: bool,
}

/// The widget that row `i` of the list `name` is.
pub(crate) fn row_id(name: &str, i: usize) -> Id {
    Id::unique(("list-row", name, i))
}

/// A scrolled list of which only the rows in sight are drawn, by `draw`, and those that the
/// keyboard is or gets at. `chosen` is what a click or a key asks for, also when it is chosen.
pub(crate) fn rows(
    ui: &mut egui::Ui,
    list: &Rows,
    mut draw: impl FnMut(&mut egui::Ui, Place) -> egui::Response,
) -> Listed {
    let mut out = Listed::default();
    let builder = UiBuilder::new()
        .accessibility_role(Role::ListBox)
        .accessibility_label(list.name);
    let above = |i: usize| match list.heading {
        Some((at, _)) if i >= at => HEADING_ROW,
        _ => 0.0,
    };
    let top = |i: usize| i as f32 * ROW + i.min(list.tall) as f32 * (TALL_ROW - ROW) + above(i);
    // Of row `i`, without a heading that comes after it.
    let bottom = |i: usize| top(i + 1) - above(i + 1) + above(i);
    let id = |i: usize| row_id(list.name, i);
    let focused = ui.memory(|m| m.focused());
    let asked = |ui: &egui::Ui, i: usize| {
        ui.input(|input| input.has_accesskit_action_request(id(i), egui::accesskit::Action::Focus))
    };
    ui.scope_builder(builder, |ui| {
        ScrollArea::vertical()
            .id_salt(list.name)
            .auto_shrink(false)
            .show_viewport(ui, |ui, view| {
                let area = ui.max_rect();
                let rect = |i: usize| {
                    let y = Rangef::new(area.top() + top(i), area.top() + bottom(i));
                    Rect::from_x_y_ranges(area.x_range(), y)
                };
                ui.set_height(top(list.count) + INSET);
                if let Some(i) = list.reveal {
                    ui.scroll_to_rect(rect(i), None);
                }
                if let Some((at, text)) = list.heading {
                    let place = Rect::from_x_y_ranges(
                        area.x_range().shrink(INSET + MARGIN),
                        Rangef::new(rect(at).top() - HEADING_ROW, rect(at).top()),
                    );
                    let layout = Layout::left_to_right(Align::Max);
                    let mut ui = ui.new_child(UiBuilder::new().max_rect(place).layout(layout));
                    ui.add(Label::new(RichText::new(text).small().weak()).truncate());
                }
                for i in 0..list.count {
                    let seen = bottom(i) >= view.top() && top(i) <= view.bottom();
                    let keyboard = i == list.stop || (focused.is_some() && focused == Some(id(i)));
                    if !(seen || keyboard || asked(ui, i)) {
                        continue;
                    }
                    let place = Place {
                        index: i,
                        rect: rect(i),
                        id: id(i),
                        stop: i == list.stop,
                    };
                    let r = draw(ui, place);
                    if r.gained_focus() {
                        out.entered = Some(i);
                    }
                    if r.has_focus() {
                        out.focused = true;
                        match list_keys(ui, r.id, i, list.count) {
                            Some(Move::Enter) => (out.chosen, out.enter) = (Some(i), true),
                            Some(Move::To(to)) => {
                                out.chosen = Some(to);
                                ui.memory_mut(|m| m.request_focus(id(to)));
                                ui.scroll_to_rect(rect(to), None);
                            }
                            None => {}
                        }
                    }
                    if r.clicked() {
                        r.request_focus();
                        out.chosen = Some(i);
                        out.click = true;
                    }
                    out.enter |= r.double_clicked();
                }
            });
    });
    out
}

enum Move {
    To(usize),
    Enter,
}

/// The keys of the focused row `i` of `count`.
fn list_keys(ui: &egui::Ui, id: Id, i: usize, count: usize) -> Option<Move> {
    let ours = EventFilter {
        vertical_arrows: true,
        ..EventFilter::default()
    };
    let last = count.saturating_sub(1);
    let keys = [
        Key::Enter,
        Key::ArrowUp,
        Key::ArrowDown,
        Key::Home,
        Key::End,
    ];
    Some(match take_key(ui, id, ours, &keys)? {
        Key::Enter => Move::Enter,
        Key::ArrowUp => Move::To(i.saturating_sub(1)),
        Key::ArrowDown => Move::To((i + 1).min(last)),
        Key::Home => Move::To(0),
        _ => Move::To(last),
    })
}

/// One of `keys` that was pressed while the widget `id` has the focus: it is for this widget, and
/// egui doesn't go to its neighbour with it. `ours` are those egui is to leave to it.
pub(crate) fn take_key(ui: &egui::Ui, id: Id, ours: EventFilter, keys: &[Key]) -> Option<Key> {
    ui.memory_mut(|m| m.set_focus_lock_filter(id, ours));
    let pressed = |key: &Key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, *key));
    let key = keys.iter().copied().find(|key| pressed(key))?;
    // It would in the frame in which the widget got the focus.
    ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    Some(key)
}

/// Draws `item` at `place`. `sense`: what the pointer can do with it.
pub(crate) fn row(
    ui: &mut egui::Ui,
    place: &Place,
    item: &Item,
    chosen: bool,
    mut sense: Sense,
) -> egui::Response {
    let id = place.id;
    let back = place.rect.shrink2(vec2(INSET, 0.0));
    if ui.input(|i| i.has_accesskit_action_request(id, egui::accesskit::Action::Focus)) {
        ui.memory_mut(|m| m.request_focus(id));
    }
    if place.stop || ui.memory(|m| m.has_focus(id)) {
        sense |= Sense::FOCUSABLE;
    }
    let r = ui.interact(back, id, sense);
    r.widget_info(|| WidgetInfo::labeled(Role::ListBoxOption, true, &item.name));
    ui.ctx().accesskit_node_builder(id, |n| {
        n.set_selected(chosen);
        n.set_description(item.description.as_str());
    });
    let look = palette(ui.visuals());
    let fill = match () {
        () if chosen => Some(look.soft_accent),
        () if r.hovered() => Some(look.hover),
        () => None,
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(back, 4.0, fill);
    }
    let mut inner = back.shrink2(vec2(MARGIN, 0.0));
    if item.picture > 0.0 {
        inner.min.x += item.picture + MARGIN;
    }
    let mut right = inner.right();
    if let Some(aside) = &item.aside {
        let font = TextStyle::Small.resolve(ui.style());
        let text = line(ui.ctx(), aside, font, look.muted);
        right -= text.size().x;
        let at = pos2(right, back.center().y - text.size().y / 2.0);
        ui.painter().galley(at, text, look.muted);
        right -= MARGIN;
    }
    let font = match chosen {
        true => FontSelection::Style(style::subheading_style()),
        false => FontSelection::Default,
    };
    let one_line = |text: &str, font: FontSelection, color| {
        LayoutJob::simple_singleline(text.into(), font.resolve(ui.style()), color)
    };
    let fit = |job: LayoutJob| fit(ui.ctx(), job, (right - inner.left()).max(0.0));
    let title = item.job.clone();
    let title = fit(title.unwrap_or_else(|| one_line(item.title, font, look.text)));
    let about = item
        .about
        .map(|t| fit(one_line(t, TextStyle::Small.into(), look.muted)));
    let height = title.size().y + about.as_ref().map_or(0.0, |a| a.size().y);
    let at = pos2(inner.left(), back.center().y - height / 2.0);
    let below = at + vec2(0.0, title.size().y);
    let cut = title.elided || about.as_ref().is_some_and(|a| a.elided);
    ui.painter().galley(at, title, look.text);
    if let Some(about) = about {
        ui.painter().galley(below, about, look.muted);
    }
    focus_ring(ui, &r);
    let whole = cut.then(|| match item.about {
        Some(about) => format!("{}: {about}", item.title),
        None => item.title.to_string(),
    });
    let lines: Vec<&str> = whole.as_deref().into_iter().chain(item.hint).collect();
    match lines.is_empty() {
        true => r,
        false => r.on_hover_text(shown(ui, lines.join("\n"))),
    }
}
