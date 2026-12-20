//! The in-process router against a fake librenode (no Renode): the fake
//! runs a `RUN_FOR` as Renode does, holds on the calling thread (T0), GPIO
//! events from a thread of its own, and an event nested in a `SET_STATE`
//! on the calling thread.

use super::*;
use crate::protocol::{BadAck, Client, GpioEvent, Held};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::thread::JoinHandle;

const Q: u64 = 10_000;
const HOLD_ID: i32 = 0x0B0B;

/// Renode, simulated.
#[derive(Default)]
struct Fake {
    shared: OnceLock<&'static HostShared>,
    boxes: Mutex<BTreeMap<usize, Vec<u8>>>,
    next_token: AtomicUsize,
    time_ns: AtomicU64,
    registered: AtomicBool,
    /// Cells (1-based) in which the CPU thread raises a GPIO event.
    events_at: Vec<u64>,
    /// Thread ids of the holds, and of the client requests nested in them.
    hold_tids: Mutex<Vec<i64>>,
    nested_tids: Mutex<Vec<i64>>,
    /// Thread ids of the events, and the answers they got.
    event_answers: Mutex<Vec<(i64, Vec<u8>)>>,
    /// The answers the holds got (Renode releases a hold on any answer).
    hold_answers: Mutex<Vec<Vec<u8>>>,
    /// Random yields in the fake's threads (seed), for the timing test.
    jitter: Option<AtomicU64>,
    /// On a RUN_FOR: open an event on another thread, then a hold on T0
    /// while it is open.
    two_open: bool,
}

struct FakeRef(&'static Fake);

impl Native for FakeRef {
    fn request(&self, payload: &[u8]) -> Result<Vec<u8>, i32> {
        Ok(self.0.request(payload))
    }
    fn respond(&self, token: usize, payload: &[u8]) -> i32 {
        self.0.boxes.lock().unwrap().insert(token, payload.to_vec());
        0
    }
    fn close_and_quit(&self) -> (i32, i32) {
        (0, 2)
    }
}

fn ok(cmd: u16, data: &[u8]) -> Vec<u8> {
    let mut p = cmd.to_le_bytes().to_vec();
    p.push(2);
    p.extend_from_slice(data);
    p
}

fn hold(ns: u64) -> Vec<u8> {
    let mut p = 7u16.to_le_bytes().to_vec();
    p.push(TYPE_EVENT_REQUEST);
    p.extend_from_slice(&HOLD_ID.to_le_bytes());
    p.extend_from_slice(&ns.to_le_bytes());
    p
}

fn event(desc: i32, ns: u64, state: bool) -> Vec<u8> {
    let mut p = 5u16.to_le_bytes().to_vec();
    p.push(TYPE_EVENT_REQUEST);
    p.extend_from_slice(&desc.to_le_bytes());
    p.extend_from_slice(&ns.to_le_bytes());
    p.push(u8::from(state));
    p.extend_from_slice(&[0; 7]);
    p
}

impl Fake {
    fn shared(&self) -> &'static HostShared {
        self.shared.get().expect("bound")
    }

    fn jitter(&self) {
        if let Some(j) = &self.jitter {
            // A 64-bit LCG: a few yields or a short sleep.
            let x = j
                .fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::SeqCst)
                .wrapping_mul(6_364_136_223_846_793_005);
            match (x >> 60) & 3 {
                0 => std::thread::sleep(Duration::from_micros((x >> 40) & 31)),
                1 => (0..((x >> 32) & 63)).for_each(|_| std::thread::yield_now()),
                _ => {}
            }
        }
    }

    /// Renode raises `payload` on this thread and waits for its answer.
    fn renode(&self, payload: Vec<u8>) -> Vec<u8> {
        self.jitter();
        let token = self.next_token.fetch_add(1, Ordering::SeqCst);
        self.shared().renode_request(payload, token);
        self.boxes
            .lock()
            .unwrap()
            .remove(&token)
            .expect("the handler answered before it returned")
    }

    fn event_on_cpu_thread(&'static self, ns: u64) {
        let h = std::thread::spawn(move || {
            let a = self.renode(event(0, ns, true));
            self.event_answers.lock().unwrap().push((gettid(), a));
        });
        h.join().unwrap();
    }

    fn request(&'static self, payload: &[u8]) -> Vec<u8> {
        self.jitter();
        let cmd = u16::from_le_bytes([payload[0], payload[1]]);
        let data = &payload[3..];
        match cmd {
            1 => {
                let ns = u64::from_le_bytes(data[..8].try_into().unwrap());
                if self.two_open {
                    let me = self;
                    std::thread::spawn(move || {
                        me.renode(event(0, 1, true));
                    });
                    while self.shared().state().open.is_empty() {
                        std::thread::yield_now();
                    }
                    self.renode(hold(Q));
                    unreachable!("the router parks this thread");
                }
                for _ in 0..ns / Q {
                    let t = self.time_ns.fetch_add(Q, Ordering::SeqCst) + Q;
                    let cell = t / Q;
                    if self.events_at.contains(&cell) {
                        self.event_on_cpu_thread(t - Q);
                    }
                    if self.registered.load(Ordering::SeqCst) {
                        self.hold_tids.lock().unwrap().push(gettid());
                        let a = self.renode(hold(t));
                        self.hold_answers.lock().unwrap().push(a);
                    }
                }
                ok(1, &[])
            }
            2 => {
                if !self.shared().state().open.is_empty() {
                    self.nested_tids.lock().unwrap().push(gettid());
                }
                ok(2, &self.time_ns.load(Ordering::SeqCst).to_le_bytes())
            }
            5 if data.get(4) == Some(&1) => {
                // SET_STATE: the pin's hook raises an event nested in the
                // request, on this thread.
                let a = self.renode(event(1, self.time_ns.load(Ordering::SeqCst), true));
                self.event_answers.lock().unwrap().push((gettid(), a));
                ok(5, &[])
            }
            7 => {
                self.registered.store(true, Ordering::SeqCst);
                ok(7, &[])
            }
            _ => ok(cmd, &[]),
        }
    }
}

