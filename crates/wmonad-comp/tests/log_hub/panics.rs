//! The panic hook. Each test sets the process's panic hook, so these rely
//! on nextest's one process per test.

use std::fs;
use std::io;
use std::panic;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use jiff::Timestamp;
use wmonad_comp::log::{Clock, Hub, Level, LogRecord, Process, Sink, flush_on_panic};

use crate::{FakeClock, draft, wall0};

type Shared = Arc<Mutex<Vec<String>>>;

fn copy(shared: &Shared) -> Vec<String> {
    shared
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// A sink that holds its first write until the gate opens, then appends
/// each message to a shared list.
struct Recorder {
    gate: Option<Receiver<()>>,
    out: Shared,
}

impl Sink for Recorder {
    fn name(&self) -> &'static str {
        "recorder"
    }

    fn write(&mut self, record: &LogRecord, _: Timestamp) -> io::Result<()> {
        if let Some(gate) = self.gate.take() {
            gate.recv().map_err(io::Error::other)?;
        }
        self.out
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(record.draft().message.clone());
        Ok(())
    }
}

/// Open the gate once the thread whose `/proc` task directory is `task`
/// sleeps, which in the hook is the flush waiting for the sinks, or once it
/// is gone. Without the flush the earlier hook runs while the gate is still
/// shut, so the tests cannot pass by luck.
fn open_when_asleep(task: PathBuf, open: Sender<()>) {
    thread::spawn(move || {
        let stat = Path::new("/proc").join(task).join("stat");
        while let Ok(text) = fs::read_to_string(&stat) {
            let state = text
                .rsplit_once(") ")
                .and_then(|(_, rest)| rest.chars().next());
            if state == Some('S') {
                break;
            }
            thread::yield_now();
        }
        open.send(()).unwrap_or_default();
    });
}

/// Set the hooks, outermost last: an earlier hook that copies what the
/// recorder wrote when it runs, the hub's hook, and a hook that opens the
/// recorder's gate once the panicking thread waits in the hub's flush.
/// Returns what the earlier hook saw.
fn hooks(hub: &Arc<Hub>, written: &Shared, open: Sender<()>) -> Arc<Mutex<Option<Vec<String>>>> {
    let at_hook = Arc::new(Mutex::new(None));
    let (theirs, seen) = (Arc::clone(written), Arc::clone(&at_hook));
    panic::set_hook(Box::new(move |_| {
        let now = copy(&theirs);
        *seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(now);
    }));
    flush_on_panic(hub);
    let inner = panic::take_hook();
    let open = Mutex::new(Some(open));
    panic::set_hook(Box::new(move |info| {
        let first = open.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let (Some(sender), Ok(task)) = (first, fs::read_link("/proc/thread-self")) {
            open_when_asleep(task, sender);
        }
        inner(info);
    }));
    at_hook
}

fn recorder() -> (Recorder, Sender<()>, Shared) {
    let (open, gate) = mpsc::channel();
    let out = Shared::default();
    let sink = Recorder {
        gate: Some(gate),
        out: Arc::clone(&out),
    };
    (sink, open, out)
}

#[test]
fn waits_a_panic_writes_queued_records_then_its_own_before_the_earlier_hook() {
    let hub = Hub::new(FakeClock::at(wall0()));
    let (sink, open, written) = recorder();
    hub.attach(vec![Box::new(sink)]).unwrap();
    let at_hook = hooks(&hub, &written, open);
    hub.record(Process::Comp, draft("one"));
    hub.record(Process::Comp, draft("two"));
    let panicked = thread::spawn(|| panic!("the event loop broke")).join();
    assert!(panicked.is_err());
    let seen = at_hook
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert_eq!(
        seen,
        Some(vec![
            "one".to_owned(),
            "two".to_owned(),
            "the event loop broke".to_owned()
        ])
    );
    let panic_record = hub.ring().pop().unwrap();
    assert_eq!(panic_record.draft().level, Level::Error);
    assert_eq!(panic_record.draft().target.as_str(), "comp.panic");
    assert!(panic_record.draft().location.is_some());
}

