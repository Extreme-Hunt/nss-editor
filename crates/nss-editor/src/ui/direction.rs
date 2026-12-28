//! Text with both directions, such as "VS Code" in an Arabic title. egui shapes a stretch of text in
//! one direction, that of its first letter, so the letters of the other come out mirrored. Split
//! where the direction changes, each word reads right. The order of the words in such a line stays
//! that of the text: that is egui's to lay out.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use eframe::egui::cache::CacheTrait;
use eframe::egui::epaint::text::{ByteIndex, Row};
use eframe::egui::epaint::util::hash;
use eframe::egui::text::{LayoutJob, LayoutSection, TextWrapping};
use eframe::egui::{
    self, Align, Color32, FontId, FontSelection, Galley, Label, Response, RichText, TextBuffer, Ui,
    WidgetText,
};

/// `job` with a section for each change of direction.
pub(crate) fn by_direction(mut job: LayoutJob) -> LayoutJob {
    let runs = right_to_left(&job.text);
    if runs.is_empty() {
        return job;
    }
    let cuts: Vec<usize> = runs.iter().flat_map(|r| [r.start, r.end]).collect();
    let mut sections = Vec::new();
    for section in std::mem::take(&mut job.sections) {
        let (start, end) = (section.byte_range.start.0, section.byte_range.end.0);
        let mut from = start;
        let inside = within(&cuts, |c| *c, start, end);
        for (i, to) in inside.iter().copied().chain([end]).enumerate() {
            sections.push(LayoutSection {
                // Before the first part only.
                leading_space: if i == 0 { section.leading_space } else { 0.0 },
                byte_range: ByteIndex(from)..ByteIndex(to),
                ..section.clone()
            });
            from = to;
        }
    }
    job.sections = sections;
    job
}

/// Those of `cuts` between `start` and `end`. They are in order, so few are looked at.
fn within<T>(cuts: &[T], at: impl Fn(&T) -> usize, start: usize, end: usize) -> &[T] {
    let first = cuts.partition_point(|c| at(c) <= start);
    let after = &cuts[first..];
    &after[..after.partition_point(|c| at(c) < end)]
}

/// Where `text` runs from right to left: from the first to the last letter of such words, without
/// the numbers in them, which don't.
fn right_to_left(text: &str) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    // Quick, as this looks at the whole text in every frame.
    if text.is_ascii() {
        return runs;
    }
    let mut goes_on = false;
    for (at, c) in text.char_indices() {
        let end = at + c.len_utf8();
        if is_right_to_left(c) {
            match runs.last_mut().filter(|_| goes_on) {
                Some(run) => run.end = end,
                None => runs.push(at..end),
            }
            goes_on = true;
        } else if c.is_alphanumeric() || c == '\n' {
            goes_on = false;
        }
    }
    runs
}

fn is_right_to_left(c: char) -> bool {
    // Digits run from left to right, those of Arabic too.
    !c.is_numeric()
        && matches!(u32::from(c),
            0x0590..=0x08FF
            | 0xFB1D..=0xFDFF
            | 0xFE70..=0xFEFE
            | 0x10800..=0x10FFF
            | 0x1E800..=0x1EFFF)
}

/// Lays out a text whose letters are counted, for a caret or a mark: see [`letter_by_letter`].
pub(crate) fn lay_out(ctx: &egui::Context, job: LayoutJob) -> Arc<Galley> {
    lay_out_split(ctx, by_direction(job))
}

/// [`lay_out`] for a job that [`by_direction`] made.
pub(crate) fn lay_out_split(ctx: &egui::Context, job: LayoutJob) -> Arc<Galley> {
    let galley = ctx.fonts_mut(|f| f.layout_job(job));
    if galley.text().is_ascii() {
        return galley;
    }
    // egui gives the same one while nothing changed. It is kept, so no other gets its place.
    let key = Arc::as_ptr(&galley) as u64;
    let known = ctx.memory_mut(|m| m.caches.cache::<Kept<Letters>>().get(key));
    let letters = known.unwrap_or_else(|| Letters {
        by_letter: letter_by_letter(galley.clone()),
        _of: galley,
    });
    let by_letter = letters.by_letter.clone();
    ctx.memory_mut(|m| m.caches.cache::<Kept<Letters>>().now.insert(key, letters));
    by_letter
}

/// What [`letter_by_letter`] made of a galley.
#[derive(Clone)]
struct Letters {
    _of: Arc<Galley>,
    by_letter: Arc<Galley>,
}