struct Rig {
    fake: &'static Fake,
    shared: &'static HostShared,
    t0: Option<JoinHandle<()>>,
    t0_tid: i64,
}

fn rig(fake: Fake) -> (Rig, Wire) {
    let (shared, from) = HostShared::new();
    let fake: &'static Fake = Box::leak(Box::new(fake));
    let _ = fake.shared.set(shared);
    let _ = shared.native.set(Box::new(FakeRef(fake)));
    let (tx, rx) = channel();
    let t0 = std::thread::spawn(move || {
        shared.become_t0();
        tx.send(gettid()).unwrap();
        shared.serve();
    });
    let t0_tid = rx.recv().unwrap();
    while shared.phase.load(Ordering::SeqCst) != PHASE_SERVING {
        std::thread::yield_now();
    }
    let wire = Wire {
        shared,
        from,
        timeout: Some(Duration::from_secs(20)),
        closed: false,
    };
    (
        Rig {
            fake,
            shared,
            t0: Some(t0),
            t0_tid,
        },
        wire,
    )
}

impl Rig {
    /// A clean shutdown (T0 idle): close and quit, T0 joined.
    fn shutdown(mut self) -> (i32, i32) {
        assert!(self.shared.idle(), "idle before the shutdown");
        let (tx, rx) = channel();
        self.shared.t0_tx.send(ToHost::Shutdown(tx)).unwrap();
        let r = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        self.t0.take().unwrap().join().unwrap();
        r
    }
}

fn client(wire: Wire) -> Client {
    Client::inproc(wire, Duration::from_secs(20)).expect("CHECK_VERSION")
}

/// A frame as the engine sends it.
fn req(cmd: u16, data: &[u8]) -> Vec<u8> {
    let mut p = cmd.to_le_bytes().to_vec();
    p.push(TYPE_REQUEST);
    p.extend_from_slice(data);
    p
}

