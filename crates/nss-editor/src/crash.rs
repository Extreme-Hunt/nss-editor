//! The crash report: what a panic said, where, and the backtrace, in `crash.log` in the app's
//! data folder. A release build has no console, so without it a crash leaves no trace.

use std::backtrace::Backtrace;
use std::io::{self, Write};
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::install::timestamp;

/// A log larger than this is started anew.
const MAX_LOG: u64 = 256 * 1024;

pub fn log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("crash.log")
}

/// Writes a report for every panic from now on (then does what was done before). Only the
/// message, place, backtrace and version are written: no texts and no environment.
pub fn install_hook(data_dir: PathBuf) {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Nothing can be done about a failure here, and a panic in the hook would abort.
        let _ = write_report(&data_dir, &describe(info));
        before(info);
    }));
}

fn describe(info: &PanicHookInfo<'_>) -> String {
    let message = info.payload_as_str().unwrap_or("(no message)");
    let place = info.location().map(ToString::to_string);
    let thread = std::thread::current();
    format!(
        "panic in thread '{}' at {}\n{}\n{}",
        thread.name().unwrap_or("unnamed"),
        place.as_deref().unwrap_or("(unknown place)"),
        without_text(message),
        Backtrace::force_capture()
    )
}

/// `message` without the text it quotes: a panic about slicing a string repeats that string,
/// which here is part of a user's file.
fn without_text(message: &str) -> &str {
    let slicing = ["char boundary", "when slicing", "out of bounds of"];
    match message.find(['`', '\'']) {
        Some(quote) if slicing.iter().any(|s| message.contains(s)) => &message[..quote],
        _ => message,
    }
}

/// Appends a report on `what` to the log.
pub fn write_report(data_dir: &Path, what: &str) -> io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let path = log_path(data_dir);
    let large = std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG);
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!large)
        .truncate(large)
        .open(path)?;
    let (version, time) = (env!("CARGO_PKG_VERSION"), timestamp(SystemTime::now()));
    log.write_all(format!("NSS Editor {version}, {time} UTC\n{what}\n\n").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::without_text;

    #[test]
    fn slicing_panics_do_not_quote_the_text() {
        let text = "secret caf\u{e9}";
        let end = text.len() - 1;
        let panic = std::panic::catch_unwind(|| text[..end].len()).unwrap_err();
        let message = panic.downcast_ref::<String>().unwrap();
        assert!(!without_text(message).contains("secret"), "{message}");
        assert!(without_text(message).contains("char boundary"), "{message}");
        let other = "called `Option::unwrap()` on a `None` value";
        assert_eq!(without_text(other), other);
    }
}
