//! Installed fonts: a name index built once from the font files' `name` tables, and registering a
//! font with egui under its family name.
//!
//! The index never reads whole font files (the Windows font folder is hundreds of MB): for each
//! file it reads the sfnt table directory and then only the `name` table.

use eframe::egui;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use ttf_parser::name_id;

use crate::shell_font::SHELL_FONT_FAMILY;

/// Name table size beyond which a file is not a sane font.
const MAX_NAME_TABLE: u32 = 1 << 20;
const MAX_TABLES: usize = 512;
const MAX_FACES: u32 = 256;

#[derive(Debug, Clone)]
struct Face {
    path: PathBuf,
    /// Face index inside a `.ttc`/`.otc`, else 0.
    index: u32,
    /// Lowercase family (name ID 1) and typographic family (16).
    families: Vec<String>,
    /// Lowercase full name (name ID 4).
    full: Vec<String>,
    /// OS/2 `usWeightClass` (400 when the font has no OS/2 table).
    weight: u16,
    italic: bool,
    /// A variable font with a weight axis: it serves every weight.
    variable: bool,
    /// [`normalise`]d `families` and `full`, computed once at scan time.
    norm: Vec<String>,
    /// The family as the font spells it (typographic family, else family).
    shown: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct FontIndex {
    faces: Vec<Face>,
}

/// Lowercase, `nerd font` -> `nf`, whitespace removed.
fn normalise(name: &str) -> String {
    name.to_lowercase()
        .replace("nerd font", "nf")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn read_at(f: &mut File, pos: u64, len: usize) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(pos)).ok()?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

/// The style facts of the face at `off`: OS/2 weight class and italic bit, and whether it has an
/// `fvar` table (a variable font).
fn read_style(f: &mut File, off: u64) -> (u16, bool, bool) {
    let os2 = read_table(f, off, b"OS/2", 1 << 16);
    let weight = os2
        .as_deref()
        .and_then(|t| be16(t, 4))
        .filter(|&w| w != 0)
        .unwrap_or(400);
    let italic = os2
        .as_deref()
        .and_then(|t| be16(t, 62))
        .is_some_and(|sel| sel & 1 != 0);
    let variable = read_table(f, off, b"fvar", 1 << 16).is_some();
    (weight, italic, variable)
}

/// The faces of one font file.
fn read_faces(path: &Path) -> Vec<Face> {
    let Ok(mut f) = File::open(path) else {
        return Vec::new();
    };
    let Some(head) = read_at(&mut f, 0, 12) else {
        return Vec::new();
    };
    let offsets: Vec<u32> = if head.starts_with(b"ttcf") {
        let n = be32(&head, 8).unwrap_or(0).min(MAX_FACES) as usize;
        let Some(list) = read_at(&mut f, 12, n * 4) else {
            return Vec::new();
        };
        (0..n).filter_map(|i| be32(&list, i * 4)).collect()
    } else {
        vec![0]
    };
    offsets
        .into_iter()
        .enumerate()
        .filter_map(|(i, off)| read_face(&mut f, path, i as u32, u64::from(off)))
        .collect()
}

/// The table `tag` of the face whose table directory is at `off`: its bytes, when it is at most
/// `max` long.
fn read_table(f: &mut File, off: u64, tag: &[u8; 4], max: u32) -> Option<Vec<u8>> {
    let dir = read_at(f, off, 12)?;
    let kind = dir.get(..4)?;
    if !matches!(kind, [0, 1, 0, 0] | b"OTTO" | b"true" | b"typ1") {
        return None;
    }
    let n = usize::from(be16(&dir, 4)?).min(MAX_TABLES);
    let records = read_at(f, off + 12, n * 16)?;
    let (pos, len) = (0..n).find_map(|i| {
        let r = records.get(i * 16..i * 16 + 16)?;
        (r.get(..4)? == tag).then(|| Some((be32(r, 8)?, be32(r, 12)?)))?
    })?;
    if len == 0 || len > max {
        return None;
    }
    read_at(f, u64::from(pos), len as usize)
}

fn read_face(f: &mut File, path: &Path, index: u32, off: u64) -> Option<Face> {
    let table = read_table(f, off, b"name", MAX_NAME_TABLE)?;
    let names = ttf_parser::name::Table::parse(&table)?.names;
    let (mut families, mut full, mut italic_name) = (Vec::new(), Vec::new(), false);
    let (mut family, mut typographic) = (None, None);
    for n in names {
        let Some(text) = n.to_string() else { continue };
        let lower = text.to_lowercase();
        match n.name_id {
            name_id::FAMILY => {
                family.get_or_insert(text);
                families.push(lower);
            }
            name_id::TYPOGRAPHIC_FAMILY => {
                typographic.get_or_insert(text);
                families.push(lower);
            }
            name_id::FULL_NAME => full.push(lower),
            name_id::TYPOGRAPHIC_SUBFAMILY => italic_name |= lower.contains("italic"),
            _ => {}
        }
    }
    let (weight, italic_bit, variable) = read_style(f, off);
    let norm = families.iter().chain(&full).map(|n| normalise(n)).collect();
    (!families.is_empty() || !full.is_empty()).then(|| Face {
        path: path.to_path_buf(),
        index,
        families,
        full,
        weight,
        italic: italic_bit || italic_name,
        variable,
        norm,
        shown: typographic.or(family),
    })
}

/// Where face `face` of the font file starts: its offset in a collection, else 0.
fn face_offset(f: &mut File, face: u32) -> Option<u64> {
    let head = read_at(f, 0, 12)?;
    if !head.starts_with(b"ttcf") {
        return (face == 0).then_some(0);
    }
    if face >= be32(&head, 8)?.min(MAX_FACES) {
        return None;
    }
    let at = read_at(f, 12 + u64::from(face) * 4, 4)?;
    be32(&at, 0).map(u64::from)
}

/// Largest `cmap` table read.
const MAX_CMAP: u32 = 8 << 20;

/// The private-use code points (U+E000–U+F8FF) `cmap` maps to a glyph, in order.
fn cmap_codes(cmap: ttf_parser::cmap::Table) -> Vec<char> {
    let mut codes = Vec::new();
    for sub in cmap.subtables {
        // Unicode tables, and the Windows symbol table icon fonts use.
        let symbol = sub.platform_id == ttf_parser::PlatformId::Windows && sub.encoding_id == 0;
        if !(sub.is_unicode() || symbol) {
            continue;
        }
        // One lookup per private-use code point: walking the table's own ranges could be
        // billions of calls for a malformed one.
        codes.extend(
            (0xE000..=0xF8FFu32)
                .filter(|cp| sub.glyph_index(*cp).is_some_and(|g| g.0 != 0))
                .filter_map(char::from_u32),
        );
    }
    codes.sort_unstable();
    codes.dedup();
    codes
}

/// The private-use code points (U+E000–U+F8FF) the face maps to a glyph, in order.
fn read_glyph_codes(path: &Path, face: u32) -> Vec<char> {
    let read = || -> Option<Vec<char>> {
        let mut f = File::open(path).ok()?;
        let off = face_offset(&mut f, face)?;
        let table = read_table(&mut f, off, b"cmap", MAX_CMAP)?;
        Some(cmap_codes(ttf_parser::cmap::Table::parse(&table)?))
    };
    catch_unwind(AssertUnwindSafe(read))
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// The private-use code points (U+E000–U+F8FF) face `face` of the font file at `path` has a
/// glyph for, from its `cmap` (the rest of the file is not read). Cached per face for the
/// process; an unreadable font has none.
pub fn glyph_codes(path: &Path, face: u32) -> Vec<char> {
    type Cache = Mutex<HashMap<(PathBuf, u32), Vec<char>>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let cache = CACHE.get_or_init(Cache::default);
    let key = (path.to_path_buf(), face);
    if let Ok(map) = cache.lock()
        && let Some(hit) = map.get(&key)
    {
        return hit.clone();
    }
    let codes = read_glyph_codes(path, face);
    if let Ok(mut map) = cache.lock() {
        map.insert(key, codes.clone());
    }
    codes
}

/// Shell's own glyph font (see [`crate::shell_font`]), loaded once per install.
pub struct ShellFont {
    bytes: Arc<Vec<u8>>,
    codes: Arc<[char]>,
}

impl ShellFont {
    /// The font in the `shell.dll` at `shell_dll`, when it has one.
    pub fn load(shell_dll: &Path) -> Option<ShellFont> {
        crate::shell_font::shell_glyph_font(shell_dll).map(ShellFont::from_bytes)
    }

    /// The font file `bytes`, and the private-use code points it has a glyph for.
    pub fn from_bytes(bytes: Vec<u8>) -> ShellFont {
        let read = || -> Option<Vec<char>> {
            let face = ttf_parser::Face::parse(&bytes, 0).ok()?;
            Some(cmap_codes(face.tables().cmap?))
        };
        let codes = catch_unwind(AssertUnwindSafe(read))
            .ok()
            .flatten()
            .unwrap_or_default();
        ShellFont {
            bytes: Arc::new(bytes),
            codes: codes.into(),
        }
    }

    /// The private-use code points the font has a glyph for, in order.
    pub fn codes(&self) -> &[char] {
        &self.codes
    }
}

/// Shell's glyph font as registered with egui: its family, and the code points it covers.
#[derive(Debug, Clone, PartialEq)]
pub struct ShellGlyphs {
    family: egui::FontFamily,
    codes: Arc<[char]>,
}

impl ShellGlyphs {
    /// Glyphs as if `family` were registered with `codes` (tests).
    #[cfg(test)]
    pub(crate) fn for_test(family: &str, codes: &[char]) -> ShellGlyphs {
        ShellGlyphs {
            family: egui::FontFamily::Name(family.into()),
            codes: codes.into(),
        }
    }

    pub fn family(&self) -> &egui::FontFamily {
        &self.family
    }

    /// The private-use code points the font has a glyph for, in order.
    pub fn codes(&self) -> &[char] {
        &self.codes
    }

    pub fn has(&self, ch: char) -> bool {
        self.codes.binary_search(&ch).is_ok()
    }
}

/// The family to draw glyph `ch` with when the config names no font for it: Shell's own glyph
/// font when it has `ch` (Shell's glyphs, U+E000–U+E29A), else `default` (Segoe Fluent Icons or
/// MDL2, or the theme's glyph font).
pub fn glyph_family(
    ch: char,
    shell: Option<&ShellGlyphs>,
    default: Option<egui::FontFamily>,
) -> Option<egui::FontFamily> {
    match shell {
        Some(s) if s.has(ch) => Some(s.family.clone()),
        _ => default,
    }
}

fn is_font_file(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_lowercase().as_str(), "ttf" | "otf" | "ttc" | "otc"))
}