/// `galley`, whose lines aren't wrapped, with one glyph for each letter. After text that runs from
/// right to left egui has more, without a width: the caret would be too far on from there on, in
/// the lines below, too.
fn letter_by_letter(galley: Arc<Galley>) -> Arc<Galley> {
    if right_to_left(galley.text()).is_empty() {
        return galley;
    }
    let mut out = Galley::clone(&galley);
    for (line, placed) in galley.text().split('\n').zip(&mut out.rows) {
        let wanted = right_to_left(line);
        if wanted.is_empty() {
            continue;
        }
        let mut row = Row::clone(&placed.row);
        let drawn: String = row.glyphs.iter().map(|g| g.chr).collect();
        let runs = right_to_left(&drawn);
        // From the last on, so that those before stay where they are.
        for (run, wanted) in runs.iter().zip(&wanted).rev() {
            let start = drawn[..run.start].chars().count();
            let mut end = start + drawn[run.clone()].chars().count();
            let most = start + line[wanted.clone()].chars().count();
            let mut at = end;
            while at > start && end > most {
                at -= 1;
                let glyph = &row.glyphs[at];
                if glyph.advance_width == 0.0 && glyph.uv_rect.is_nothing() {
                    row.glyphs.remove(at);
                    end -= 1;
                }
            }
        }
        placed.row = Arc::new(row);
    }
    Arc::new(out)
}

/// `text` on one line, however long.
pub(crate) fn line(ctx: &egui::Context, text: &str, font: FontId, color: Color32) -> Arc<Galley> {
    let job = LayoutJob::simple(text.to_string(), font, color, f32::INFINITY);
    lay_out(ctx, job)
}

/// How a field of one line with this font lays out its text, for [`egui::TextEdit::layouter`].
pub(crate) fn in_field(
    font: impl Into<FontSelection>,
) -> impl FnMut(&Ui, &dyn TextBuffer, f32) -> Arc<Galley> {
    let font = font.into();
    move |ui, text, _| {
        let visuals = ui.visuals();
        let color = visuals.override_text_color;
        let color = color.unwrap_or(visuals.widgets.inactive.text_color());
        let font = font.clone().resolve(ui.style());
        let spacing = ui.spacing().extra_text_line_spacing;
        // As egui's own fields have it.
        let height = ui.fonts_mut(|f| f.row_height(&font)) + spacing;
        let mut job = LayoutJob::simple_singleline(text.as_str().to_string(), font, color);
        job.keep_trailing_whitespace = true;
        for section in &mut job.sections {
            section.format.line_height = Some(height);
        }
        lay_out(ui.ctx(), job)
    }
}

/// `text` for a label or a button.
pub(crate) fn shown(ui: &Ui, text: impl Into<RichText>) -> WidgetText {
    let text = text.into();
    if right_to_left(text.text()).is_empty() {
        return text.into();
    }
    by_direction(job_of(ui, text)).into()
}

fn job_of(ui: &Ui, text: RichText) -> LayoutJob {
    let mut job = LayoutJob::default();
    text.append_to(&mut job, ui.style(), FontSelection::Default, Align::Center);
    job
}

/// `job` on one line of `width`, cut off at the end of its text where there is no more room. What
/// it is of stays the whole text.
///
/// egui cuts at the right, where text from right to left has its beginning. Where such a one is to
/// be cut is worked out once, not in every frame.
pub(crate) fn fit(ctx: &egui::Context, mut job: LayoutJob, width: f32) -> Arc<Galley> {
    job.wrap = TextWrapping::truncate_at_width(width);
    job = by_direction(job);
    let galley = ctx.fonts_mut(|f| f.layout_job(job.clone()));
    let runs = right_to_left(&job.text);
    if !galley.elided || runs.is_empty() || job.text.contains('\n') {
        return galley;
    }
    // Other fonts give another width.
    let key = hash((&job, galley.size().x.to_bits()));
    job.wrap = TextWrapping::no_max_width();
    let known = ctx.memory_mut(|m| m.caches.cache::<Kept<usize>>().get(key));
    let end = known.unwrap_or_else(|| place_of_cut(ctx, &job, &runs, width));
    ctx.memory_mut(|m| m.caches.cache::<Kept<usize>>().now.insert(key, end));
    let cut = ctx.fonts_mut(|f| f.layout_job(shortened(&job, &runs, end)));
    let mut cut = Galley::clone(&cut);
    (cut.job, cut.elided) = (galley.job.clone(), true);
    Arc::new(cut)
}

/// What was worked out for the texts drawn in this frame and in the one before; the rest is
/// forgotten.
struct Kept<T> {
    now: HashMap<u64, T>,
    before: HashMap<u64, T>,
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Kept {
            now: HashMap::new(),
            before: HashMap::new(),
        }
    }
}

impl<T: Clone> Kept<T> {
    fn get(&self, key: u64) -> Option<T> {
        self.now.get(&key).or(self.before.get(&key)).cloned()
    }
}

