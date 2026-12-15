use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// Bound for the worst-case sequential 21-report effect transaction plus
/// pre/post status and wake delays. The client timeout adds queue margin.
pub const RGB_EFFECT_EXECUTION_BUDGET: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    Status,
    Gear(u8, u16),
    Manual(u16),
    Automatic,
    Rgb(bool),
    RgbEffect(crate::rgb_presets::Preset),
    Standby(u8),
    Recover,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Complete { value: String, host_auto: bool },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubmitError {
    Full,
    Closed,
    Timeout,
    InsufficientTime,
    Uncertain,
    Backend(String),
}

/// How a backend execution failed. `NotSent` means the refusal happened
/// before any device mutation, so the Owner must not mark the outcome
/// uncertain or turn Host Auto off for it. `Failed` covers everything at or
/// after the first write, where the device state may have changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExecuteError {
    NotSent(String),
    Failed(String),
}

impl std::fmt::Display for ExecuteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExecuteError::NotSent(message) | ExecuteError::Failed(message) => {
                f.write_str(message)
            }
        }
    }
}

pub trait Backend: Send + 'static {
    fn startup_recovery(&mut self) -> Result<bool, String>;
    fn auto_state_changed(&mut self, _enabled: bool) {}
    fn execute(&mut self, operation: Operation) -> Result<String, ExecuteError>;
    fn recover(&mut self) -> Result<String, String>;
    fn auto_tick(&mut self) -> Result<(), String>;
}
struct Request {
    operation: Operation,
    reply: SyncSender<Result<(String, bool), SubmitError>>,
    deadline: Instant,
}

