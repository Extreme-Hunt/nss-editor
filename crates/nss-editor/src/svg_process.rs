//! Draws SVGs in a process of its own: this exe, started again with [`ARG`]. What a project of
//! someone else draws can then take no more than that process has: when it overflows its stack,
//! fills [`MAX_MEMORY`] or takes longer than [`DRAWING`], only it ends, and the next picture gets a
//! new one. It is given text and answers with pixels, both through pipes; it is told no paths and
//! opens no files.

use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::ColorImage;
use nss_preview::SvgText;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, GetProcessTimes};

use crate::svg;

/// The argument that makes the app draw SVGs for another one, instead of opening a window.
pub const ARG: &str = "--draw-svg";
/// The most memory the process may take, in bytes.
const MAX_MEMORY: usize = 512 << 20;
/// The stack of its thread that draws, which goes one level deeper for each level of nesting. Only
/// what is used takes memory.
const STACK: usize = 128 << 20;
/// How long a picture may take, counted from when the process has nothing else to do.
const DRAWING: Duration = Duration::from_secs(3);
/// How long the process may take to start: a virus scanner may read all of the exe first.
const STARTING: Duration = Duration::from_secs(30);
/// How long a process that broke off may take to be gone, before it is ended.
const ENDING: Duration = Duration::from_secs(1);
/// The first thing the process says. Another version, put in the exe's place since the app started,
/// says something else.
const HELLO: &[u8] = concat!("NSS Editor ", env!("CARGO_PKG_VERSION"), " draws\n").as_bytes();
/// The longest reason in an answer, in bytes.
const MAX_REASON: usize = 1000;

const DRAWN: u8 = 0;
const REFUSED: u8 = 1;

static EXE: OnceLock<PathBuf> = OnceLock::new();

/// Starts `exe` instead of the running program, which in a test isn't the app.
pub fn use_exe(exe: impl Into<PathBuf>) {
    let _ = EXE.set(exe.into());
}

/// Why there is no picture.
#[derive(Debug)]
pub(crate) enum Failure {
    /// What the text describes can't be drawn.
    Picture(String),
    /// Nothing is known of the picture: the process didn't start, or was ended by something else.
    Process,
}

/// The process that draws, started when there is something to draw.
#[derive(Default)]
pub(crate) struct Painter(Option<Process>);

impl Painter {
    /// The picture of `text` at `size` x `size` pixels. Takes no longer than [`STARTING`] and
    /// [`DRAWING`] together.
    pub fn draw(&mut self, text: &SvgText, size: u32) -> Result<ColorImage, Failure> {
        if text.len() > svg::MAX_TEXT {
            return Err(Failure::Picture("too large".into()));
        }
        let mut process = match self.0.take() {
            Some(process) => process,
            None => Process::start().map_err(|_| Failure::Process)?,
        };
        let answer = process.draw(text, size)?;
        // One that broke off is not kept.
        self.0 = Some(process);
        answer.map_err(Failure::Picture)
    }

    /// Ends the process; the next picture starts another.
    pub fn stop(&mut self) {
        self.0 = None;
    }

    /// The id of the process, while there is one.
    pub fn id(&self) -> Option<u32> {
        self.0.as_ref().map(|p| p.child.id())
    }
}

type Request = (SvgText, u32);
type Answer = Result<ColorImage, String>;

struct Process {
    child: Child,
    /// Ends the process when it is closed, also when the app crashes.
    _job: OwnedHandle,
    requests: Sender<Request>,
    answers: Receiver<io::Result<Answer>>,
}