fn windows_fonts() -> PathBuf {
    std::env::var_os("WINDIR")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("Fonts")
}

fn default_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![windows_fonts()];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join(r"Microsoft\Windows\Fonts"));
    }
    dirs
}

static INDEX: OnceLock<FontIndex> = OnceLock::new();
static SCAN_FAILED: AtomicBool = AtomicBool::new(false);

/// Runs `build`; a panic gives an empty index and `true`, so the index is always published and
/// the preview never waits for it forever.
fn guarded(build: impl FnOnce() -> FontIndex) -> (FontIndex, bool) {
    match catch_unwind(AssertUnwindSafe(build)) {
        Ok(index) => (index, false),
        Err(_) => (FontIndex { faces: Vec::new() }, true),
    }
}

impl FontIndex {
    /// The machine's fonts (`%WINDIR%\Fonts` and the per-user font folder), indexed on first use
    /// and cached for the process.
    ///
    /// The first call blocks while it reads the `name` table of every font file (hundreds of
    /// files, seconds on a cold disk). Warm it from a background thread at startup; never let the
    /// first call happen on the UI thread or inside the paint path. Later calls are free.
    ///
    /// If the scan panics the index is empty (every font check answers false) and
    /// [`Self::scan_failed`] is true.
    pub fn scan() -> &'static FontIndex {
        INDEX.get_or_init(|| {
            let (index, failed) = guarded(|| FontIndex::from_dirs(&default_dirs()));
            SCAN_FAILED.store(failed, Ordering::Relaxed);
            index
        })
    }

    /// Whether [`Self::scan`] failed and published an empty index.
    pub fn scan_failed() -> bool {
        SCAN_FAILED.load(Ordering::Relaxed)
    }

    /// The process-wide index if [`Self::scan`] has finished; never blocks.
    pub fn ready() -> Option<&'static FontIndex> {
        INDEX.get()
    }

    /// Starts [`Self::scan`] on a background thread (once per process) and calls `on_ready`
    /// there when it has finished. Later calls do nothing.
    pub fn warm_in_background(on_ready: impl FnOnce() + Send + 'static) {
        static STARTED: Once = Once::new();
        STARTED.call_once(|| {
            let spawned = std::thread::Builder::new()
                .name("font-index".into())
                .spawn(move || {
                    FontIndex::scan();
                    on_ready();
                });
            // Without a thread the index stays unready; the preview keeps its fallback fonts.
            drop(spawned);
        });
    }

    /// An index of no fonts.
    pub fn empty() -> &'static FontIndex {
        static EMPTY: FontIndex = FontIndex { faces: Vec::new() };
        &EMPTY
    }

    /// Indexes the font files directly inside `dirs`; unreadable folders and files are skipped.
    pub fn from_dirs(dirs: &[PathBuf]) -> FontIndex {
        let mut faces = Vec::new();
        for dir in dirs {
            let Ok(rd) = std::fs::read_dir(dir) else {
                continue;
            };
            let mut files: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| is_font_file(p))
                .collect();
            files.sort();
            for p in files {
                faces.extend(read_faces(&p));
            }
        }
        FontIndex { faces }
    }

    /// The file and face index of `family` in the given weight (CSS scale, 100..900) and slant: a
    /// case-insensitive match on the family or typographic family, else on the full name, else
    /// on the normalised form (no whitespace, `NF` = `Nerd Font`). Of the matching faces an
    /// italic match wins, then the nearest weight (a variable font counts as every weight), the
    /// lighter face on a tie.
    pub fn find_face(&self, family: &str, weight: u16, italic: bool) -> Option<(PathBuf, u32)> {
        let want = family.trim().to_lowercase();
        if want.is_empty() {
            return None;
        }
        let best = |hit: &dyn Fn(&Face) -> bool| {
            let pick = self.faces.iter().filter(|f| hit(f)).min_by_key(|f| {
                let distance = if f.variable {
                    0
                } else {
                    f.weight.abs_diff(weight)
                };
                (f.italic != italic, distance, f.variable, f.weight)
            })?;
            Some((pick.path.clone(), pick.index))
        };
        best(&|f| f.families.contains(&want))
            .or_else(|| best(&|f| f.full.contains(&want)))
            .or_else(|| {
                let norm = normalise(&want);
                best(&|f| f.norm.contains(&norm))
            })
    }

    /// Every family, as the fonts spell them, once each (case-insensitively), sorted.
    pub fn families(&self) -> Vec<String> {
        let mut out: Vec<String> = self.faces.iter().filter_map(|f| f.shown.clone()).collect();
        out.sort_by_key(|n| n.to_lowercase());
        out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        out
    }

    /// The Regular (400, upright) face of `family`.
    pub fn find(&self, family: &str) -> Option<PathBuf> {
        self.find_face(family, 400, false).map(|(p, _)| p)
    }

    /// Segoe Fluent Icons (`SegoeIcons.ttf`), else Segoe MDL2 Assets (`segmdl2.ttf`).
    pub fn glyph_font(&self) -> Option<PathBuf> {
        self.find("Segoe Fluent Icons")
            .or_else(|| self.find("Segoe MDL2 Assets"))
    }
}