fn request_has_start_budget(operation: &Operation, now: Instant, deadline: Instant) -> bool {
    if now >= deadline {
        return false;
    }
    !matches!(operation, Operation::RgbEffect(_))
        || deadline.saturating_duration_since(now) >= RGB_EFFECT_EXECUTION_BUDGET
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
            .try_send(Message::Request(Request {
                operation,
                reply,
                deadline: Instant::now() + timeout,
            }))
            .map_err(|e| match e {
                TrySendError::Full(_) => SubmitError::Full,
                TrySendError::Disconnected(_) => SubmitError::Closed,
            })?;
        match rx.recv_timeout(timeout) {
            Ok(Ok((value, host_auto))) => Ok(Outcome::Complete { value, host_auto }),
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

/// Consecutive Auto tick failures tolerated before Auto is declared
/// failed. A single missed status window or USB hiccup must not switch
/// the cooler from Auto to Manual on its own; persistent failure still
/// fails closed at this bound.
const TICK_FAILURE_LIMIT: u32 = 5;

fn note_tick_result<B: Backend>(
    backend: &mut B,
    failures: &mut u32,
    uncertain: &mut bool,
    auto: &mut bool,
    result: Result<(), String>,
) {
    match result {
        Ok(()) => *failures = 0,
        Err(error) => {
            *failures += 1;
            eprintln!("auto-tick failed ({}/{}): {error}", *failures, TICK_FAILURE_LIMIT);
            if *failures >= TICK_FAILURE_LIMIT {
                *failures = 0;
                *uncertain = true;
                *auto = false;
                eprintln!("auto-tick: failure bound reached; disabling Auto");
                backend.auto_state_changed(false);
            }
        }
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
        Err(_) => {
            backend.auto_state_changed(false);
            (true, false)
        }
    };
    let mut next_tick = Instant::now() + period;
    let mut tick_failures = 0u32;
    let mut pending = VecDeque::new();
    loop {
        if stopping.load(Ordering::Acquire) {
            break;
        }
        if pending.is_empty() {
            // Bounded snapshot: a cooling override wins over earlier status polling.
            for _ in 0..capacity {
                match rx.recv_timeout(Duration::ZERO) {
                    Ok(message) => pending.push_back(message),
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        }
        let control_queued = pending.iter().any(|message| {
            matches!(
                message,
                Message::Request(Request {
                    operation: Operation::Manual(_)
                        | Operation::Gear(_, _)
                        | Operation::Recover
                        | Operation::Rgb(_)
                        | Operation::RgbEffect(_),
                    ..
                })
            )
        });
        if auto
            && !uncertain
            && Instant::now() >= next_tick
            && !control_queued
            && !matches!(pending.front(), Some(Message::Stop))
        {
            let tick_result = backend.auto_tick();
            note_tick_result(
                &mut backend,
                &mut tick_failures,
                &mut uncertain,
                &mut auto,
                tick_result,
            );
            next_tick = Instant::now() + period;
            continue;
        }
        // Move only status polling aside, never change the order of mutations.
        if let Some(index) = pending.iter().position(|message| {
            !matches!(
                message,
                Message::Request(Request {
                    operation: Operation::Status,
                    ..
                })
            )
        }) {
            for _ in 0..index {
                let status = pending.pop_front().expect("mutation index is in the queue");
                pending.push_back(status);
            }
        }
        let message = match pending.pop_front() {
            Some(message) => Ok(message),
            None => rx.recv_timeout(next_tick.saturating_duration_since(Instant::now())),
        };
        match message {
            Ok(Message::Stop) => break,
            Ok(Message::Request(req)) => {
                // A queued request whose caller has already timed out must not mutate later.
                let now = Instant::now();
                if now >= req.deadline {
                    continue;
                }
                // Do not start a long RGB transaction unless its caller still
                // has enough of its absolute deadline to await the bounded run.
                if !request_has_start_budget(&req.operation, now, req.deadline) {
                    let _ = req.reply.send(Err(SubmitError::InsufficientTime));
                    continue;
                }
                // Automatic is a recovery route too: a user explicitly
                // re-engaging Auto after a failure must not be rejected
                // forever by the uncertain gate. A successful execute
                // below clears uncertainty; failure reopens it.
                if uncertain
                    && req.operation != Operation::Recover
                    && req.operation != Operation::Automatic
                {
                    let _ = req.reply.send(Err(SubmitError::Uncertain));
                    continue;
                }
                if req.operation == Operation::Recover {
                    match backend.recover() {
                        Ok(value) => {
                            uncertain = false;
                            auto = false;
                            backend.auto_state_changed(false);
                            if req.reply.send(Ok((value, auto))).is_err() {
                                uncertain = true;
                            }
                        }
                        Err(error) => {
                            uncertain = true;
                            auto = false;
                            backend.auto_state_changed(false);
                            let _ = req.reply.send(Err(SubmitError::Backend(error)));
                        }
                    }
                    continue;
                }
                let op = req.operation;
                if matches!(op, Operation::Manual(_) | Operation::Gear(_, _)) {
                    auto = false;
                    backend.auto_state_changed(false);
                }
                let enabling_auto = op == Operation::Automatic;
                if enabling_auto {
                    auto = true;
                }
                match backend.execute(op) {
                    Ok(value) => {
                        if req.reply.send(Ok((value, auto))).is_err() {
                            uncertain = true;
                            auto = false;
                            backend.auto_state_changed(false);
                        } else if enabling_auto {
                            uncertain = false;
                            backend.auto_state_changed(true);
                        }
                    }
                    Err(ExecuteError::NotSent(message)) => {
                        // Refused before any device write: Host Auto and the
                        // uncertain gate stay exactly as they were.
                        let _ = req.reply.send(Err(SubmitError::Backend(message)));
                    }
                    Err(ExecuteError::Failed(error)) => {
                        uncertain = true;
                        auto = false;
                        backend.auto_state_changed(false);
                        let _ = req.reply.send(Err(SubmitError::Backend(error)));
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !uncertain && auto {
                    let tick_result = backend.auto_tick();
                    note_tick_result(
                        &mut backend,
                        &mut tick_failures,
                        &mut uncertain,
                        &mut auto,
                        tick_result,
                    );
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
        startup_failure: bool,
        fail_tick: bool,
        fail_ticks_remaining: Arc<AtomicUsize>,
        not_sent_rgb: Arc<AtomicBool>,
        tick_signal: Option<SyncSender<()>>,
    }
    impl Fake {
        fn new() -> Self {
            Self {
                events: Arc::new(Mutex::new(vec![])),
                gate: None,
                fail_recovery: Arc::new(AtomicUsize::new(0)),
                startup_auto: false,
                startup_failure: false,
                fail_tick: false,
                fail_ticks_remaining: Arc::new(AtomicUsize::new(0)),
                not_sent_rgb: Arc::new(AtomicBool::new(false)),
                tick_signal: None,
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
            if self.startup_failure {
                return Err("startup readback failed".into());
            }
            Ok(self.startup_auto)
        }
        fn auto_state_changed(&mut self, enabled: bool) {
            self.push(format!("persist:{enabled}"));
        }
        fn execute(&mut self, op: Operation) -> Result<String, ExecuteError> {
            let name = format!("{op:?}");
            if matches!(op, Operation::Rgb(_) | Operation::RgbEffect(_))
                && self.not_sent_rgb.load(Ordering::SeqCst)
            {
                return Err(ExecuteError::NotSent(
                    "cooling state must be confirmed before RGB mutation".into(),
                ));
            }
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
            if let Some(signal) = &self.tick_signal {
                let _ = signal.try_send(());
            }
            let transient = self
                .fail_ticks_remaining
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                    if n > 0 {
                        Some(n - 1)
                    } else {
                        None
                    }
                })
                .is_ok();
            if self.fail_tick || transient {
                Err("device disconnected during Auto tick".into())
            } else {
                Ok(())
            }
        }
    }
    fn submit(o: &Owner, op: Operation) -> Result<Outcome, SubmitError> {
        o.try_submit(op, Duration::from_secs(1))
    }
    #[test]
    fn effect_request_start_budget_rejects_queue_delay_without_sleeping() {
        let preset = crate::rgb_presets::Preset {
            effect: crate::rgb_presets::Effect::Rainbow,
            brightness: 50,
            speed: 500,
            led_count: 6,
            colors: vec![],
        };
        let operation = Operation::RgbEffect(preset);
        let start = Instant::now();
        assert!(request_has_start_budget(&operation, start, start + RGB_EFFECT_EXECUTION_BUDGET));
        assert!(!request_has_start_budget(&operation, start, start + RGB_EFFECT_EXECUTION_BUDGET - Duration::from_millis(1)));
        assert!(!request_has_start_budget(&operation, start, start));
    }

    #[test]
    fn owner_rejects_effect_with_insufficient_remaining_deadline_without_execution() {
        let fake = Fake::new();
        let events = fake.events.clone();
        let owner = Owner::start(fake, 4, Duration::from_secs(10));
        let (reply, result) = mpsc::sync_channel(1);
        let operation = Operation::RgbEffect(crate::rgb_presets::Preset {
            effect: crate::rgb_presets::Effect::Rainbow,
            brightness: 50,
            speed: 500,
            led_count: 6,
            colors: vec![],
        });
        owner.tx.try_send(Message::Request(Request {
            operation,
            reply,
            deadline: Instant::now() + Duration::from_secs(7),
        })).unwrap();
        assert_eq!(result.recv_timeout(Duration::from_secs(1)).unwrap(), Err(SubmitError::InsufficientTime));
        assert_eq!(events.lock().unwrap().as_slice(), ["startup"]);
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
    fn queued_rgb_effect_precedes_overdue_auto_tick() {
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
        let effect = {
            let o = o.clone();
            thread::spawn(move || {
                o.try_submit(
                    Operation::RgbEffect(crate::rgb_presets::Preset {
                        effect: crate::rgb_presets::Effect::Rainbow,
                        brightness: 50,
                        speed: 500,
                        led_count: 6,
                        colors: vec![],
                    }),
                    Duration::from_secs(10),
                )
            })
        };
        thread::sleep(Duration::from_millis(40));
        release_tx.send(()).unwrap();
        status.join().unwrap().unwrap();
        effect.join().unwrap().unwrap();
        let events = f.events();
        let end_status = events.iter().position(|e| e == "end:Status").unwrap();
        let begin_effect = events
            .iter()
            .position(|e| e.contains("begin:RgbEffect"))
            .unwrap();
        assert!(
            !events[end_status + 1..begin_effect]
                .iter()
                .any(|e| e == "tick"),
            "Auto tick preceded queued RGB effect: {events:?}"
        );
    }
    #[test]
    fn failed_startup_recovery_persists_auto_disabled() {
        let mut fake = Fake::new();
        fake.startup_failure = true;
        let log = fake.clone();
        let owner = Owner::start(fake, 1, Duration::from_secs(10));
        assert_eq!(
            owner.try_submit(Operation::Status, Duration::from_secs(1)),
            Err(SubmitError::Uncertain)
        );
        assert_eq!(log.events(), vec!["startup", "persist:false"]);
    }

    #[test]
    fn failed_auto_tick_disables_and_persists_auto_before_next_request() {
        let mut fake = Fake::new();
        fake.fail_tick = true;
        let log = fake.clone();
        let owner = Owner::start(fake, 8, Duration::from_millis(5));
        submit(&owner, Operation::Automatic).unwrap();
        // Persistent tick failure eventually disables Auto (after the
        // consecutive-failure threshold), never at the first failed tick.
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline
            && !log.events().iter().any(|event| event == "persist:false")
        {
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            submit(&owner, Operation::Status),
            Err(SubmitError::Uncertain)
        );
        let events = log.events();
        let tick = events.iter().position(|event| event == "tick").unwrap();
        let disabled = events
            .iter()
            .rposition(|event| event == "persist:false")
            .unwrap();
        assert!(
            tick < disabled,
            "Auto was not persisted disabled after a failed tick: {events:?}"
        );
    }

    #[test]
    fn transient_tick_failures_do_not_disable_auto() {
        let mut fake = Fake::new();
        fake.fail_ticks_remaining.store(2, Ordering::SeqCst);
        let log = fake.clone();
        let owner = Owner::start(fake, 8, Duration::from_millis(5));
        submit(&owner, Operation::Automatic).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline
            && log.events().iter().filter(|e| *e == "tick").count() < 6
        {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(
            log.events().iter().filter(|e| *e == "tick").count() >= 6,
            "ticks stopped after transient failures: {:?}",
            log.events()
        );
        assert!(
            !log.events().iter().any(|e| e == "persist:false"),
            "transient tick failures must not persist auto=false: {:?}",
            log.events()
        );
        let outcome = submit(&owner, Operation::Status).unwrap();
        assert!(
            matches!(outcome, Outcome::Complete { host_auto: true, .. }),
            "Host Auto must survive transient tick failures: {outcome:?}"
        );
    }

    #[test]
    fn automatic_request_recovers_from_startup_uncertainty() {
        // A user clicking AUTO while the owner is uncertain (e.g. after a
        // failed tick) must recover instead of being rejected forever:
        // the pill flickering back to Manual was this gate.
        let mut f = Fake::new();
        f.startup_failure = true;
        let o = Owner::start(f.clone(), 8, Duration::from_secs(10));
        let outcome = submit(&o, Operation::Automatic).unwrap();
        assert!(
            matches!(outcome, Outcome::Complete { host_auto: true, .. }),
            "Automatic must recover from uncertainty: {outcome:?}"
        );
        assert!(submit(&o, Operation::Status).is_ok());
        assert!(f.events().iter().any(|e| e == "persist:true"));
    }

    #[test]
    fn owner_persists_auto_in_the_same_order_as_mutations() {
        let fake = Fake::new();
        let owner = Owner::start(fake.clone(), 8, Duration::from_secs(10));
        submit(&owner, Operation::Automatic).unwrap();
        submit(&owner, Operation::Manual(1200)).unwrap();
        let events = fake.events();
        let auto_done = events.iter().position(|e| e == "end:Automatic").unwrap();
        let persisted_auto = events.iter().position(|e| e == "persist:true").unwrap();
        let manual_started = events
            .iter()
            .position(|e| e == "begin:Manual(1200)")
            .unwrap();
        let persisted_off = events.iter().position(|e| e == "persist:false").unwrap();
        assert!(
            auto_done < persisted_auto
                && persisted_auto < persisted_off
                && persisted_off < manual_started,
            "persist order: {events:?}"
        );
    }

    #[test]
    fn prioritizing_control_never_reorders_older_mutations() {
        let mut fake = Fake::new();
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        fake.gate = Some((
            started_tx,
            Arc::new(Mutex::new(release_rx)),
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        ));
        let owner = Arc::new(Owner::start(fake.clone(), 8, Duration::from_secs(10)));
        let first = {
            let owner = owner.clone();
            thread::spawn(move || submit(&owner, Operation::Status))
        };
        assert!(started_rx.recv_timeout(Duration::from_secs(1)).is_ok());
        let (auto_tx, auto_rx) = mpsc::sync_channel(1);
        let (manual_tx, manual_rx) = mpsc::sync_channel(1);
        for (operation, reply) in [
            (Operation::Automatic, auto_tx),
            (Operation::Manual(1200), manual_tx),
        ] {
            owner
                .tx
                .try_send(Message::Request(Request {
                    operation,
                    reply,
                    deadline: Instant::now() + Duration::from_secs(1),
                }))
                .unwrap();
        }
        release_tx.send(()).unwrap();
        first.join().unwrap().unwrap();
        auto_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap();
        manual_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap();
        let events = fake.events();
        let automatic = events.iter().position(|e| e == "begin:Automatic").unwrap();
        let manual = events
            .iter()
            .position(|e| e == "begin:Manual(1200)")
            .unwrap();
        assert!(
            automatic < manual,
            "later manual ran before older automatic: {events:?}"
        );
        assert!(matches!(
            submit(&owner, Operation::Status),
            Ok(Outcome::Complete {
                host_auto: false,
                ..
            })
        ));
    }

    #[test]
    fn queued_manual_preempts_status_even_when_auto_tick_is_not_due() {
        let mut fake = Fake::new();
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        fake.gate = Some((
            started_tx,
            Arc::new(Mutex::new(release_rx)),
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        ));
        let owner = Arc::new(Owner::start(fake.clone(), 8, Duration::from_secs(10)));
        let first = {
            let owner = owner.clone();
            thread::spawn(move || submit(&owner, Operation::Status))
        };
        assert!(started_rx.recv_timeout(Duration::from_secs(1)).is_ok());
        let (status_tx, status_rx) = mpsc::sync_channel(1);
        let (manual_tx, manual_rx) = mpsc::sync_channel(1);
        for (operation, reply) in [
            (Operation::Status, status_tx),
            (Operation::Manual(1200), manual_tx),
        ] {
            owner
                .tx
                .try_send(Message::Request(Request {
                    operation,
                    reply,
                    deadline: Instant::now() + Duration::from_secs(1),
                }))
                .unwrap();
        }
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
        let manual = events
            .iter()
            .position(|e| e == "begin:Manual(1200)")
            .unwrap();
        let second_status = events.iter().rposition(|e| e == "begin:Status").unwrap();
        assert!(
            manual < second_status,
            "control queued behind polling: {events:?}"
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
                deadline: Instant::now() + Duration::from_secs(1),
            }))
            .unwrap();
        owner
            .tx
            .try_send(Message::Request(Request {
                operation: Operation::Manual(1200),
                reply: manual_tx,
                deadline: Instant::now() + Duration::from_secs(1),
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
        let second_status = events
            .iter()
            .enumerate()
            .find(|(index, event)| *index > first_status_end && *event == "begin:Status")
            .map(|(index, _)| index)
            .unwrap();
        assert!(
            manual_begin < second_status,
            "cooling override waited behind queued status: {events:?}"
        );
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
                deadline: Instant::now() + Duration::from_secs(1),
            }))
            .unwrap();
        assert!(started_rx.recv_timeout(Duration::from_secs(1)).is_ok());
        let (queued_tx, queued_rx) = mpsc::sync_channel(1);
        owner
            .tx
            .try_send(Message::Request(Request {
                operation: Operation::Status,
                reply: queued_tx,
                deadline: Instant::now() + Duration::from_secs(1),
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
    fn expired_queued_rgb_is_never_executed_or_replayed() {
        let mut fake = Fake::new();
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        fake.gate = Some((
            started_tx,
            Arc::new(Mutex::new(release_rx)),
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        ));
        let owner = Arc::new(Owner::start(fake.clone(), 8, Duration::from_secs(10)));
        let status = {
            let owner = owner.clone();
            thread::spawn(move || submit(&owner, Operation::Status))
        };
        assert!(started_rx.recv_timeout(Duration::from_secs(1)).is_ok());
        assert_eq!(
            owner.try_submit(Operation::Rgb(false), Duration::from_millis(5)),
            Err(SubmitError::Timeout)
        );
        release_tx.send(()).unwrap();
        status.join().unwrap().unwrap();
        submit(&owner, Operation::Status).unwrap();
        assert!(!fake
            .events()
            .iter()
            .any(|event| event == "begin:Rgb(false)"));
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
    #[test]
    fn not_sent_rgb_rejection_keeps_auto_and_allows_later_operations() {
        let mut f = Fake::new();
        f.not_sent_rgb = Arc::new(AtomicBool::new(true));
        let o = Owner::start(f.clone(), 8, Duration::from_secs(10));
        submit(&o, Operation::Automatic).unwrap();
        assert_eq!(
            submit(&o, Operation::Rgb(true)),
            Err(SubmitError::Backend(
                "cooling state must be confirmed before RGB mutation".into()
            ))
        );
        let outcome = submit(&o, Operation::Status).unwrap();
        assert!(
            matches!(outcome, Outcome::Complete { host_auto: true, .. }),
            "Host Auto must survive a pre-write RGB rejection: {outcome:?}"
        );
        assert!(
            !f.events().iter().any(|e| e == "persist:false"),
            "rejection must not persist auto=false: {:?}",
            f.events()
        );
    }
}