impl<T: Send + Sync + 'static> CacheTrait for Kept<T> {
    fn update(&mut self) {
        self.before = std::mem::take(&mut self.now);
    }

    fn len(&self) -> usize {
        self.now.len() + self.before.len()
    }
}

/// How much of the text of `job` goes in `width`, with "…" after it.
fn place_of_cut(ctx: &egui::Context, job: &LayoutJob, runs: &[Range<usize>], width: f32) -> usize {
    let width_to = |end| {
        let job = shortened(job, runs, end);
        ctx.fonts_mut(|f| f.layout_job(job)).size().x
    };
    let whole = lay_out(ctx, job.clone());
    let room = width - width_to(0);
    let end = end_within(&whole, runs, room);
    // A letter can be wider as the last one.
    match width_to(end) - width {
        over if over > 0.0 => end_within(&whole, runs, room - over),
        _ => end,
    }
}

/// How far the text of `whole` goes in `room`: where in it the first letter is that doesn't fit.
fn end_within(whole: &Galley, runs: &[Range<usize>], room: f32) -> usize {
    let text = whole.text();
    let glyphs = &whole.rows[0].glyphs;
    let starts: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    let nth = |byte: usize| starts.partition_point(|at| *at < byte);
    for (i, at) in starts.iter().enumerate().take(glyphs.len()) {
        // The end of the line up to and with this letter.
        let end = match runs.iter().find(|r| r.contains(at)) {
            Some(run) => {
                let (first, last) = (nth(run.start), nth(run.end) - 1);
                let glyph = |i: usize| &glyphs[i.min(glyphs.len() - 1)];
                // The first letter is the last one from the left.
                let right = glyph(last).pos.x + glyph(last).advance_width;
                glyph(first).pos.x + right - glyph(first + last - i).pos.x
            }
            None => glyphs[i].pos.x + glyphs[i].advance_width,
        };
        if end > room {
            return *at;
        }
    }
    text.len()
}

/// `job` with its text up to `end` and "…". In text from right to left that is at its left.
fn shortened(job: &LayoutJob, runs: &[Range<usize>], end: usize) -> LayoutJob {
    let is_inside = runs.iter().any(|r| r.start < end && end < r.end);
    let end = match is_inside {
        true => job.text[..end].trim_end().len(),
        false => end,
    };
    let mut job = job.clone();
    job.text.truncate(end);
    job.text.push('…');
    job.sections
        .retain(|s| s.byte_range.start.0 == 0 || s.byte_range.start.0 < end);
    if let Some(last) = job.sections.last_mut() {
        last.byte_range.end = ByteIndex(job.text.len());
    }
    job
}

/// `text` for a button or a list's box that has `room` for it.
pub(crate) fn short(ui: &Ui, text: impl Into<RichText>, room: f32) -> WidgetText {
    let text = text.into();
    if right_to_left(text.text()).is_empty() {
        return text.into();
    }
    fit(ui.ctx(), job_of(ui, text), room).into()
}

/// [`short`] for the box of a list that is `width` wide, with its arrow.
pub(crate) fn in_box(ui: &Ui, text: impl Into<RichText>, width: f32) -> WidgetText {
    let s = ui.spacing();
    let room = width - 2.0 * s.button_padding.x - s.icon_width - s.icon_spacing;
    short(ui, text, room)
}

/// `text` cut off at `room` for `add`, a widget that has its whole text as its name. The tooltip
/// has it, too, when it is cut off.
pub(crate) fn cut_at(
    ui: &mut Ui,
    text: impl Into<RichText>,
    room: f32,
    add: impl FnOnce(&mut Ui, Arc<Galley>) -> Response,
) -> Response {
    let text = text.into();
    let whole = text.text().to_string();
    let galley = fit(ui.ctx(), job_of(ui, text), room);
    let is_cut = galley.elided;
    let widget = add(ui, galley);
    if is_cut {
        let whole = shown(ui, whole);
        return widget.on_hover_text(whole);
    }
    widget
}

/// A label on one line, cut off where there is no more room; the whole of it is in the tooltip,
/// which egui would give as it does any text.
pub(crate) fn cut(ui: &mut Ui, text: impl Into<RichText>) -> Response {
    let text = text.into();
    if right_to_left(text.text()).is_empty() {
        return ui.add(Label::new(text).truncate());
    }
    cut_at(ui, text, ui.available_width(), |ui, text| {
        ui.add(Label::new(text).show_tooltip_when_elided(false))
    })
}

#[cfg(test)]
mod tests {
    use eframe::egui::FontDefinitions;
    use eframe::egui::epaint::text::{Fonts, TextOptions};

    use super::*;