/// Per-context font state, shared through egui's data store.
#[derive(Default)]
struct FontState {
    /// Each requested family string -> what it resolved to (`None`: not installed).
    by_request: HashMap<String, Option<egui::FontFamily>>,
    /// Faces already handed to egui, so two spellings of one font share a single copy.
    loaded: HashMap<(PathBuf, u32), egui::FontFamily>,
    /// Repaints asked for per family while waiting for egui to activate it.
    tries: HashMap<String, u32>,
    /// Families that used up their tries, not yet reported by [`take_gave_up`].
    gave_up: Vec<String>,
    /// Shell's glyph font in use, and what it is registered as.
    shell: Option<(Arc<ShellFont>, ShellGlyphs)>,
    /// How many Shell glyph fonts were registered (each under its own name).
    shell_fonts: u32,
}

/// How many repaints the preview asks for while egui activates a registered font.
pub const MAX_FONT_TRIES: u32 = 20;

/// Whether to keep waiting (with a repaint) for egui to activate `family`. The
/// [`MAX_FONT_TRIES`]th try is the last: after it the family is given up on for good, and
/// [`take_gave_up`] reports it once.
pub fn font_retry(ctx: &egui::Context, family: &str) -> bool {
    let guard = registered(ctx);
    let Ok(mut state) = guard.lock() else {
        return false;
    };
    let tries = state.tries.entry(family.to_string()).or_insert(0);
    if *tries < MAX_FONT_TRIES {
        *tries += 1;
        return true;
    }
    if *tries == MAX_FONT_TRIES {
        *tries += 1;
        state.gave_up.push(family.to_string());
    }
    false
}

