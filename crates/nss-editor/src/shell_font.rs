//! Shell's own glyph font: the TrueType font `shell.dll` carries as its `FONTICON` resource
//! (family `Nilesoft.Shell`, U+E000–U+E29A), which Shell draws its `\uE…` glyphs with.
//!
//! The dll is read as bytes and its resource directory walked by hand: it is never loaded, so
//! none of its code runs. Every offset is bounds-checked; a malformed file gives `None`.

use std::path::Path;

/// The family the font names itself with.
pub const SHELL_FONT_FAMILY: &str = "Nilesoft.Shell";
/// Larger files are not read.
const MAX_DLL: u64 = 64 << 20;
/// Larger resources are not a glyph font.
const MAX_FONT: usize = 4 << 20;
/// `RT_RCDATA`.
const RT_RCDATA: u32 = 10;
/// More entries in one resource directory than this is not a sane file.
const MAX_ENTRIES: usize = 4096;

/// The `FONTICON` font of the `shell.dll` at `shell_dll`, when the file is a PE image holding it
/// and it parses as a font of family `Nilesoft.Shell`. The file is only read.
pub fn shell_glyph_font(shell_dll: &Path) -> Option<Vec<u8>> {
    if std::fs::metadata(shell_dll).ok()?.len() > MAX_DLL {
        return None;
    }
    let bytes = std::fs::read(shell_dll).ok()?;
    let font = resource(&bytes, RT_RCDATA, "FONTICON")?;
    (font.len() <= MAX_FONT && is_shell_font(font)).then(|| font.to_vec())
}

/// Whether `font` parses as a font whose family (name ID 1 or 16) is `Nilesoft.Shell`.
fn is_shell_font(font: &[u8]) -> bool {
    let Ok(face) = ttf_parser::Face::parse(font, 0) else {
        return false;
    };
    face.names().into_iter().any(|n| {
        matches!(
            n.name_id,
            ttf_parser::name_id::FAMILY | ttf_parser::name_id::TYPOGRAPHIC_FAMILY
        ) && n
            .to_string()
            .is_some_and(|s| s.eq_ignore_ascii_case(SHELL_FONT_FAMILY))
    })
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

/// A section: its RVA range and where its raw data is in the file.
struct Section {
    va: u32,
    raw_size: u32,
    raw_ptr: u32,
}

/// The file offset of `rva`, when a section's raw data holds it.
fn file_offset(sections: &[Section], rva: u32) -> Option<usize> {
    sections.iter().find_map(|s| {
        let delta = rva.checked_sub(s.va)?;
        (delta < s.raw_size).then(|| (s.raw_ptr as usize).checked_add(delta as usize))?
    })
}

/// The data of the resource of numeric type `kind` named `name` (case-insensitively), first
/// language, in the PE image `pe`.
fn resource<'a>(pe: &'a [u8], kind: u32, name: &str) -> Option<&'a [u8]> {
    if pe.get(..2)? != b"MZ" {
        return None;
    }
    let nt = le32(pe, 0x3C)? as usize;
    if pe.get(nt..nt.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    // Header offsets below are `nt` (at most u32::MAX) plus small constants: checked once here.
    let coff = nt.checked_add(4)?;
    let opt = coff.checked_add(20)?;
    let n_sections = usize::from(le16(pe, coff + 2)?);
    let opt_size = usize::from(le16(pe, coff + 16)?);
    let (count_at, dirs_at) = match le16(pe, opt)? {
        0x10B => (92, 96),
        0x20B => (108, 112),
        _ => return None,
    };
    // Directory 2 (resources) must be present and inside the optional header.
    if le32(pe, opt + count_at)? <= 2 || dirs_at + 3 * 8 > opt_size {
        return None;
    }
    let rsrc_rva = le32(pe, opt + dirs_at + 16)?;
    if rsrc_rva == 0 {
        return None;
    }
    let table = opt.checked_add(opt_size)?;
    let sections: Vec<Section> = (0..n_sections)
        .map(|i| {
            let s = table.checked_add(i.checked_mul(40)?)?;
            Some(Section {
                va: le32(pe, s + 12)?,
                raw_size: le32(pe, s + 16)?,
                raw_ptr: le32(pe, s + 20)?,
            })
        })
        .collect::<Option<_>>()?;
    let base = file_offset(&sections, rsrc_rva)?;
    let rsrc = pe.get(base..)?;

    let types = subdirectory(rsrc, 0, |e| e == Entry::Id(kind))?;
    let names = subdirectory(rsrc, types, |e| match e {
        Entry::Name(at) => name_is(rsrc, at, name),
        Entry::Id(_) => false,
    })?;
    // The first language: an entry that points at data, not at another directory.
    let (_, target) = entries(rsrc, names)?.next()?;
    if target & 0x8000_0000 != 0 {
        return None;
    }
    let data = target as usize;
    let (rva, size) = (
        le32(rsrc, data)?,
        le32(rsrc, data.checked_add(4)?)? as usize,
    );
    let at = file_offset(&sections, rva)?;
    pe.get(at..at.checked_add(size)?)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    /// A string name at this offset in the resource section.
    Name(usize),
    Id(u32),
}

