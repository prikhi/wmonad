//! Attaching sinks, the sink threads, flushing and closing.

use std::io;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use jiff::Timestamp;
use test_assert::{
    assert_contains, assert_exactly, assert_len, assert_ok, assert_one, assert_some,
    assert_starts_with, assert_that, hint,
};
use wmonad_comp::clock::RealDeadline;
use wmonad_comp::log::{
    AttachError, Caps, FlushTimedOut, Hub, LogRecord, MESSAGE_MAX, Process, QueueCaps,
    RING_RECORDS, Sink, Value,
};

use wmonad_test_support::clock::FakeClock;

use crate::{Probe, Seen, draft, wall0};

/// Take `n` records from a probe, in order.
#[track_caller]
fn take(rx: &Receiver<Seen>, n: usize) -> Vec<Seen> {
    let mut seen = Vec::with_capacity(n);
    // A loop, not a `map`: a closure does not track its caller.
    for nth in 1..=n {
        let hint = hint!("what the probe saw as record").with(format_args!("{nth} of {n}"));
        seen.push(assert_ok(&hint, rx.recv()));
    }
    seen
}

fn texts(seen: &[Seen]) -> Vec<String> {
    seen.iter()
        .map(|s| s.record.draft().message.clone())
        .collect()
}

#[test]
fn the_default_ring_keeps_ten_thousand_records() {
    let hub = Hub::new(FakeClock::at(wall0()));
    for _ in 0..=RING_RECORDS {
        hub.record(Process::Comp, draft("m"));
    }
    let ring = hub.ring();
    assert_eq!(ring.len(), RING_RECORDS);
    assert_eq!(ring[0].seq(), 2);
}

#[test]
fn sinks_are_attached_once() {
    let hub = Hub::new(FakeClock::at(wall0()));
    let (a, _rx_a) = Probe::new("a");
    let (b, _rx_b) = Probe::new("b");
    assert_eq!(hub.attach(vec![Box::new(a)]), Ok(()));
    assert_eq!(
        hub.attach(vec![Box::new(b)]),
        Err(AttachError::AlreadyAttached)
    );
    hub.close(Duration::from_secs(5));
    let (c, _rx_c) = Probe::new("c");
    assert_eq!(hub.attach(vec![Box::new(c)]), Err(AttachError::Closed));
}

#[test]
fn waits_records_reach_every_sink_in_order() {
    let hub = Hub::new(FakeClock::at(wall0()));
    let (a, rx_a) = Probe::new("a");
    let (b, rx_b) = Probe::new("b");
    hub.attach(vec![Box::new(a), Box::new(b)]).unwrap();
    for m in ["one", "two", "three"] {
        hub.record(Process::Comp, draft(m));
    }
    assert_eq!(texts(&take(&rx_a, 3)), ["one", "two", "three"]);
    assert_eq!(texts(&take(&rx_b, 3)), ["one", "two", "three"]);
}

#[test]
fn waits_replayed_records_get_their_own_wall_time() {
    let clock = FakeClock::at(wall0());
    let hub = Hub::new(clock.clone());
    clock.advance(Duration::from_secs(10));
    hub.record(Process::Comp, draft("early"));
    clock.advance(Duration::from_secs(5));
    let (probe, rx) = Probe::new("probe");
    hub.attach(vec![Box::new(probe)]).unwrap();
    clock.advance(Duration::from_secs(1));
    hub.record(Process::Comp, draft("live"));
    let seen = take(&rx, 2);
    let at = |secs| wall0().checked_add(Duration::from_secs(secs)).unwrap();
    assert_eq!(texts(&seen), ["early", "live"]);
    assert_eq!(seen[0].wall, at(10));
    assert_eq!(seen[1].wall, at(16));
}

#[test]
fn waits_a_stuck_sink_does_not_hold_the_others() {
    let hub = Hub::new(FakeClock::at(wall0()));
    let (stuck, open, _rx_stuck) = Probe::gated("stuck");
    let (free, rx_free) = Probe::new("free");
    hub.attach(vec![Box::new(stuck), Box::new(free)]).unwrap();
    for m in ["one", "two", "three"] {
        hub.record(Process::Comp, draft(m));
    }
    assert_eq!(texts(&take(&rx_free, 3)), ["one", "two", "three"]);
    drop(open);
}

