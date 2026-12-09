//! The lines Shell wrote to `shell.log` since a recorded length. Read only.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// The most bytes read from the log in one check.
pub const MAX_LOG_READ: u64 = 1 << 20;

/// The lines of `path` after its first `from_len` bytes (at most [`MAX_LOG_READ`] bytes of
/// them), without line ends or blank lines. A file shorter than `from_len` was rotated, so all
/// of it is new. The text is UTF-16LE when the file starts with its BOM, else UTF-8; both are
/// decoded lossily.
pub fn new_log_lines(path: &Path, from_len: u64) -> io::Result<Vec<String>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut bom = [0u8; 3];
    let got = read_up_to(&mut file, &mut bom)?;
    let utf16 = got >= 2 && bom[..2] == [0xFF, 0xFE];
    let bom_len = if utf16 {
        2
    } else if got == 3 && bom == [0xEF, 0xBB, 0xBF] {
        3
    } else {
        0
    };
    let from = if from_len > len { 0 } else { from_len };
    let mut start = from.max(bom_len);
    // UTF-16 code units start at even offsets.
    if utf16 && start % 2 == 1 {
        start += 1;
    }
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(MAX_LOG_READ).read_to_end(&mut bytes)?;
    let text = if utf16 {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    Ok(text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

/// Fills as much of `buf` as the file has; the count read.
fn read_up_to(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match file.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}