#[test]
fn transport_names() {
    assert_eq!("tcp".parse::<Transport>(), Ok(Transport::Tcp));
    assert_eq!("inproc".parse::<Transport>(), Ok(Transport::Inproc));
    assert_eq!(
        "local".parse::<Transport>().unwrap_err(),
        "tcp or inproc, not 'local'"
    );
    assert_eq!(Transport::default(), Transport::Tcp);
    assert_eq!(Transport::Inproc.to_string(), "inproc");
}

/// Design test 1: A client request comes back with the client's own id.
#[test]
fn client_request_keeps_its_id() {
    let (r, mut w) = rig(Fake::default());
    w.send(0x0042, &req(2, &0u64.to_le_bytes())).unwrap();
    let (id, p) = w.recv().unwrap();
    assert_eq!(id, 0x0042);
    assert_eq!(p, ok(2, &0u64.to_le_bytes()));
    let mut c = client(w);
    assert_eq!(c.get_time().unwrap(), 0);
    drop(c);
    assert_eq!(r.shutdown(), (0, 2));
}

/// Design test 2: A held `RUN_FOR`: every hold arrives on T0, a request nested in it
/// runs on T0 too (the hold's thread) and is answered before the hold's
/// answer is consumed; an event nested in a nested `SET_STATE` (on T0) is
/// answered inside it.
#[test]
fn held_run_for_nests_requests_on_the_hold_thread() {
    let (r, w) = rig(Fake::default());
    let mut c = client(w);
    c.register_time_elapsed(HOLD_ID).unwrap();
    let rid = c.send_run_for(5 * Q).unwrap();
    let mut holds = Vec::new();
    while let Held::Hold { mid, callback, ns } = c.next_held(rid).unwrap() {
        assert_eq!(callback, HOLD_ID);
        assert!(mid & 0x8000 != 0, "a Renode request's synthetic id");
        assert_eq!(c.get_time().unwrap(), ns, "nested GET_TIME");
        if ns == 3 * Q {
            c.gpio_set_state(0, 1, true).unwrap();
        }
        holds.push(ns);
        c.ack_hold(mid).unwrap();
    }
    assert_eq!(holds, (1..=5).map(|k| k * Q).collect::<Vec<_>>());
    assert_eq!(*r.fake.hold_answers.lock().unwrap(), vec![ok(7, &[]); 5]);
    let tids = r.fake.hold_tids.lock().unwrap().clone();
    assert_eq!(tids, vec![r.t0_tid; 5], "every hold on T0");
    let nested = r.fake.nested_tids.lock().unwrap().clone();
    assert_eq!(nested, vec![r.t0_tid; 5], "every nested request on T0");
    let ev = r.fake.event_answers.lock().unwrap().clone();
    assert_eq!(
        ev,
        vec![(r.t0_tid, ok(5, &[]))],
        "the nested event's answer"
    );
    assert_eq!(
        c.take_events(),
        vec![GpioEvent {
            descriptor: 1,
            time_ns: 3 * Q,
            state: true
        }]
    );
    drop(c);
    assert_eq!(r.shutdown(), (0, 2));
}

/// Design test 3: An event from another thread during a `RUN_FOR` reaches the engine,
/// and its answer reaches that thread (not T0, which is inside the
/// `RUN_FOR`).
#[test]
fn event_from_another_thread_during_run_for() {
    let (r, w) = rig(Fake {
        events_at: vec![2, 4],
        ..Fake::default()
    });
    let mut c = client(w);
    c.run_for(5 * Q).unwrap();
    assert_eq!(
        c.take_events(),
        vec![
            GpioEvent {
                descriptor: 0,
                time_ns: Q,
                state: true
            },
            GpioEvent {
                descriptor: 0,
                time_ns: 3 * Q,
                state: true
            }
        ]
    );
    let ev = r.fake.event_answers.lock().unwrap().clone();
    assert_eq!(ev.len(), 2);
    for (tid, a) in ev {
        assert_ne!(tid, r.t0_tid, "the event's own thread");
        assert_eq!(a, ok(5, &[]));
    }
    drop(c);
    assert_eq!(r.shutdown(), (0, 2));
}