/// A sink that panics on the record whose message is `boom`.
struct Panicky;

impl Sink for Panicky {
    fn name(&self) -> &'static str {
        "panicky"
    }

    fn write(&mut self, record: &LogRecord, _: Timestamp) -> io::Result<()> {
        assert_ne!(record.draft().message, "boom", "the sink broke");
        Ok(())
    }
}

#[test]
fn waits_a_panicking_sink_does_not_stop_the_others() {
    let hub = Hub::new(FakeClock::at(wall0()));
    let (free, rx_free) = Probe::new("free");
    hub.attach(vec![Box::new(Panicky), Box::new(free)]).unwrap();
    for m in ["one", "boom"] {
        hub.record(Process::Comp, draft(m));
    }
    // The flush returns once the dead sink retired what it held. Its note
    // waits for the next record, which takes it in first: a record after
    // the panic may follow the note, so the test waits for the panic.
    assert_eq!(hub.flush(Duration::from_secs(20)), Ok(()));
    hub.record(Process::Comp, draft("after"));
    let [one, boom, panicked, after] =
        assert_exactly!("the texts the free sink saw", texts(&take(&rx_free, 4)));
    assert_eq!([one, boom], ["one", "boom"]);
    assert_eq!(after, "after");
    assert_contains!(
        "the text of the note of a panicked sink",
        "panicked",
        &panicked
    );
    let note = &take_note(&hub, "panicked");
    assert_eq!(
        note.draft().fields,
        [("sink".to_owned(), Value::Text("panicky".to_owned()))]
    );
    assert_eq!(note.draft().target.as_str(), "comp.log");
}

/// The first record of the ring whose message holds `word`.
#[track_caller]
fn take_note(hub: &Hub, word: &str) -> Arc<LogRecord> {
    assert_some(
        &hint!("the record of the ring whose message holds").with(word),
        hub.ring()
            .into_iter()
            .find(|r| r.draft().message.contains(word)),
    )
}

#[test]
fn waits_a_full_queue_drops_its_oldest_and_says_so() {
    let caps = Caps {
        queue: QueueCaps {
            records: 2,
            bytes: 1 << 20,
        },
        ..Caps::default()
    };
    let hub = Hub::with_caps(FakeClock::at(wall0()), caps);
    let (probe, open, rx) = Probe::gated("probe");
    hub.attach(vec![Box::new(probe)]).unwrap();
    hub.record(Process::Comp, draft("one"));
    // Let `one` through, and wait until it is written, so the queue is
    // empty and the probe waits for its next token.
    open.send(()).unwrap();
    assert_eq!(texts(&take(&rx, 1)), ["one"]);
    for m in ["two", "three", "four", "five"] {
        hub.record(Process::Comp, draft(m));
    }
    // Which records the cap drops depends on when the thread took `two`;
    // either way the oldest go, the newest stays, and order holds.
    for _ in 0..3 {
        open.send(()).unwrap();
    }
    assert_eq!(hub.flush(Duration::from_secs(20)), Ok(()));
    // The sink notes its drops as it takes its next record, and the hub
    // turns a note into a record of its own at its next `record`, so a
    // drop note can pass the queue among the texts: set the notes apart.
    let (notes, sent): (Vec<Seen>, Vec<Seen>) = rx
        .try_iter()
        .partition(|s| s.record.draft().target.as_str() == "comp.log");
    for note in texts(&notes) {
        assert_starts_with(
            &hint!("a note that passed the queue").with(format_args!("{note:?}")),
            "dropped ",
            &note,
        );
    }
    // The cap holds for notes too: the record the probe held, then the two
    // the queue keeps.
    assert_that!(
        "the records that passed a full queue, notes included",
        "at most three",
        &(notes.len() + sent.len()),
        |count| *count <= 3
    );
    let seen = texts(&sent);
    let order = ["two", "three", "four", "five"];
    // A loop, not a `map`: a closure does not track its caller.
    let mut ranks = Vec::with_capacity(seen.len());
    for text in &seen {
        ranks.push(assert_some(
            &hint!("the rank in the order sent of a text the probe saw")
                .with(format_args!("{text:?}, of {seen:?}")),
            order.iter().position(|o| o == text),
        ));
    }
    assert_that(
        &hint!("the ranks in the order sent of the texts").with(format_args!("{seen:?}")),
        &hint!("ranks that rise"),
        &ranks,
        |ranks| ranks.windows(2).all(|w| w[0] < w[1]),
    );
    assert_that!(
        "the texts that passed a full queue",
        "two or three texts",
        &seen,
        |seen| (2..=3).contains(&seen.len())
    );
    assert_eq!(seen.last().map(String::as_str), Some("five"));
    hub.record(Process::Comp, draft("six"));
    let note = take_note(&hub, "dropped");
    assert_starts_with(
        &hint!("the message of the note").with(format_args!("{note:?}")),
        "dropped ",
        &note.draft().message,
    );
}