    fn parts(text: &str) -> Vec<String> {
        let job = LayoutJob::simple_singleline(text.into(), FontId::default(), Color32::WHITE);
        let job = by_direction(job);
        let text_of =
            |s: &LayoutSection| text[s.byte_range.start.0..s.byte_range.end.0].to_string();
        job.sections.iter().map(text_of).collect()
    }

    #[test]
    fn text_is_split_where_its_direction_changes() {
        for (text, wanted) in [
            ("Open with VS Code", &["Open with VS Code"][..]),
            ("פתח", &["פתח"]),
            // Words of one direction stay together, with what is between them.
            ("פתח את זה", &["פתח את זה"]),
            ("פתח VS Code", &["פתח", " VS Code"]),
            ("VS Code (פתח) x", &["VS Code (", "פתח", ") x"]),
            // Numbers run from left to right in it.
            ("עמוד 12 כאן", &["עמוד", " 12 ", "כאן"]),
            ("افتح باستخدام Paint", &["افتح باستخدام", " Paint"]),
        ] {
            assert_eq!(parts(text), wanted, "{text}");
        }
    }

    /// A large text has thousands of sections and as many cuts: each section looks at few of them.
    #[test]
    fn a_section_does_not_look_at_every_cut() {
        const CUTS: usize = 10_000;
        let looked_at = std::cell::Cell::new(0);
        let cuts: Vec<usize> = (0..CUTS).map(|i| i * 10).collect();
        let at = |c: &usize| {
            looked_at.set(looked_at.get() + 1);
            *c
        };
        for section in 0..CUTS {
            let start = section * 10;
            // At its ends there is nothing to split.
            assert!(within(&cuts, at, start, start + 10).is_empty());
            let inside = within(&cuts, at, start + 5, start + 25);
            let wanted = section + 1..(section + 3).min(CUTS);
            assert_eq!(inside, &cuts[wanted]);
        }
        let each = looked_at.get() / CUTS;
        assert!(each < 100, "{each} for each section");
    }

    /// The letters as they stand on the line.
    #[test]
    fn latin_beside_hebrew_is_not_mirrored() {
        let mut fonts = Fonts::new(TextOptions::default(), FontDefinitions::default());
        let mut fonts = fonts.with_pixels_per_point(1.0);
        let text = "פתח VS Code".to_string();
        let job = LayoutJob::simple_singleline(text, FontId::default(), Color32::WHITE);
        let shown = [job.clone(), by_direction(job)].map(|job| {
            let galley = fonts.layout_job(job);
            galley.rows[0]
                .glyphs
                .iter()
                .map(|g| g.chr)
                .collect::<String>()
        });
        // What egui does alone: when this fails the splitting can go.
        assert!(shown[0].contains("edoC"), "{shown:?}");
        assert!(shown[1].contains("VS Code"), "{shown:?}");
    }

    /// The text editor counts on the rows and on the place of each letter in the text.
    #[test]
    fn lines_and_letters_stay_where_they_are() {
        let mut fonts = Fonts::new(TextOptions::default(), FontDefinitions::default());
        let mut fonts = fonts.with_pixels_per_point(1.0);
        let text = "item(title='פתח VS Code')\n\n\titem(title='x')\nפתח\n";
        let job = LayoutJob::simple(
            text.into(),
            FontId::default(),
            Color32::WHITE,
            f32::INFINITY,
        );
        let [alone, split] = [job.clone(), by_direction(job)].map(|job| fonts.layout_job(job));
        let drawn = split.num_vertices;
        let split = letter_by_letter(split);
        assert_eq!((split.text(), split.num_vertices), (text, drawn));
        assert_eq!(split.rows.len(), alone.rows.len());
        // What egui does alone: when this fails `letter_by_letter` can go.
        let hebrew = by_direction(LayoutJob::simple(
            "פתח".into(),
            FontId::default(),
            Color32::WHITE,
            f32::INFINITY,
        ));
        assert_eq!(fonts.layout_job(hebrew).rows[0].glyphs.len(), 5);
        let rows = alone.rows.iter().zip(&split.rows);
        for ((a, b), line) in rows.zip(text.split('\n')) {
            assert_eq!((a.pos, a.size.y), (b.pos, b.size.y));
            let letters: Vec<char> = line.chars().collect();
            assert_eq!(b.glyphs.len(), letters.len(), "{line}");
        }
    }

    #[test]
    fn a_cut_keeps_what_the_section_had() {
        let mut job = LayoutJob::simple_singleline("a פ".into(), FontId::default(), Color32::RED);
        job.sections[0].leading_space = 7.0;
        let job = by_direction(job);
        let spaces: Vec<f32> = job.sections.iter().map(|s| s.leading_space).collect();
        assert_eq!(spaces, [7.0, 0.0]);
        assert!(job.sections.iter().all(|s| s.format.color == Color32::RED));
    }
}
