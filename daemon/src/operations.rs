use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    Status,
    Gear(u8),
    Manual(u16),
    Automatic,
    Rgb(bool),
    Recover,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Complete(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubmitError {
    Full,
    Closed,
    Timeout,
    Uncertain,
    Backend(String),
}

pub trait Backend: Send + 'static {
    fn startup_recovery(&mut self) -> Result<bool, String>;
    fn execute(&mut self, operation: Operation) -> Result<String, String>;
    fn recover(&mut self) -> Result<String, String>;
    fn auto_tick(&mut self) -> Result<(), String>;
}
struct Request {
    operation: Operation,
    reply: SyncSender<Result<String, SubmitError>>,
}
enum Message {
    Request(Request),
    Stop,
}
pub struct Owner {
    tx: SyncSender<Message>,
    stopping: Arc<AtomicBool>,
}
impl Owner {
    pub fn start<B: Backend>(backend: B, capacity: usize, auto_period: Duration) -> Self {
        let (tx, rx) = mpsc::sync_channel(capacity);
        let stopping = Arc::new(AtomicBool::new(false));
        let actor_stopping = stopping.clone();
        thread::spawn(move || run(backend, rx, capacity, auto_period, actor_stopping));
        Self { tx, stopping }
    }
    pub fn try_submit(
        &self,
        operation: Operation,
        timeout: Duration,
    ) -> Result<Outcome, SubmitError> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Message::Request(Request { operation, reply }))
            .map_err(|e| match e {
                TrySendError::Full(_) => SubmitError::Full,
                TrySendError::Disconnected(_) => SubmitError::Closed,
            })?;
        match rx.recv_timeout(timeout) {
            Ok(Ok(value)) => Ok(Outcome::Complete(value)),
            Ok(Err(error)) => Err(error),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(SubmitError::Timeout),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(SubmitError::Uncertain),
        }
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        let _ = self.tx.try_send(Message::Stop);
    }
}