/// The review's case: an event on another thread while T0 is idle at its
/// top level reaches the engine, and its answer reaches that thread, never
/// T0; T0 then serves the next request.
#[test]
fn event_while_t0_idle_is_answered_on_its_thread() {
    let (r, mut w) = rig(Fake::default());
    let fake = r.fake;
    let h = std::thread::spawn(move || {
        let a = fake.renode(event(9, 7, false));
        (gettid(), a)
    });
    let (id, p) = w.recv().unwrap();
    assert!(id & 0x8000 != 0);
    assert_eq!(p, event(9, 7, false));
    w.send(id, &ok(5, &[])).unwrap();
    let (tid, a) = h.join().unwrap();
    assert_ne!(tid, r.t0_tid);
    assert_eq!(a, ok(5, &[]));
    w.send(3, &req(2, &0u64.to_le_bytes())).unwrap();
    assert_eq!(w.recv().unwrap().0, 3);
    assert_eq!(r.shutdown(), (0, 2));
}

/// The review's case: a client request while another thread's Renode
/// request is open is refused (over TCP it would deadlock).
#[test]
fn client_request_during_another_threads_request_is_refused() {
    let (r, mut w) = rig(Fake::default());
    let fake = r.fake;
    std::thread::spawn(move || {
        fake.renode(event(9, 7, false));
    });
    let (id, _) = w.recv().unwrap();
    let e = w.send(4, &req(2, &0u64.to_le_bytes())).unwrap_err();
    assert!(e.to_string().contains("would deadlock"), "{e}");
    // Broken from then on, the answer included.
    assert!(w.send(id, &ok(5, &[])).is_err());
    assert!(!r.shared.idle());
}

/// Design test 4: An answer with the wrong id breaks the transport (in process there is
/// no id for Renode to log).
#[test]
fn wrong_id_answer_breaks() {
    let (r, w) = rig(Fake::default());
    let mut c = client(w);
    c.register_time_elapsed(HOLD_ID).unwrap();
    let rid = c.send_run_for(3 * Q).unwrap();
    let Held::Hold { mid, .. } = c.next_held(rid).unwrap() else {
        panic!("a hold")
    };
    let e = c.ack_hold_bad(mid, BadAck::WrongId).unwrap_err();
    assert!(e.to_string().contains("for Renode's open request"), "{e}");
    assert!(c.get_time().is_err(), "broken");
    assert!(!r.shared.idle());
}

/// Design test 5: A second answer to one hold breaks the transport (no open request,
/// or another hold's id: which, depends on how far Renode got).
#[test]
fn second_answer_breaks() {
    let (r, w) = rig(Fake::default());
    let mut c = client(w);
    c.register_time_elapsed(HOLD_ID).unwrap();
    let rid = c.send_run_for(3 * Q).unwrap();
    let Held::Hold { mid, .. } = c.next_held(rid).unwrap() else {
        panic!("a hold")
    };
    let e = c.ack_hold_bad(mid, BadAck::Twice).unwrap_err();
    assert!(e.to_string().contains("answer id"), "{e}");
    assert!(r.shared.broken().is_some());
}

/// `InvalidCommand` and `Error` answers pass through to Renode, as over
/// TCP (Renode logs them).
#[test]
fn invalid_and_error_answers_pass_through() {
    for kind in [BadAck::InvalidCommand, BadAck::Error] {
        let (r, w) = rig(Fake::default());
        let mut c = client(w);
        c.register_time_elapsed(HOLD_ID).unwrap();
        let rid = c.send_run_for(Q).unwrap();
        let Held::Hold { mid, .. } = c.next_held(rid).unwrap() else {
            panic!("a hold")
        };
        c.ack_hold_bad(mid, kind).unwrap();
        assert_eq!(c.next_held(rid).unwrap(), Held::RunForDone);
        let got = r.fake.hold_answers.lock().unwrap().clone();
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0][..3],
            [7, 0, if kind == BadAck::Error { 4 } else { 3 }]
        );
        drop(c);
        assert_eq!(r.shutdown(), (0, 2), "{kind:?}");
    }
}