#[test]
fn waits_a_flush_waits_only_for_records_given_before_it() {
    let hub = Hub::new(FakeClock::at(wall0()));
    let (probe, open, rx) = Probe::gated("probe");
    hub.attach(vec![Box::new(probe)]).unwrap();
    hub.record(Process::Comp, draft("before"));
    let ticket = hub.flush_ticket();
    hub.record(Process::Comp, draft("after"));
    open.send(()).unwrap();
    assert_eq!(
        ticket.wait(RealDeadline::after(Duration::from_secs(20))),
        Ok(())
    );
    assert_eq!(texts(&take(&rx, 1)), ["before"]);
    // `after` is still held at the gate.
    assert_eq!(rx.try_recv().map(|_| ()), Err(TryRecvError::Empty));
    open.send(()).unwrap();
    assert_eq!(texts(&take(&rx, 1)), ["after"]);
}

#[test]
fn waits_a_flush_times_out_on_a_stuck_sink() {
    let hub = Hub::new(FakeClock::at(wall0()));
    let (probe, open, _rx) = Probe::gated("probe");
    hub.attach(vec![Box::new(probe)]).unwrap();
    hub.record(Process::Comp, draft("held"));
    assert_eq!(hub.flush(Duration::from_millis(50)), Err(FlushTimedOut));
    drop(open);
}

/// A sink that flushes the hub from its own thread on each write.
struct SelfFlusher {
    hub: Arc<Hub>,
    result: std::sync::mpsc::Sender<Result<(), FlushTimedOut>>,
}

impl Sink for SelfFlusher {
    fn name(&self) -> &'static str {
        "self-flusher"
    }

    fn write(&mut self, _: &LogRecord, _: Timestamp) -> io::Result<()> {
        let flushed = self.hub.flush(Duration::from_secs(5));
        self.result.send(flushed).map_err(io::Error::other)
    }
}

#[test]
fn waits_a_flush_on_a_sink_thread_does_not_wait_for_itself() {
    let hub = Hub::new(FakeClock::at(wall0()));
    let (result, rx) = std::sync::mpsc::channel();
    let sink = SelfFlusher {
        hub: Arc::clone(&hub),
        result,
    };
    hub.attach(vec![Box::new(sink)]).unwrap();
    hub.record(Process::Comp, draft("one"));
    assert_eq!(rx.recv().unwrap(), Ok(()));
}

#[test]
fn waits_closing_writes_what_the_sinks_hold() {
    let hub = Hub::new(FakeClock::at(wall0()));
    let (probe, rx) = Probe::new("probe");
    hub.attach(vec![Box::new(probe)]).unwrap();
    for m in ["one", "two"] {
        hub.record(Process::Comp, draft(m));
    }
    hub.close(Duration::from_secs(20));
    assert_eq!(texts(&rx.try_iter().collect::<Vec<_>>()), ["one", "two"]);
    // The ring still takes records; the sinks are gone.
    hub.record(Process::Comp, draft("three"));
    assert_len!("the ring after the hub closed", 3, &hub.ring());
}

#[test]
fn waits_closing_gives_up_on_a_stuck_sink() {
    let hub = Hub::new(FakeClock::at(wall0()));
    let (stuck, open, _rx) = Probe::gated("stuck");
    hub.attach(vec![Box::new(stuck)]).unwrap();
    hub.record(Process::Comp, draft("held"));
    hub.close(Duration::from_millis(50));
    drop(open);
}