/// The families [`font_retry`] gave up on since the last call.
pub fn take_gave_up(ctx: &egui::Context) -> Vec<String> {
    registered(ctx)
        .lock()
        .map_or_else(|_| Vec::new(), |mut s| std::mem::take(&mut s.gave_up))
}

type Registered = Arc<Mutex<FontState>>;

fn registered(ctx: &egui::Context) -> Registered {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(
            egui::Id::unique("nss-editor/registered-fonts"),
            Registered::default,
        )
        .clone()
    })
}

/// Whether [`ensure_font`] has registered `family` (as asked) with this context.
pub fn font_registered(ctx: &egui::Context, family: &str) -> bool {
    registered(ctx)
        .lock()
        .is_ok_and(|s| matches!(s.by_request.get(family), Some(Some(_))))
}

/// How many distinct font faces [`ensure_font`] has handed to this context.
pub fn fonts_loaded(ctx: &egui::Context) -> usize {
    registered(ctx).lock().map_or(0, |s| s.loaded.len())
}

/// How many requested families were looked up, not found, and remembered as missing.
pub fn font_misses(ctx: &egui::Context) -> usize {
    registered(ctx)
        .lock()
        .map_or(0, |s| s.by_request.values().filter(|v| v.is_none()).count())
}

fn missing(family: &str) -> (egui::FontFamily, Option<String>) {
    (
        egui::FontFamily::Proportional,
        Some(format!("font '{family}' not found, using Segoe UI")),
    )
}