impl Process {
    fn start() -> io::Result<Process> {
        let exe = match EXE.get() {
            Some(exe) => exe.clone(),
            None => std::env::current_exe()?,
        };
        let mut command = Command::new(&exe);
        command
            .arg(ARG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        // Not the project's, which could then not be moved or deleted.
        if let Some(dir) = exe.parent() {
            command.current_dir(dir);
        }
        let mut child = command.spawn()?;
        // Before it is given anything to draw.
        let job = limit(&child).inspect_err(|_| {
            let _ = child.kill();
        })?;
        let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        let (requests, asked) = channel();
        let (answer, answers) = channel();
        let (greet, greeted) = channel();
        let process = Process {
            child,
            _job: job,
            requests,
            answers,
        };
        // Reading and writing have no time limit: they end when the process does.
        std::thread::Builder::new()
            .name("svg process".into())
            .spawn(move || talk(to, from, &greet, &asked, &answer))?;
        let greeted = greeted.recv_timeout(STARTING);
        greeted.map_err(|_| io::ErrorKind::TimedOut)??;
        Ok(process)
    }

    fn draw(&mut self, text: &SvgText, size: u32) -> Result<Answer, Failure> {
        let before = cpu_time(&self.child);
        let _ = self.requests.send((text.clone(), size));
        let its_own_fault = match self.answers.recv_timeout(DRAWING) {
            Ok(Ok(answer)) => return Ok(answer),
            Ok(Err(_)) => self.broke_down(),
            // On a machine that is busy or asleep the time says nothing.
            Err(_) => cpu_time(&self.child).saturating_sub(before) >= DRAWING / 2,
        };
        Err(match its_own_fault {
            true => Failure::Picture("too complex to draw".into()),
            false => Failure::Process,
        })
    }

    /// Whether the process ended by a fault of its own, such as a full memory or stack, and not
    /// because something ended it.
    fn broke_down(&mut self) -> bool {
        let started = Instant::now();
        while started.elapsed() < ENDING {
            match self.child.try_wait() {
                // Windows' codes for a fault (0xC...) are negative.
                Ok(Some(status)) => return status.code().is_some_and(|c| c < 0),
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                Err(_) => return false,
            }
        }
        false
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

/// Puts `child` in a job of its own, which limits it for as long as the handle is open.
fn limit(child: &Child) -> io::Result<OwnedHandle> {
    // SAFETY: neither attributes nor a name; the result is checked and owned from here on.
    let job = unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        OwnedHandle::from_raw_handle(job)
    };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY
        | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    limits.ProcessMemoryLimit = MAX_MEMORY;
    // SAFETY: both handles are open, and `limits` is of the size and kind named.
    let done = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ) != 0
            && AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) != 0
    };
    done.then_some(job).ok_or_else(io::Error::last_os_error)
}

/// How long `child` has been computing; zero when Windows doesn't say.
fn cpu_time(child: &Child) -> Duration {
    let mut times = [FILETIME::default(); 4];
    let [created, ended, kernel, user] = &mut times;
    // SAFETY: the handle is open, and all four are written to only during the call.
    unsafe { GetProcessTimes(child.as_raw_handle(), created, ended, kernel, user) };
    // In steps of 100 ns.
    let steps = |t: &FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    Duration::from_nanos((steps(&times[2]) + steps(&times[3])).saturating_mul(100))
}

/// Passes requests and answers on until either side is gone, after the process said that it is
/// there.
fn talk(
    mut to: ChildStdin,
    mut from: ChildStdout,
    greet: &Sender<io::Result<()>>,
    requests: &Receiver<Request>,
    answers: &Sender<io::Result<Answer>>,
) {
    let mut hello = [0; HELLO.len()];
    let greeted = from.read_exact(&mut hello).and_then(|()| {
        let known = hello == HELLO;
        known.then_some(()).ok_or(io::ErrorKind::InvalidData.into())
    });
    if greet.send(greeted).is_err() {
        return;
    }
    // Ends with the `Process`, which has the other ends. One that broke off isn't asked again.
    for (text, size) in requests {
        let answer = ask(&mut to, &text, size).and_then(|()| answer(&mut from, size));
        if answers.send(answer).is_err() {
            return;
        }
    }
}

fn ask(to: &mut impl Write, text: &str, size: u32) -> io::Result<()> {
    write_number(to, size)?;
    write_number(to, text.len() as u32)?;
    to.write_all(text.as_bytes())?;
    to.flush()
}