fn run<B: Backend>(
    mut backend: B,
    rx: Receiver<Message>,
    capacity: usize,
    period: Duration,
    stopping: Arc<AtomicBool>,
) {
    let (mut uncertain, mut auto) = match backend.startup_recovery() {
        Ok(enabled) => (false, enabled),
        Err(_) => (true, false),
    };
    let mut next_tick = Instant::now() + period;
    let mut pending = VecDeque::new();
    loop {
        if stopping.load(Ordering::Acquire) {
            break;
        }
        if auto && !uncertain && Instant::now() >= next_tick {
            if pending.is_empty() {
                // Snapshot the bounded queue; inspect overrides behind earlier status requests.
                for _ in 0..capacity {
                    match rx.recv_timeout(Duration::ZERO) {
                        Ok(message) => pending.push_back(message),
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            }
            let priority = pending.iter().any(|message| {
                matches!(
                    message,
                    Message::Stop
                        | Message::Request(Request {
                            operation: Operation::Manual(_)
                                | Operation::Gear(_)
                                | Operation::Recover,
                            ..
                        })
                )
            });
            if !priority {
                if backend.auto_tick().is_err() {
                    uncertain = true;
                    auto = false;
                }
                next_tick = Instant::now() + period;
                continue;
            }
        }
        let message = match pending.pop_front() {
            Some(message) => Ok(message),
            None => rx.recv_timeout(next_tick.saturating_duration_since(Instant::now())),
        };
        match message {
            Ok(Message::Stop) => break,
            Ok(Message::Request(req)) => {
                if uncertain && req.operation != Operation::Recover {
                    let _ = req.reply.send(Err(SubmitError::Uncertain));
                    continue;
                }
                if req.operation == Operation::Recover {
                    match backend.recover() {
                        Ok(value) => {
                            uncertain = false;
                            auto = false;
                            if req.reply.send(Ok(value)).is_err() {
                                uncertain = true;
                            }
                        }
                        Err(error) => {
                            uncertain = true;
                            let _ = req.reply.send(Err(SubmitError::Backend(error)));
                        }
                    }
                    continue;
                }
                let op = req.operation;
                if matches!(op, Operation::Manual(_) | Operation::Gear(_)) {
                    auto = false;
                }
                if op == Operation::Automatic {
                    auto = true;
                }
                match backend.execute(op) {
                    Ok(value) => {
                        if req.reply.send(Ok(value)).is_err() {
                            uncertain = true;
                            auto = false;
                        }
                    }
                    Err(error) => {
                        uncertain = true;
                        auto = false;
                        let _ = req.reply.send(Err(SubmitError::Backend(error)));
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !uncertain && auto && backend.auto_tick().is_err() {
                    uncertain = true;
                    auto = false;
                }
                next_tick = Instant::now() + period;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    };
    #[derive(Clone)]
    struct Fake {
        events: Arc<Mutex<Vec<String>>>,
        gate: Option<(
            SyncSender<()>,
            Arc<Mutex<Receiver<()>>>,
            Arc<std::sync::atomic::AtomicBool>,
        )>,
        fail_recovery: Arc<AtomicUsize>,
        startup_auto: bool,
    }
    impl Fake {
        fn new() -> Self {
            Self {
                events: Arc::new(Mutex::new(vec![])),
                gate: None,
                fail_recovery: Arc::new(AtomicUsize::new(0)),
                startup_auto: false,
            }
        }
        fn events(&self) -> Vec<String> {
            self.events.lock().unwrap().clone()
        }
        fn push(&self, s: String) {
            self.events.lock().unwrap().push(s);
        }
    }
    impl Backend for Fake {
        fn startup_recovery(&mut self) -> Result<bool, String> {
            self.push("startup".into());
            Ok(self.startup_auto)
        }
        fn execute(&mut self, op: Operation) -> Result<String, String> {
            let name = format!("{op:?}");
            self.push(format!("begin:{name}"));
            if let Some((started, release, used)) = &self.gate {
                if matches!(
                    op,
                    Operation::Manual(9) | Operation::Rgb(true) | Operation::Status
                ) && !used.swap(true, Ordering::SeqCst)
                {
                    self.push(format!("ack:{name}"));
                    let _ = started.try_send(());
                    let _ = release.lock().unwrap().recv_timeout(Duration::from_secs(2));
                }
            }
            self.push(format!("end:{name}"));
            Ok(name)
        }
        fn recover(&mut self) -> Result<String, String> {
            self.push("recover".into());
            if self
                .fail_recovery
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                    if n > 0 {
                        Some(n - 1)
                    } else {
                        None
                    }
                })
                .is_ok()
            {
                Err("recovery failed".into())
            } else {
                Ok("verified".into())
            }
        }
        fn auto_tick(&mut self) -> Result<(), String> {
            self.push("tick".into());
            Ok(())
        }
    }
    fn submit(o: &Owner, op: Operation) -> Result<Outcome, SubmitError> {
        o.try_submit(op, Duration::from_secs(1))
    }
    #[test]
    fn startup_recovery_precedes_requests() {
        let f = Fake::new();
        let o = Owner::start(f.clone(), 8, Duration::from_secs(10));
        submit(&o, Operation::Status).unwrap();
        assert_eq!(f.events()[0], "startup");
    }
    #[test]
    fn startup_auto_state_is_restored() {
        for enabled in [false, true] {
            let mut f = Fake::new();
            f.startup_auto = enabled;
            let _o = Owner::start(f.clone(), 8, Duration::from_millis(10));
            for _ in 0..100 {
                if f.events().iter().any(|e| e == "tick") {
                    break;
                }
                thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(f.events().iter().any(|e| e == "tick"), enabled);
        }
    }
    #[test]
    fn busy_status_queue_does_not_starve_auto_deadline() {
        let f = Fake::new();
        let o = Arc::new(Owner::start(f.clone(), 64, Duration::from_millis(20)));
        submit(&o, Operation::Automatic).unwrap();
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker = {
            let o = o.clone();
            let done = done.clone();
            thread::spawn(move || {
                while !done.load(Ordering::SeqCst) {
                    let _ = o.try_submit(Operation::Status, Duration::from_millis(100));
                }
            })
        };
        for _ in 0..100 {
            if f.events().iter().any(|e| e == "tick") {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        done.store(true, Ordering::SeqCst);
        worker.join().unwrap();
        assert!(f.events().iter().any(|e| e == "tick"));
    }
    #[test]
    fn concurrent_callers_are_serialized() {
        let mut f = Fake::new();
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        f.gate = Some((
            started_tx,
            Arc::new(Mutex::new(release_rx)),
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        ));
        let o = Arc::new(Owner::start(f.clone(), 8, Duration::from_secs(10)));
        let a = {
            let o = o.clone();
            thread::spawn(move || submit(&o, Operation::Manual(9)))
        };
        assert!(started_rx.recv_timeout(Duration::from_secs(1)).is_ok());
        let b = {
            let o = o.clone();
            thread::spawn(move || submit(&o, Operation::Rgb(true)))
        };
        release_tx.send(()).unwrap();
        a.join().unwrap().unwrap();
        b.join().unwrap().unwrap();
        let e = f.events();
        let first_end = e.iter().position(|x| x == "end:Manual(9)").unwrap();
        let second_start = e.iter().position(|x| x == "begin:Rgb(true)").unwrap();
        assert!(first_end < second_start);
    }
    #[test]
    fn manual_disables_auto_before_later_ticks() {
        let f = Fake::new();
        let o = Owner::start(f.clone(), 8, Duration::from_millis(5));
        submit(&o, Operation::Automatic).unwrap();
        for _ in 0..20 {
            if f.events().iter().any(|e| e == "tick") {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(f.events().iter().any(|e| e == "tick"));
        submit(&o, Operation::Manual(1200)).unwrap();
        let before = f.events().iter().filter(|e| *e == "tick").count();
        thread::sleep(Duration::from_millis(20));
        assert_eq!(f.events().iter().filter(|e| *e == "tick").count(), before);
    }
    #[test]
    fn queued_manual_precedes_overdue_auto_tick() {
        let mut f = Fake::new();
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        f.gate = Some((
            started_tx,
            Arc::new(Mutex::new(release_rx)),
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        ));
        let o = Arc::new(Owner::start(f.clone(), 8, Duration::from_millis(20)));
        submit(&o, Operation::Automatic).unwrap();
        let status = {
            let o = o.clone();
            thread::spawn(move || submit(&o, Operation::Status))
        };
        assert!(started_rx.recv_timeout(Duration::from_secs(1)).is_ok());
        let manual = {
            let o = o.clone();
            thread::spawn(move || submit(&o, Operation::Manual(1200)))
        };
        thread::sleep(Duration::from_millis(40));
        release_tx.send(()).unwrap();
        status.join().unwrap().unwrap();
        manual.join().unwrap().unwrap();
        let events = f.events();
        let end_status = events.iter().position(|e| e == "end:Status").unwrap();
        let begin_manual = events
            .iter()
            .position(|e| e == "begin:Manual(1200)")
            .unwrap();
        assert!(
            !events[end_status + 1..begin_manual]
                .iter()
                .any(|e| e == "tick"),
            "Auto tick preceded queued manual: {events:?}"
        );
    }
    #[test]
    fn queued_status_ahead_of_manual_still_defers_overdue_auto_tick() {
        let mut fake = Fake::new();
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        fake.gate = Some((
            started_tx,
            Arc::new(Mutex::new(release_rx)),
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        ));
        let owner = Arc::new(Owner::start(fake.clone(), 8, Duration::from_millis(20)));
        submit(&owner, Operation::Automatic).unwrap();
        let first = {
            let owner = owner.clone();
            thread::spawn(move || submit(&owner, Operation::Status))
        };
        assert!(started_rx.recv_timeout(Duration::from_secs(1)).is_ok());
        thread::sleep(Duration::from_millis(40));
        let (status_tx, status_rx) = mpsc::sync_channel(1);
        let (manual_tx, manual_rx) = mpsc::sync_channel(1);
        owner
            .tx
            .try_send(Message::Request(Request {
                operation: Operation::Status,
                reply: status_tx,
            }))
            .unwrap();
        owner
            .tx
            .try_send(Message::Request(Request {
                operation: Operation::Manual(1200),
                reply: manual_tx,
            }))
            .unwrap();
        release_tx.send(()).unwrap();
        first.join().unwrap().unwrap();
        status_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap();
        manual_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap();
        let events = fake.events();
        let first_status_end = events.iter().position(|e| e == "end:Status").unwrap();
        let manual_begin = events
            .iter()
            .position(|e| e == "begin:Manual(1200)")
            .unwrap();
        assert!(
            !events[first_status_end + 1..manual_begin]
                .iter()
                .any(|e| e == "tick"),
            "Auto tick preceded a queued cooling override: {events:?}"
        );
    }

    #[test]
    fn disconnected_owner_does_not_leave_auto_ticking() {
        let mut fake = Fake::new();
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        fake.gate = Some((
            started_tx,
            Arc::new(Mutex::new(release_rx)),
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        ));
        let owner = Owner::start(fake.clone(), 1, Duration::from_millis(5));
        submit(&owner, Operation::Automatic).unwrap();
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        owner
            .tx
            .try_send(Message::Request(Request {
                operation: Operation::Status,
                reply: reply_tx,
            }))
            .unwrap();
        assert!(started_rx.recv_timeout(Duration::from_secs(1)).is_ok());
        let (queued_tx, queued_rx) = mpsc::sync_channel(1);
        owner
            .tx
            .try_send(Message::Request(Request {
                operation: Operation::Status,
                reply: queued_tx,
            }))
            .unwrap();
        thread::sleep(Duration::from_millis(15));
        drop(owner); // Full queue prevents the Stop message from being enqueued.
        release_tx.send(()).unwrap();
        reply_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap();
        let _ = queued_rx.recv_timeout(Duration::from_millis(30));
        thread::sleep(Duration::from_millis(15));
        assert!(
            !fake.events().iter().any(|e| e == "tick"),
            "orphaned Auto tick: {:?}",
            fake.events()
        );
    }

    #[test]
    fn lost_reply_gates_mutations_and_suppresses_ticks_until_verified_recovery() {
        let mut f = Fake::new();
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        f.gate = Some((
            started_tx,
            Arc::new(Mutex::new(release_rx)),
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        ));
        let o = Owner::start(f.clone(), 8, Duration::from_millis(3));
        let owner = Arc::new(o);
        submit(&owner, Operation::Automatic).unwrap();
        for _ in 0..30 {
            if f.events().iter().any(|e| e == "tick") {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        let caller = {
            let owner = owner.clone();
            thread::spawn(move || owner.try_submit(Operation::Rgb(true), Duration::from_millis(5)))
        };
        assert!(started_rx.recv_timeout(Duration::from_secs(1)).is_ok());
        assert_eq!(caller.join().unwrap(), Err(SubmitError::Timeout));
        assert!(f.events().iter().any(|e| e == "ack:Rgb(true)"));
        release_tx.send(()).unwrap();
        let ticks_before = f.events().iter().filter(|e| *e == "tick").count();
        thread::sleep(Duration::from_millis(20));
        assert_eq!(
            submit(&owner, Operation::Rgb(false)),
            Err(SubmitError::Uncertain)
        );
        assert_eq!(
            f.events().iter().filter(|e| *e == "tick").count(),
            ticks_before
        );
        f.fail_recovery.store(1, Ordering::SeqCst);
        assert!(matches!(
            submit(&owner, Operation::Recover),
            Err(SubmitError::Backend(_))
        ));
        assert_eq!(
            submit(&owner, Operation::Rgb(true)),
            Err(SubmitError::Uncertain)
        );
        submit(&owner, Operation::Recover).unwrap();
        assert!(submit(&owner, Operation::Rgb(true)).is_ok());
    }
}