/// The key (and egui family name) of `family` in a weight and slant; plain `family` for the
/// default Regular, so [`font_registered`] with a bare family name keeps working.
fn style_key(family: &str, weight: u16, italic: bool) -> String {
    match (weight, italic) {
        (400, false) => family.to_string(),
        _ => format!("{family} [{weight}{}]", if italic { " italic" } else { "" }),
    }
}

/// Registers the installed font `family` in `weight` and slant with egui once, under
/// `FontFamily::Name(..)`. Another spelling of a font already registered returns that font's
/// family, so one file is loaded once.
/// A font that is missing or unreadable gives `Proportional` (Segoe UI) and a note; the miss is
/// remembered, so a repeated call costs a map lookup.
pub fn ensure_font(
    ctx: &egui::Context,
    index: &FontIndex,
    family: &str,
    weight: u16,
    italic: bool,
) -> (egui::FontFamily, Option<String>) {
    let request = style_key(family, weight, italic);
    let request = request.as_str();
    let guard = registered(ctx);
    let Ok(mut state) = guard.lock() else {
        return (egui::FontFamily::Proportional, None);
    };
    if let Some((_, shell)) = &state.shell
        && family.trim().eq_ignore_ascii_case(SHELL_FONT_FAMILY)
    {
        return (shell.family.clone(), None);
    }
    if let Some(known) = state.by_request.get(request) {
        return match known {
            Some(f) => (f.clone(), None),
            None => missing(family),
        };
    }
    let Some((path, face)) = index.find_face(family, weight, italic) else {
        state.by_request.insert(request.to_string(), None);
        return missing(family);
    };
    let key = (path, face);
    if let Some(f) = state.loaded.get(&key).cloned() {
        state
            .by_request
            .insert(request.to_string(), Some(f.clone()));
        return (f, None);
    }
    let Ok(bytes) = std::fs::read(&key.0) else {
        state.by_request.insert(request.to_string(), None);
        return missing(family);
    };
    let named = egui::FontFamily::Name(request.into());
    let mut data = egui::FontData::from_owned(bytes);
    data.index = face;
    ctx.add_font(egui::FontInsert::new(
        &format!("nss-font:{request}"),
        data,
        vec![egui::epaint::text::InsertFontFamily {
            family: named.clone(),
            priority: egui::epaint::text::FontPriority::Highest,
        }],
    ));
    state.loaded.insert(key, named.clone());
    state
        .by_request
        .insert(request.to_string(), Some(named.clone()));
    (named, None)
}

