//! Something slow beside the window: it runs on a thread, and the window looks in each frame
//! whether the result is there. Without anybody who waits for it, it is told to stop.

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::Ordering::{Relaxed, SeqCst};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};

use eframe::egui::Context;

/// The longest the app waits at its end for cancelled work to take away what it wrote.
const LAST_WAIT: Duration = Duration::from_secs(10);

const RUNNING: u8 = 0;
const STOPPED: u8 = 1;
const FINISHED: u8 = 2;

/// How far the work is, and whether anybody still wants its result.
#[derive(Default)]
pub struct Progress {
    state: AtomicU8,
    done: AtomicUsize,
    all: AtomicUsize,
    in_sight: AtomicBool,
}

impl Progress {
    /// An error once the result isn't wanted any more: called between two steps.
    pub fn go_on(&self) -> io::Result<()> {
        match self.state.load(SeqCst) {
            STOPPED => Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled")),
            _ => Ok(()),
        }
    }

    /// Before the step that makes the result count: an error when it was stopped, and it can't be
    /// any more.
    pub(crate) fn finish(&self) -> io::Result<()> {
        let _ = self
            .state
            .compare_exchange(RUNNING, FINISHED, SeqCst, SeqCst);
        self.go_on()
    }

    /// Whether it is stopped by that; else its result counts.
    pub fn stop(&self) -> bool {
        self.state
            .compare_exchange(RUNNING, STOPPED, SeqCst, SeqCst)
            .is_ok()
    }

    /// Whether the user sees a window of its own, and so what it waits for.
    pub fn set_in_sight(&self, is: bool) {
        self.in_sight.store(is, Relaxed);
    }

    pub(crate) fn is_in_sight(&self) -> bool {
        self.in_sight.load(Relaxed)
    }

    /// There are `all` steps to do.
    pub(crate) fn expect(&self, all: usize) {
        self.all.store(all, Relaxed);
    }

    pub(crate) fn step(&self) {
        self.done.fetch_add(1, Relaxed);
    }

    /// The steps done and all of them; `None` until it is known how many there are.
    pub(crate) fn so_far(&self) -> Option<(usize, usize)> {
        let all = self.all.load(Relaxed);
        (all > 0).then(|| (self.done.load(Relaxed), all))
    }
}

/// Work whose result somebody waits for.
pub(crate) struct Work<T> {
    coming: Receiver<T>,
    result: Option<io::Result<T>>,
    progress: Arc<Progress>,
    thread: Option<JoinHandle<()>>,
}

impl<T: Send + 'static> Work<T> {
    /// Runs `run` on a thread and has a frame drawn when it is done.
    pub(crate) fn start(
        ctx: &Context,
        run: impl FnOnce(&Arc<Progress>) -> T + Send + 'static,
    ) -> Work<T> {
        let (send, coming) = channel();
        let progress = Arc::new(Progress::default());
        let (shared, ctx) = (progress.clone(), ctx.clone());
        let run = move || {
            if let Ok(done) = catch_unwind(AssertUnwindSafe(|| run(&shared))) {
                let _ = send.send(done);
            }
            // After a panic this is what is noticed.
            drop(send);
            ctx.request_repaint();
        };
        let thread = Builder::new().name("beside the window".into()).spawn(run);
        Work {
            coming,
            result: None,
            progress,
            thread: thread.ok(),
        }
    }

    /// Whether there is a result, or will never be one.
    pub(crate) fn is_done(&mut self) -> bool {
        if self.result.is_none() {
            self.result = match self.coming.try_recv() {
                Ok(done) => Some(Ok(done)),
                Err(TryRecvError::Disconnected) => Some(Err(stopped())),
                Err(TryRecvError::Empty) => None,
            };
        }
        self.result.is_some()
    }

    /// The result, once it [`is_done`](Self::is_done); an error when there is none.
    pub(crate) fn result(mut self) -> io::Result<T> {
        self.result.take().unwrap_or_else(|| Err(stopped()))
    }

    pub(crate) fn progress(&self) -> &Progress {
        &self.progress
    }
}

fn stopped() -> io::Error {
    io::Error::other("it stopped unexpectedly")
}

impl<T> Drop for Work<T> {
    fn drop(&mut self) {
        self.progress.stop();
    }
}

/// Cancelled work that may still be taking away what it wrote. The app doesn't end before that.
#[derive(Default)]
pub(crate) struct Cancelled(Vec<JoinHandle<()>>);

impl Cancelled {
    pub(crate) fn add<T>(&mut self, mut work: Work<T>) {
        self.0.retain(|thread| !thread.is_finished());
        self.0.extend(work.thread.take());
    }
}

impl Drop for Cancelled {
    fn drop(&mut self) {
        let until = Instant::now() + LAST_WAIT;
        while self.0.iter().any(|t| !t.is_finished()) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait<T: Send + 'static>(mut work: Work<T>) -> io::Result<T> {
        while !work.is_done() {
            std::thread::sleep(Duration::from_millis(1));
        }
        work.result()
    }

    #[test]
    fn a_result_or_a_panic_is_noticed() {
        let ctx = Context::default();
        assert_eq!(wait(Work::start(&ctx, |_| 5)).unwrap(), 5);
        assert!(wait::<()>(Work::start(&ctx, |_| panic!("on purpose"))).is_err());
    }

    #[test]
    fn it_is_cancelled_or_finished_never_both() {
        let done = Progress::default();
        done.finish().unwrap();
        assert!(!done.stop() && done.go_on().is_ok());
        let cancelled = Progress::default();
        assert!(cancelled.stop());
        assert!(cancelled.finish().is_err() && cancelled.go_on().is_err());
    }

    #[test]
    fn dropped_work_stops_and_is_waited_for_when_cancelled() {
        let (send, ended) = channel();
        let work = Work::start(&Context::default(), move |progress| {
            while progress.go_on().is_ok() {
                std::thread::sleep(Duration::from_millis(1));
            }
            std::thread::sleep(Duration::from_millis(50));
            let _ = send.send(());
        });
        let mut cancelled = Cancelled::default();
        cancelled.add(work);
        drop(cancelled);
        assert_eq!(ended.try_recv(), Ok(()));
    }
}
