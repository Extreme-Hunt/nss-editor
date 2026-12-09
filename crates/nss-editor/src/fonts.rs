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
    regular: bool,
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
    let (mut families, mut full, mut regular) = (Vec::new(), Vec::new(), false);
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
            name_id::SUBFAMILY => regular |= lower == "regular",
            _ => {}
        }
    }
    let norm = families.iter().chain(&full).map(|n| normalise(n)).collect();
    (!families.is_empty() || !full.is_empty()).then(|| Face {
        path: path.to_path_buf(),
        index,
        families,
        full,
        regular,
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

/// The private-use code points (U+E000–U+F8FF) the face maps to a glyph, in order.
fn read_glyph_codes(path: &Path, face: u32) -> Vec<char> {
    let read = || -> Option<Vec<char>> {
        let mut f = File::open(path).ok()?;
        let off = face_offset(&mut f, face)?;
        let table = read_table(&mut f, off, b"cmap", MAX_CMAP)?;
        let cmap = ttf_parser::cmap::Table::parse(&table)?;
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
        Some(codes)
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

fn is_font_file(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_lowercase().as_str(), "ttf" | "otf" | "ttc" | "otc"))
}

fn default_dirs() -> Vec<PathBuf> {
    let windir =
        std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), Into::into);
    let mut dirs = vec![windir.join("Fonts")];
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

    /// The file and face index of `family`: a case-insensitive match on the family, typographic
    /// family or full name, then on the normalised form (no whitespace, `NF` = `Nerd Font`). Of
    /// several styles the Regular one wins.
    pub fn find_face(&self, family: &str) -> Option<(PathBuf, u32)> {
        let want = family.trim().to_lowercase();
        if want.is_empty() {
            return None;
        }
        let best = |hit: &dyn Fn(&Face) -> bool| {
            let mut it = self.faces.iter().filter(|f| hit(f));
            let first = it.next()?;
            let pick = if first.regular {
                first
            } else {
                self.faces
                    .iter()
                    .filter(|f| hit(f))
                    .find(|f| f.regular)
                    .unwrap_or(first)
            };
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

    pub fn find(&self, family: &str) -> Option<PathBuf> {
        self.find_face(family).map(|(p, _)| p)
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

/// Registers the installed font `family` with egui once, under `FontFamily::Name(..)`. Another
/// spelling of a font already registered returns that font's family, so one file is loaded once.
/// A font that is missing or unreadable gives `Proportional` (Segoe UI) and a note; the miss is
/// remembered, so a repeated call costs a map lookup.
pub fn ensure_font(
    ctx: &egui::Context,
    index: &FontIndex,
    family: &str,
) -> (egui::FontFamily, Option<String>) {
    let guard = registered(ctx);
    let Ok(mut state) = guard.lock() else {
        return (egui::FontFamily::Proportional, None);
    };
    if let Some(known) = state.by_request.get(family) {
        return match known {
            Some(f) => (f.clone(), None),
            None => missing(family),
        };
    }
    let Some((path, face)) = index.find_face(family) else {
        state.by_request.insert(family.to_string(), None);
        return missing(family);
    };
    let key = (path, face);
    if let Some(f) = state.loaded.get(&key).cloned() {
        state.by_request.insert(family.to_string(), Some(f.clone()));
        return (f, None);
    }
    let Ok(bytes) = std::fs::read(&key.0) else {
        state.by_request.insert(family.to_string(), None);
        return missing(family);
    };
    let named = egui::FontFamily::Name(family.into());
    let mut data = egui::FontData::from_owned(bytes);
    data.index = face;
    ctx.add_font(egui::FontInsert::new(
        &format!("nss-font:{family}"),
        data,
        vec![egui::epaint::text::InsertFontFamily {
            family: named.clone(),
            priority: egui::epaint::text::FontPriority::Highest,
        }],
    ));
    state.loaded.insert(key, named.clone());
    state
        .by_request
        .insert(family.to_string(), Some(named.clone()));
    (named, None)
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