/// Draws the window in Segoe UI, as the rest of Windows, and returns the family of its headings,
/// Segoe UI Semibold. egui's own fonts stay behind both for what they lack, and in place of a
/// file that can't be read. The two files are read once, without the index: that is not ready
/// for the first frame.
pub(crate) fn set_ui_fonts(ctx: &egui::Context) -> egui::FontFamily {
    static FILES: OnceLock<[Option<egui::epaint::text::Blob>; 2]> = OnceLock::new();
    let [regular, heading] = FILES.get_or_init(|| {
        ["segoeui.ttf", "seguisb.ttf"].map(|file| {
            let bytes = std::fs::read(windows_fonts().join(file)).ok()?;
            Some(Arc::new(bytes) as egui::epaint::text::Blob)
        })
    });
    let body = egui::FontFamily::Proportional;
    let semibold = egui::FontFamily::Name("semibold".into());
    let mut fonts = egui::FontDefinitions::default();
    let fallbacks = fonts.families[&body].clone();
    fonts.families.insert(semibold.clone(), fallbacks);
    for (name, bytes, families) in [
        ("Segoe UI", regular, &[&body, &semibold][..]),
        ("Segoe UI Semibold", heading, &[&semibold][..]),
    ] {
        let Some(bytes) = bytes else { continue };
        let data = egui::FontData::from_blob(bytes.clone(), 0);
        fonts.font_data.insert(name.into(), Arc::new(data));
        for family in families {
            fonts
                .families
                .entry((*family).clone())
                .or_default()
                .insert(0, name.into());
        }
    }
    ctx.set_fonts(fonts);
    semibold
}

/// Makes `font` Shell's glyph font for this context (`None`: there is none, and glyphs use the
/// Segoe icon fonts). A font not seen before is handed to egui once, under its own family; the
/// same font again costs a pointer compare, so this may run every frame.
pub fn set_shell_font(ctx: &egui::Context, font: Option<&Arc<ShellFont>>) {
    let guard = registered(ctx);
    let Ok(mut state) = guard.lock() else {
        return;
    };
    let same = match (&state.shell, font) {
        (Some((old, _)), Some(new)) => Arc::ptr_eq(old, new),
        (None, None) => true,
        _ => false,
    };
    if same {
        return;
    }
    let Some(font) = font else {
        state.shell = None;
        return;
    };
    state.shell_fonts += 1;
    // Its own namespace: never the key `ensure_font` gives an installed font of that name.
    let name = match state.shell_fonts {
        1 => format!("nss-shell:{SHELL_FONT_FAMILY}"),
        n => format!("nss-shell:{SHELL_FONT_FAMILY} #{n}"),
    };
    let family = egui::FontFamily::Name(name.as_str().into());
    let blob: egui::epaint::text::Blob = font.bytes.clone();
    ctx.add_font(egui::FontInsert::new(
        &name,
        egui::FontData::from_blob(blob, 0),
        vec![egui::epaint::text::InsertFontFamily {
            family: family.clone(),
            priority: egui::epaint::text::FontPriority::Highest,
        }],
    ));
    let glyphs = ShellGlyphs {
        family,
        codes: font.codes.clone(),
    };
    state.shell = Some((font.clone(), glyphs));
}