/// The one record the hub keeps for a draft with `message`.
#[track_caller]
fn kept(message: &str) -> Arc<LogRecord> {
    let hub = Hub::new(FakeClock::at(wall0()));
    hub.record(Process::Wm, draft(message));
    Arc::clone(assert_one(&hint!("the records of the ring"), &hub.ring()))
}

#[test]
fn a_message_at_the_cap_is_kept_whole() {
    let record = kept(&"x".repeat(MESSAGE_MAX));
    assert_eq!(record.draft().message.len(), MESSAGE_MAX);
    assert_eq!(record.draft().fields, []);
}

#[test]
fn a_longer_message_is_cut_at_the_cap_and_says_how_long_it_was() {
    let record = kept(&"x".repeat(MESSAGE_MAX + 1));
    assert_eq!(record.draft().message, "x".repeat(MESSAGE_MAX));
    assert_eq!(
        record.draft().fields,
        [("message_bytes".to_owned(), Value::Uint(16_385))]
    );
}

#[test]
fn a_text_field_past_the_cap_is_cut_and_says_how_long_it_was_after_the_drafts_own_fields() {
    let hub = Hub::new(FakeClock::at(wall0()));
    let mut fields = draft("m");
    fields.fields = vec![
        (
            "output".to_owned(),
            Value::Text(format!("{}é", "x".repeat(MESSAGE_MAX - 1))),
        ),
        ("whole".to_owned(), Value::Text("y".repeat(MESSAGE_MAX))),
        ("count".to_owned(), Value::Uint(3)),
        ("said".to_owned(), Value::Text("z".repeat(MESSAGE_MAX + 2))),
    ];
    hub.record(Process::Comp, fields);
    let ring = hub.ring();
    let record = assert_one(&hint!("the records of the ring"), &ring);
    assert_eq!(
        record.draft().fields,
        [
            (
                "output".to_owned(),
                Value::Text("x".repeat(MESSAGE_MAX - 1))
            ),
            ("whole".to_owned(), Value::Text("y".repeat(MESSAGE_MAX))),
            ("count".to_owned(), Value::Uint(3)),
            ("said".to_owned(), Value::Text("z".repeat(MESSAGE_MAX))),
            ("output_bytes".to_owned(), Value::Uint(16_385)),
            ("said_bytes".to_owned(), Value::Uint(16_386)),
        ]
    );
    assert_eq!(record.draft().message, "m");
}

#[test]
fn a_message_is_cut_before_a_character_it_would_split() {
    // The two bytes of the last character straddle the cap.
    let record = kept(&format!("{}é", "x".repeat(MESSAGE_MAX - 1)));
    assert_eq!(record.draft().message, "x".repeat(MESSAGE_MAX - 1));
    assert_eq!(
        record.draft().fields,
        [("message_bytes".to_owned(), Value::Uint(16_385))]
    );
}

#[test]
fn a_cut_message_gives_back_the_memory_it_held() {
    let record = kept(&"x".repeat(1 << 20));
    assert_that!(
        "the capacity of the cut message",
        "no more than twice the cap, not the megabyte it was",
        &record.draft().message.capacity(),
        |capacity| *capacity <= 2 * MESSAGE_MAX
    );
}

#[test]
fn waits_sinks_and_the_ring_get_the_cut_record() {
    let caps = Caps {
        ring_bytes: 4 * MESSAGE_MAX,
        ..Caps::default()
    };
    let hub = Hub::with_caps(FakeClock::at(wall0()), caps);
    let (probe, rx) = Probe::new("probe");
    hub.attach(vec![Box::new(probe)]).unwrap();
    for _ in 0..3 {
        let mut long = draft(&"x".repeat(1 << 20));
        long.fields.push(("key".to_owned(), Value::Uint(7)));
        // The compositor's own records, where `kept` gives the WM's.
        hub.record(Process::Comp, long);
    }
    let expected = [
        ("key".to_owned(), Value::Uint(7)),
        ("message_bytes".to_owned(), Value::Uint(1 << 20)),
    ];
    for seen in take(&rx, 3) {
        assert_eq!(seen.record.draft().message.len(), MESSAGE_MAX);
        assert_eq!(seen.record.draft().fields, expected);
    }
    // The ring counts each record at its cut size, so all three fit.
    assert_len(&hint!("the records of the ring"), 3, &hub.ring());
}
