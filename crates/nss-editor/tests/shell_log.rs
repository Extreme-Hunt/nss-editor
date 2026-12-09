//! Reading the lines Shell added to `shell.log` since a recorded length.

use std::io::Write;

use nss_editor::install::new_log_lines;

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

    // Invalid UTF-8 is decoded lossily, not refused.
    std::fs::write(&log, b"bad \xFF byte\n").unwrap();
    assert_eq!(new_log_lines(&log, 0).unwrap(), ["bad \u{FFFD} byte"]);

    // A missing log is an error the caller shows.
    assert!(new_log_lines(&td.path().join("missing.log"), 0).is_err());
}

#[test]
fn log_reads_are_capped() {
    let td = tempfile::tempdir().unwrap();
    let log = td.path().join("shell.log");
    let line = "x".repeat(99) + "\n";
    std::fs::write(&log, line.repeat(20_000)).unwrap(); // 2 MB
    let lines = new_log_lines(&log, 0).unwrap();
    // At most 1 MiB read from the offset.
    let read: usize = lines.iter().map(|l| l.len() + 1).sum();
    assert!(read <= (1 << 20) + 1, "{read}");
    assert!(lines.len() > 10_000);
}