/// Shell's glyph font as [`set_shell_font`] registered it, when there is one.
pub fn shell_glyphs(ctx: &egui::Context) -> Option<ShellGlyphs> {
    registered(ctx)
        .lock()
        .ok()?
        .shell
        .as_ref()
        .map(|(_, g)| g.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panicking_scan_gives_an_empty_index_and_reports_failure() {
        let (index, failed) = guarded(|| panic!("bad font file"));
        assert!(failed);
        assert!(index.find("Segoe UI").is_none());
        let (_, failed) = guarded(|| FontIndex::from_dirs(&[]));
        assert!(!failed);
    }
}

#[cfg(test)]
mod face_choice {
    use super::*;

    fn face(file: &str, weight: u16, italic: bool, variable: bool) -> Face {
        Face {
            path: PathBuf::from(file),
            index: 0,
            // Nerd Font style files: legacy family carries the style, ID 16 the family.
            families: vec![
                "jetbrainsmono nf".into(),
                format!("jetbrainsmono nf {file}"),
            ],
            full: Vec::new(),
            weight,
            italic,
            variable,
            norm: vec![normalise("JetBrainsMono NF")],
            shown: Some("JetBrainsMono NF".into()),
        }
    }

    fn family() -> FontIndex {
        // Deliberately not in weight order: ExtraBold comes first, as it did on disk.
        let faces = [
            ("ExtraBold", 800, false),
            ("Thin", 100, false),
            ("Light", 300, false),
            ("Bold", 700, false),
            ("Regular", 400, false),
            ("Medium", 500, false),
            ("Italic", 400, true),
            ("BoldItalic", 700, true),
        ]
        .map(|(n, w, i)| face(n, w, i, false));
        FontIndex {
            faces: faces.to_vec(),
        }
    }

    fn pick(index: &FontIndex, weight: u16, italic: bool) -> String {
        let (path, _) = index.find_face("JetBrainsMono NF", weight, italic).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn plain_name_picks_regular_face() {
        assert_eq!(pick(&family(), 400, false), "Regular");
    }

    #[test]
    fn weight_picks_nearest() {
        let index = family();
        assert_eq!(pick(&index, 100, false), "Thin");
        assert_eq!(pick(&index, 500, false), "Medium");
        assert_eq!(pick(&index, 700, false), "Bold");
        assert_eq!(pick(&index, 900, false), "ExtraBold");
        // 350 is equally far from Light and Regular: the lighter face.
        assert_eq!(pick(&index, 350, false), "Light");
    }

    #[test]
    fn italic_prefers_italic() {
        let index = family();
        assert_eq!(pick(&index, 400, true), "Italic");
        assert_eq!(pick(&index, 700, true), "BoldItalic");
        assert_eq!(pick(&index, 600, true), "BoldItalic");
    }

    #[test]
    fn static_face_beats_variable_at_equal_distance() {
        // egui cannot apply variation axes: an exact static Bold is better than a variable file.
        let index = FontIndex {
            faces: vec![
                face("Var", 400, false, true),
                face("Bold", 700, false, false),
            ],
        };
        assert_eq!(pick(&index, 700, false), "Bold");
    }

    #[test]
    fn variable_font_serves_every_weight() {
        let index = FontIndex {
            faces: vec![
                face("Var", 400, false, true),
                face("Fixed", 300, false, false),
            ],
        };
        assert_eq!(pick(&index, 700, false), "Var");
        let only = FontIndex {
            faces: vec![face("Var", 400, false, true)],
        };
        assert_eq!(pick(&only, 900, false), "Var");
    }
}

#[cfg(test)]
mod shell_glyphs {
    use super::*;

    fn shell(codes: &[char]) -> ShellGlyphs {
        ShellGlyphs {
            family: egui::FontFamily::Name(SHELL_FONT_FAMILY.into()),
            codes: codes.into(),
        }
    }

    #[test]
    fn glyph_lookup_prefers_shell_font_for_its_glyphs() {
        let segoe = Some(egui::FontFamily::Name("Segoe Fluent Icons".into()));
        let s = shell(&['\u{E0F3}', '\u{E253}']);
        assert_eq!(
            glyph_family('\u{E253}', Some(&s), segoe.clone()),
            Some(s.family().clone())
        );
        // A code point the Shell font lacks still falls to Segoe.
        assert_eq!(glyph_family('\u{E700}', Some(&s), segoe.clone()), segoe);
        assert_eq!(glyph_family('\u{E254}', Some(&s), segoe.clone()), segoe);
    }

    #[test]
    fn without_shell_font_glyphs_use_segoe() {
        let segoe = Some(egui::FontFamily::Name("Segoe Fluent Icons".into()));
        assert_eq!(glyph_family('\u{E253}', None, segoe.clone()), segoe);
        assert_eq!(glyph_family('\u{E253}', None, None), None);
    }

    #[test]
    fn a_font_without_glyphs_covers_nothing() {
        let font = ShellFont::from_bytes(b"not a font".to_vec());
        assert!(font.codes().is_empty());
    }
}