/// The entries of the resource directory at `dir`: what each is called, and its raw target.
fn entries(rsrc: &[u8], dir: usize) -> Option<impl Iterator<Item = (Entry, u32)> + '_> {
    let n = usize::from(le16(rsrc, dir.checked_add(12)?)?)
        + usize::from(le16(rsrc, dir.checked_add(14)?)?);
    Some((0..n.min(MAX_ENTRIES)).map_while(move |i| {
        let e = dir.checked_add(16)?.checked_add(i.checked_mul(8)?)?;
        let (id, target) = (le32(rsrc, e)?, le32(rsrc, e.checked_add(4)?)?);
        let entry = if id & 0x8000_0000 != 0 {
            Entry::Name((id & 0x7FFF_FFFF) as usize)
        } else {
            Entry::Id(id)
        };
        Some((entry, target))
    }))
}

/// The offset of the subdirectory the first entry of `dir` that `pick` accepts points at.
fn subdirectory(rsrc: &[u8], dir: usize, pick: impl Fn(Entry) -> bool) -> Option<usize> {
    let (_, target) = entries(rsrc, dir)?.find(|(e, _)| pick(*e))?;
    (target & 0x8000_0000 != 0).then_some((target & 0x7FFF_FFFF) as usize)
}

/// Whether the length-prefixed UTF-16 string at `at` is `name`, case-insensitively. A length
/// other than the name's is not read.
fn name_is(rsrc: &[u8], at: usize, name: &str) -> bool {
    let read = || -> Option<String> {
        let len = usize::from(le16(rsrc, at)?);
        if len != name.encode_utf16().count() {
            return None;
        }
        let start = at.checked_add(2)?;
        let units: Vec<u16> = (0..len)
            .map(|i| le16(rsrc, start.checked_add(i * 2)?))
            .collect::<Option<_>>()?;
        String::from_utf16(&units).ok()
    };
    read().is_some_and(|s| s.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put16(b: &mut [u8], at: usize, v: u16) {
        b[at..at + 2].copy_from_slice(&v.to_le_bytes());
    }

    fn put32(b: &mut [u8], at: usize, v: u32) {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    const RAW: usize = 0x200;
    const VA: u32 = 0x1000;

    /// A minimal PE32+ image: one `.rsrc` section holding one resource of type `kind` named
    /// `name` (language 0x409) with `payload` as its data.
    fn pe(kind: u32, name: &str, payload: &[u8]) -> Vec<u8> {
        // Resource section layout: root, type, language directories, data entry, name, data.
        let (root, types, langs, data_entry, name_at) = (0x00, 0x18, 0x30, 0x48, 0x58);
        let units: Vec<u16> = name.encode_utf16().collect();
        let data_at = (name_at + 2 + units.len() * 2 + 7) & !7;
        let rsrc_len = data_at + payload.len();
        let mut b = vec![0u8; RAW + rsrc_len];
        b[..2].copy_from_slice(b"MZ");
        put32(&mut b, 0x3C, 0x40);
        b[0x40..0x44].copy_from_slice(b"PE\0\0");
        let coff = 0x44;
        put16(&mut b, coff, 0x8664);
        put16(&mut b, coff + 2, 1);
        put16(&mut b, coff + 16, 240);
        let opt = coff + 20;
        put16(&mut b, opt, 0x20B);
        put32(&mut b, opt + 108, 16);
        put32(&mut b, opt + 112 + 16, VA);
        put32(&mut b, opt + 112 + 20, rsrc_len as u32);
        let s = opt + 240;
        b[s..s + 5].copy_from_slice(b".rsrc");
        put32(&mut b, s + 8, rsrc_len as u32);
        put32(&mut b, s + 12, VA);
        put32(&mut b, s + 16, rsrc_len as u32);
        put32(&mut b, s + 20, RAW as u32);
        let r = RAW;
        // Root: one id entry (the type).
        put16(&mut b, r + root + 14, 1);
        put32(&mut b, r + root + 16, kind);
        put32(&mut b, r + root + 20, 0x8000_0000 | types as u32);
        // Type: one named entry.
        put16(&mut b, r + types + 12, 1);
        put32(&mut b, r + types + 16, 0x8000_0000 | name_at as u32);
        put32(&mut b, r + types + 20, 0x8000_0000 | langs as u32);
        // Language: one id entry pointing at the data entry.
        put16(&mut b, r + langs + 14, 1);
        put32(&mut b, r + langs + 16, 0x409);
        put32(&mut b, r + langs + 20, data_entry as u32);
        put32(&mut b, r + data_entry, VA + data_at as u32);
        put32(&mut b, r + data_entry + 4, payload.len() as u32);
        put16(&mut b, r + name_at, units.len() as u16);
        for (i, u) in units.iter().enumerate() {
            put16(&mut b, r + name_at + 2 + i * 2, *u);
        }
        b[r + data_at..].copy_from_slice(payload);
        b
    }

    #[test]
    fn finds_the_named_rcdata_resource() {
        let image = pe(RT_RCDATA, "FONTICON", b"glyphs!");
        assert_eq!(
            resource(&image, RT_RCDATA, "FONTICON"),
            Some(&b"glyphs!"[..])
        );
        // Resource names compare case-insensitively.
        let image = pe(RT_RCDATA, "FontIcon", b"x");
        assert_eq!(resource(&image, RT_RCDATA, "FONTICON"), Some(&b"x"[..]));
    }

    #[test]
    fn other_types_and_names_are_not_it() {
        let image = pe(3, "FONTICON", b"x");
        assert_eq!(resource(&image, RT_RCDATA, "FONTICON"), None);
        let image = pe(RT_RCDATA, "OTHER", b"x");
        assert_eq!(resource(&image, RT_RCDATA, "FONTICON"), None);
    }

    #[test]
    fn malformed_images_give_none() {
        let good = pe(RT_RCDATA, "FONTICON", b"glyphs!");
        // Every truncation, without a panic.
        for len in 0..good.len() - 7 {
            assert_eq!(resource(&good[..len], RT_RCDATA, "FONTICON"), None, "{len}");
        }
        assert_eq!(resource(b"not a dll at all", RT_RCDATA, "FONTICON"), None);

        // No resource directory.
        let mut none = good.clone();
        put32(&mut none, 0x44 + 20 + 112 + 16, 0);
        assert_eq!(resource(&none, RT_RCDATA, "FONTICON"), None);

        // The resource RVA outside every section.
        let mut far = good.clone();
        put32(&mut far, 0x44 + 20 + 112 + 16, 0x9000_0000);
        assert_eq!(resource(&far, RT_RCDATA, "FONTICON"), None);

        // A subdirectory offset past the end.
        let mut bad = good.clone();
        put32(&mut bad, RAW + 20, 0x8000_0000 | 0x7FFF_0000);
        assert_eq!(resource(&bad, RT_RCDATA, "FONTICON"), None);

        // A data size past the end, and a size that overflows.
        let mut big = good.clone();
        put32(&mut big, RAW + 0x48 + 4, 0x7FFF_FFFF);
        assert_eq!(resource(&big, RT_RCDATA, "FONTICON"), None);
        let mut huge = good.clone();
        put32(&mut huge, RAW + 0x48 + 4, u32::MAX);
        assert_eq!(resource(&huge, RT_RCDATA, "FONTICON"), None);

        // A name length past the end.
        let mut name = good.clone();
        put16(&mut name, RAW + 0x58, u16::MAX);
        assert_eq!(resource(&name, RT_RCDATA, "FONTICON"), None);

        // A language entry pointing at another directory instead of data.
        let mut deep = good;
        put32(&mut deep, RAW + 0x30 + 20, 0x8000_0000);
        assert_eq!(resource(&deep, RT_RCDATA, "FONTICON"), None);
    }

    #[test]
    fn missing_dll_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(shell_glyph_font(&dir.path().join("shell.dll")), None);
    }

    #[test]
    fn rejects_non_font_resource() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shell.dll");
        std::fs::write(&file, b"this is not a PE image").unwrap();
        assert_eq!(shell_glyph_font(&file), None);
        // A real PE whose FONTICON is not a font.
        std::fs::write(&file, pe(RT_RCDATA, "FONTICON", b"not a font")).unwrap();
        assert_eq!(shell_glyph_font(&file), None);
    }
}