/// Design test 6: Two Renode requests open on two threads at once break the transport.
#[test]
fn two_open_requests_on_two_threads_break() {
    let (_r, mut w) = rig(Fake {
        two_open: true,
        ..Fake::default()
    });
    w.send(1, &req(1, &Q.to_le_bytes())).unwrap();
    let (_, p) = w.recv().unwrap();
    assert_eq!(p, event(0, 1, true), "the other thread's event first");
    let e = w.recv().unwrap_err();
    assert!(e.to_string().contains("two Renode requests at once"), "{e}");
}

/// Design test 7, as far as a fake can take it: routing under jitter. A
/// held run with events from another thread and nested requests, 100 times
/// with random yields and sleeps in the fake's threads, gives the engine
/// the same frame sequence every time.
///
/// The order ACROSS threads is fixed by the fake, not by the router:
/// `event_on_cpu_thread` joins the event's thread before T0 raises the next
/// hold, so a router that delivered an off-thread frame after a later T0
/// frame could not fail this test. The jitter only moves the synchronous
/// handoffs. In Renode the same order rests on the time source's sync
/// phase: the hold is a synced-state action
/// (`TimeElapsedCallbackCommand.OnSyncedState`, read), and the sync phase
/// runs only after every CPU thread has reported its slice back, an event
/// being answered inside the slice (inference from `TimeSourceBase.cs`,
/// not tested). `InProcessExternalControl`'s request-chain lock
/// does not order them: a hold nested in the client's `RUN_FOR` does not
/// take it (`startsRequestChain` is false on that thread; read in
/// 1.17.1's source).
#[test]
fn routing_under_jitter() {
    fn once(seed: u64) -> Vec<String> {
        let (r, w) = rig(Fake {
            events_at: vec![2, 3, 7, 11, 12],
            jitter: Some(AtomicU64::new(seed)),
            ..Fake::default()
        });
        let mut c = client(w);
        let mut seen = Vec::new();
        c.register_time_elapsed(HOLD_ID).unwrap();
        let rid = c.send_run_for(15 * Q).unwrap();
        while let Held::Hold { mid, ns, .. } = c.next_held(rid).unwrap() {
            for e in c.take_events() {
                seen.push(format!("event {e:?}"));
            }
            seen.push(format!("hold {mid:#06x} {ns}"));
            seen.push(format!("time {}", c.get_time().unwrap()));
            if ns % (4 * Q) == 0 {
                c.gpio_set_state(0, 1, true).unwrap();
            }
            c.ack_hold(mid).unwrap();
        }
        for e in c.take_events() {
            seen.push(format!("event {e:?}"));
        }
        seen.push(format!("time {}", c.get_time().unwrap()));
        drop(c);
        assert_eq!(r.shutdown(), (0, 2));
        seen
    }
    let first = once(1);
    assert!(first.iter().filter(|l| l.starts_with("event")).count() >= 5);
    for seed in 2..=100 {
        assert_eq!(once(seed), first, "seed {seed}");
    }
}

#[test]
fn precheck_refuses_an_old_or_unknown_renode() {
    let d = std::env::temp_dir().join(format!("bb-inproc-precheck-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let launcher = d.join("renode");
    std::fs::write(&launcher, "").unwrap();
    let e = precheck("U1", &launcher).unwrap_err();
    assert!(
        e.contains("the version of") && e.contains("is not known"),
        "{e}"
    );
    std::fs::write(
        d.join(version::DEPS_FILE),
        "{\n  \"targets\": {\n    \".NETCoreApp,Version=v8.0\": {\n      \"Renode/1.17.0\": {}\n",
    )
    .unwrap();
    let e = precheck("U1", &launcher).unwrap_err();
    assert!(
        e.contains("needs Renode 1.17.1 or later") && e.contains("is 1.17.0"),
        "{e}"
    );
    std::fs::write(d.join(version::DEPS_FILE), "\"Renode/1.17.1\"").unwrap();
    let e = precheck("U1", &launcher).unwrap_err();
    assert!(
        e.contains("no librenode at") && e.contains("platform-lib/linux-x64/librenode.so"),
        "{e}"
    );
    let _ = std::fs::remove_dir_all(&d);
}