/// The answer for a picture of `size`. One of another length is none: the process may be in the
/// hands of what it drew.
fn answer(from: &mut impl Read, size: u32) -> io::Result<Answer> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let mut kind = [0];
    from.read_exact(&mut kind)?;
    let length = read_number(from)? as usize;
    let fits = match kind[0] {
        DRAWN => length == svg::bytes(size),
        REFUSED => length <= MAX_REASON,
        _ => false,
    };
    if !fits {
        return Err(invalid());
    }
    let mut body = vec![0; length];
    from.read_exact(&mut body)?;
    if kind[0] == DRAWN {
        return svg::image(&body, size).map(Ok).ok_or_else(invalid);
    }
    let why = String::from_utf8_lossy(&body);
    Ok(Err(why.replace(char::is_control, " ")))
}

fn write_number(to: &mut impl Write, n: u32) -> io::Result<()> {
    to.write_all(&n.to_le_bytes())
}

fn read_number(from: &mut impl Read) -> io::Result<u32> {
    let mut n = [0; 4];
    from.read_exact(&mut n)?;
    Ok(u32::from_le_bytes(n))
}

/// The other side: draws what comes in, until the app closes the pipe.
pub fn serve() -> ExitCode {
    // SAFETY: takes flags only. Without them Windows may show a message, or write a report, for a
    // process that breaks down.
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
    let drawing = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(|| draw_all(&mut io::stdin().lock(), &mut io::stdout().lock()));
    match drawing.map(std::thread::JoinHandle::join) {
        Ok(Ok(Ok(()))) => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

fn draw_all(from: &mut impl Read, to: &mut impl Write) -> io::Result<()> {
    to.write_all(HELLO)?;
    to.flush()?;
    loop {
        let size = match read_number(from) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            size => size?,
        };
        let mut text = vec![0; read_number(from)? as usize];
        from.read_exact(&mut text)?;
        let text = String::from_utf8_lossy(&text);
        let drawn = catch_unwind(AssertUnwindSafe(|| svg::draw(&text, size)))
            .unwrap_or_else(|_| Err("it crashed the parser".into()));
        let (kind, body) = match drawn {
            Ok(pixels) => (DRAWN, pixels),
            Err(why) => {
                let end = why.floor_char_boundary(MAX_REASON);
                (REFUSED, why.as_bytes()[..end].to_vec())
            }
        };
        to.write_all(&[kind])?;
        write_number(to, body.len() as u32)?;
        to.write_all(&body)?;
        to.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::JobObjects::{
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation,
        QueryInformationJobObject,
    };

    use super::*;

    /// What Windows says of `job`, as the struct that goes with `class`.
    fn read<T: Default>(job: &OwnedHandle, class: i32) -> T {
        let mut info = T::default();
        // SAFETY: the handle is open, and `info` is of the size named and the kind `class` fills.
        let ok = unsafe {
            QueryInformationJobObject(
                job.as_raw_handle(),
                class,
                (&raw mut info).cast(),
                size_of::<T>() as u32,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
        info
    }

    /// The time limit would end a picture that fills the memory too, only later.
    #[test]
    fn the_process_gets_at_most_512_mb() {
        // Waits for input that never comes.
        let mut child = Command::new("cmd.exe")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let job = limit(&child).unwrap();
        let limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION =
            read(&job, JobObjectExtendedLimitInformation);
        let flags = limits.BasicLimitInformation.LimitFlags;
        assert_ne!(flags & JOB_OBJECT_LIMIT_PROCESS_MEMORY, 0);
        assert_eq!(limits.ProcessMemoryLimit, 512 * 1024 * 1024);
        let inside: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION =
            read(&job, JobObjectBasicAccountingInformation);
        assert_eq!(inside.ActiveProcesses, 1, "it is in the job");
        // Closing the job ends it.
        drop(job);
        child.wait().unwrap();
    }
}
