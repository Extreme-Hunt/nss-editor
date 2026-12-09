//! Reading the lines Shell added to `shell.log` since a recorded length.

use std::io::Write;

use nss_editor::install::{MAX_LOG_READ, OLDER_SKIPPED, new_log_lines};

fn append(path: &std::path::Path, bytes: &[u8]) {
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap()
        .write_all(bytes)
        .unwrap();
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn log_lines_after_offset() {
    let td = tempfile::tempdir().unwrap();
    let log = td.path().join("shell.log");

    // UTF-8: only what was appended after the recorded length, CRLF and blank lines dropped.
    std::fs::write(&log, "old line\r\n").unwrap();
    let mark = std::fs::metadata(&log).unwrap().len();
    assert!(new_log_lines(&log, mark).unwrap().is_empty());
    append(&log, "line 7: unknown 'tittle'\r\n\r\nsecond\n".as_bytes());
    assert_eq!(
        new_log_lines(&log, mark).unwrap(),
        ["line 7: unknown 'tittle'", "second"]
    );

    // A UTF-8 BOM at the start is not part of the first line.
    std::fs::write(&log, "\u{feff}first\n").unwrap();
    assert_eq!(new_log_lines(&log, 0).unwrap(), ["first"]);

    // Rotated: the file is now shorter than the recorded length, so all of it is new.
    std::fs::write(&log, "after rotation\n").unwrap();
    assert_eq!(new_log_lines(&log, 1000).unwrap(), ["after rotation"]);

    // UTF-16LE with a BOM: decoded, and the BOM is skipped.
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(utf16("äöü before\r\n"));
    std::fs::write(&log, &bytes).unwrap();
    let mark = bytes.len() as u64;
    append(&log, &utf16("Fehler: ünknown\r\n"));
    assert_eq!(new_log_lines(&log, mark).unwrap(), ["Fehler: ünknown"]);
    assert_eq!(
        new_log_lines(&log, 0).unwrap(),
        ["äöü before", "Fehler: ünknown"]
    );

    // A UTF-16 log of odd length (a half-written code unit) with nothing new: no lines, no
    // panic; the half unit is not decoded either.
    append(&log, b"x");
    let len = std::fs::metadata(&log).unwrap().len();
    assert_eq!(len % 2, 1);
    assert!(new_log_lines(&log, len).unwrap().is_empty());
    assert!(new_log_lines(&log, len - 1).unwrap().is_empty());

    // Invalid UTF-8 is decoded lossily, not refused.
    std::fs::write(&log, b"bad \xFF byte\n").unwrap();
    assert_eq!(new_log_lines(&log, 0).unwrap(), ["bad \u{FFFD} byte"]);

    // A missing log is an error the caller shows.
    assert!(new_log_lines(&td.path().join("missing.log"), 0).is_err());
}

/// Numbered lines of exactly 100 bytes (with the `\n`): `line 00000 xxx…`.
fn numbered(n: usize) -> String {
    (0..n)
        .map(|i| format!("line {i:05} {}\n", "x".repeat(88)))
        .collect()
}

#[test]
fn log_reads_keep_the_newest_lines() {
    let td = tempfile::tempdir().unwrap();
    let log = td.path().join("shell.log");
    let text = numbered(20_000); // 2 MB, all new
    std::fs::write(&log, &text).unwrap();
    let lines = new_log_lines(&log, 0).unwrap();
    assert_eq!(lines[0], OLDER_SKIPPED);
    let rest = &lines[1..];
    // Only full lines, from the last MAX_LOG_READ bytes, through the very last line.
    assert!(
        rest.iter().all(|l| l.len() == 99 && l.starts_with("line ")),
        "{:?}",
        &rest[..2]
    );
    assert_eq!(
        rest.last().unwrap(),
        &format!("line 19999 {}", "x".repeat(88))
    );
    let read: u64 = rest.iter().map(|l| l.len() as u64 + 1).sum();
    assert!(read <= MAX_LOG_READ && read > MAX_LOG_READ - 100, "{read}");

    // A cut right at a line start keeps that line: 1 MiB is not a multiple of 100, so build a
    // log whose last MAX_LOG_READ bytes are exactly whole lines (16-byte lines).
    let line16 = |i: usize| format!("entry {i:09}\n"); // 15 chars + \n
    let text: String = (0..(MAX_LOG_READ as usize / 16) * 2).map(line16).collect();
    std::fs::write(&log, &text).unwrap();
    let lines = new_log_lines(&log, 0).unwrap();
    assert_eq!(lines.len() - 1, MAX_LOG_READ as usize / 16);
    assert_eq!(lines[1], line16(MAX_LOG_READ as usize / 16).trim_end());

    // Under the cap: everything after the mark, and no note.
    std::fs::write(&log, numbered(10)).unwrap();
    assert_eq!(new_log_lines(&log, 500).unwrap().len(), 5);

    // UTF-16LE: the cut stays on a code unit, and the lines decode.
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(utf16(&numbered(12_000))); // 2.4 MB
    std::fs::write(&log, &bytes).unwrap();
    let lines = new_log_lines(&log, 2).unwrap();
    assert_eq!(lines[0], OLDER_SKIPPED);
    assert!(
        lines[1..]
            .iter()
            .all(|l| l.len() == 99 && l.starts_with("line "))
    );
    assert_eq!(
        lines.last().unwrap(),
        &format!("line 11999 {}", "x".repeat(88))
    );
}