/// A clock that panics once, on the next monotonic read after it is armed.
/// The hub reads it while it holds its lock.
#[derive(Clone)]
struct BreakingClock {
    inner: FakeClock,
    armed: Arc<AtomicBool>,
}

impl Clock for BreakingClock {
    fn mono(&self) -> Duration {
        assert!(!self.armed.swap(false, Ordering::SeqCst), "the clock broke");
        self.inner.mono()
    }

    fn wall(&self) -> Timestamp {
        self.inner.wall()
    }
}

#[test]
fn waits_a_panic_under_the_hub_lock_still_flushes() {
    let armed = Arc::new(AtomicBool::new(false));
    let clock = BreakingClock {
        inner: FakeClock::at(wall0()),
        armed: Arc::clone(&armed),
    };
    let hub = Hub::new(clock);
    let (sink, open, written) = recorder();
    hub.attach(vec![Box::new(sink)]).unwrap();
    let at_hook = hooks(&hub, &written, open);
    hub.record(Process::Comp, draft("one"));
    hub.record(Process::Comp, draft("two"));
    let theirs = Arc::clone(&hub);
    let panicked = thread::spawn(move || {
        armed.store(true, Ordering::SeqCst);
        theirs.record(Process::Comp, draft("never"));
    })
    .join();
    assert!(panicked.is_err());
    let seen = at_hook
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    // The panicking thread held the lock, so its record is left out, but
    // what was queued before it is written.
    assert_eq!(seen, Some(vec!["one".to_owned(), "two".to_owned()]));
    // The hub goes on after the poisoned lock, with no gap in the numbers.
    assert_eq!(hub.record(Process::Comp, draft("after")), 3);
}

/// The holding clock's two channels: it says it holds the lock on the
/// first, and waits for its release on the second.
type Hold = (Sender<()>, Receiver<()>);

/// A clock whose next monotonic read, once armed, says so and then waits
/// for a token. The hub reads it while it holds its lock, so another
/// thread holds the lock exactly as long as the test wants.
#[derive(Clone)]
struct HoldingClock {
    inner: FakeClock,
    armed: Arc<AtomicBool>,
    holding: Arc<Mutex<Option<Hold>>>,
}

impl Clock for HoldingClock {
    fn mono(&self) -> Duration {
        if self.armed.swap(false, Ordering::SeqCst) {
            let pair = self
                .holding
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some((held, release)) = pair {
                held.send(()).unwrap_or_default();
                release.recv().unwrap_or_default();
            }
        }
        self.inner.mono()
    }

    fn wall(&self) -> Timestamp {
        self.inner.wall()
    }
}

#[test]
fn waits_a_panic_record_waits_out_another_threads_brief_hold() {
    let (held_tx, held_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let armed = Arc::new(AtomicBool::new(true));
    let clock = HoldingClock {
        inner: FakeClock::at(wall0()),
        armed,
        holding: Arc::new(Mutex::new(Some((held_tx, release_rx)))),
    };
    let hub = Hub::new(clock);
    flush_on_panic(&hub);
    // Release the holder as the panic starts, from another thread, so the
    // hook finds the lock busy at first.
    let inner = panic::take_hook();
    let release = Mutex::new(Some(release_tx));
    panic::set_hook(Box::new(move |info| {
        let first = release
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(sender) = first {
            thread::spawn(move || sender.send(()).unwrap_or_default());
        }
        inner(info);
    }));
    let theirs = Arc::clone(&hub);
    let holder = thread::spawn(move || theirs.record(Process::Comp, draft("held")));
    held_rx.recv().unwrap();
    let panicked = thread::spawn(|| panic!("broke while another thread logged")).join();
    assert!(panicked.is_err());
    holder.join().unwrap();
    let messages: Vec<String> = hub
        .ring()
        .iter()
        .map(|r| r.draft().message.clone())
        .collect();
    assert_eq!(messages, ["held", "broke while another thread logged"]);
}
