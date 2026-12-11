//! Owned Flydigi BS2 Pro daemon boundary.
//!
//! One operation owner serializes startup recovery, IPC hardware requests,
//! and host Auto ticks. Socket handlers never open a device themselves.
//!
//! **Wake sequence**: The device requires a `SetStandby(Off)` command followed
//! by a brief pause before it begins emitting spontaneous status reports.
//! The `wake()` method on `Session` performs this sequence and can be called
//! before `status()`. After wake, the first `status` read will return
//! `connected=true` with valid RPM/gear/supply data.

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;

use flydigi_bs2pro_linux_daemon::command::Gear;
use flydigi_bs2pro_linux_daemon::control::{self, ControllerState, Decision};
use flydigi_bs2pro_linux_daemon::operations::{Backend, Operation, Outcome, Owner, SubmitError};
use flydigi_bs2pro_linux_daemon::session::{execute_set_gear, execute_set_manual, execute_set_rgb_power, wake_and_status, StatusResponse};

const SOCKET_NAME: &str = "flydigi-bs2pro-linux.sock";
const OPERATION_TIMEOUT: Duration = Duration::from_secs(3);

fn auto_state_path() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("flydigi-bs2pro-linux").join("auto-state.json")
}

fn persist_auto(enabled: bool) {
    let path = auto_state_path();
    if let Some(parent) = path.parent() {
        if let Err(error) = fs::create_dir_all(parent) {
            eprintln!("auto state directory: {error}");
            return;
        }
    }
    if let Err(error) = fs::write(path, if enabled { &b"true"[..] } else { &b"false"[..] }) {
        eprintln!("auto state write: {error}");
    }
}

fn persisted_auto() -> bool {
    fs::read(auto_state_path()).map(|bytes| bytes == b"true").unwrap_or(false)
}

struct HardwareBackend {
    resume_auto: bool,
    controller: ControllerState,
}

fn cooling_recovery_confirmed(status: &StatusResponse, rpm: u16) -> bool {
    status.connected && status.fixed_gear && status.smart_mode == Some(false)
        && status.target_rpm == Some(rpm) && status.current_rpm.unwrap_or(0) > 0
}

fn auto_tick_connection(status: &StatusResponse) -> Result<bool, String> {
    if status.connected { Ok(true) } else { Err("device disconnected during Auto cooling tick".into()) }
}

fn rgb_cooling_confirmed(status: &StatusResponse) -> bool {
    status.connected && status.fixed_gear && status.smart_mode == Some(false)
        && status.target_rpm.unwrap_or(0) > 0 && status.current_rpm.unwrap_or(0) > 0
}

impl HardwareBackend {
    fn new(resume_auto: bool) -> Self {
        Self { resume_auto, controller: ControllerState::default() }
    }

    // This confirms the observed state, not absence of firmware transients.
    fn recover_standard(&mut self) -> Result<StatusResponse, String> {
        let before = wake_and_status();
        if !before.connected { return Err("device not connected for cooling recovery".into()); }
        let limit = before.supply_max_rpm.ok_or("supply is undecided")?;
        let rpm = limit.min(2400);
        if rpm < 500 { return Err("supply limit is below safe cooling range".into()); }
        let after = execute_set_gear(Gear::Standard, rpm)?;
        if !cooling_recovery_confirmed(&after, rpm) {
            return Err("cooling recovery not confirmed by nonzero RPM and fixed-gear readback".into());
        }
        self.controller = ControllerState::default();
        Ok(after)
    }

    fn startup_recovery_with_status(&mut self, status: StatusResponse) -> Result<bool, String> {
        if !status.connected { return Err("device not connected for startup cooling verification".into()); }
        if !rgb_cooling_confirmed(&status) { self.recover_standard()?; }
        Ok(self.resume_auto)
    }
}

impl Backend for HardwareBackend {
    fn auto_state_changed(&mut self, enabled: bool) { persist_auto(enabled); }

    fn startup_recovery(&mut self) -> Result<bool, String> {
        self.startup_recovery_with_status(wake_and_status())
    }

    fn execute(&mut self, operation: Operation) -> Result<String, String> {
        let status = match operation {
            Operation::Status => wake_and_status(),
            Operation::Gear(index, rpm) => {
                let gear = match index { 0 => Gear::Quiet, 1 => Gear::Standard,
                    2 => Gear::Strong, 3 => Gear::Overclock, _ => return Err("invalid gear".into()) };
                execute_set_gear(gear, rpm)?
            }
            Operation::Manual(rpm) => execute_set_manual(rpm)?,
            Operation::Automatic => wake_and_status(),
            Operation::Rgb(enabled) => {
                let before = wake_and_status();
                if !rgb_cooling_confirmed(&before) {
                    return Err("cooling state must be confirmed before RGB mutation".into());
                }
                let after = execute_set_rgb_power(enabled)?;
                if !rgb_cooling_confirmed(&after) {
                    return Err("RGB readback confirmed but cooling mode or target is not safe".into());
                }
                after
            }
            Operation::Recover => return Err("recovery must use the actor-owned route".into()),
        };
        serde_json::to_string(&status).map_err(|error| error.to_string())
    }

    fn recover(&mut self) -> Result<String, String> {
        let status = self.recover_standard()?;
        serde_json::to_string(&status).map_err(|error| error.to_string())
    }

    fn auto_tick(&mut self) -> Result<(), String> {
        let policy = flydigi_bs2pro_linux_daemon::curve::load_active();
        let readings = flydigi_bs2pro_linux_daemon::sensors::read_all();
        let temperature = flydigi_bs2pro_linux_daemon::sensors::primary_temperature(&readings);
        let status = wake_and_status();
        if !auto_tick_connection(&status)? { return Ok(()); }
        let status = if !rgb_cooling_confirmed(&status) {
            self.recover_standard()?
        } else { status };
        let supply = status.supply_max_rpm.unwrap_or(4000);
        if let Decision::Set(rpm) = control::decide(&mut self.controller, &policy, temperature, supply) {
            let after = execute_set_manual(rpm)?;
            if after.target_rpm != Some(rpm) || after.current_rpm.unwrap_or(0) == 0 {
                return Err("Auto cooling target not confirmed".into());
            }
        }
        Ok(())
    }
}

fn decode_operation(result: Result<Outcome, SubmitError>) -> Result<(serde_json::Value, bool), String> {
    match result {
        Ok(Outcome::Complete { value, host_auto }) => serde_json::from_str(&value)
            .map(|status| (status, host_auto)).map_err(|error| error.to_string()),
        Err(SubmitError::Backend(error)) => Err(error),
        Err(SubmitError::Timeout | SubmitError::Uncertain) =>
            Err("operation outcome unknown; cooling recovery required before another command".into()),
        Err(SubmitError::Full) => Err("hardware owner queue is full".into()),
        Err(SubmitError::Closed) => Err("hardware owner is unavailable".into()),
    }
}

fn submit_operation(owner: &Owner, operation: Operation) -> Result<(serde_json::Value, bool), String> {
    decode_operation(owner.try_submit(operation, OPERATION_TIMEOUT))
}

fn submit_status(owner: &Owner) -> Result<(serde_json::Value, bool), String> {
    let first = owner.try_submit(Operation::Status, OPERATION_TIMEOUT);
    if matches!(first, Err(SubmitError::Uncertain)) {
        // The owner has finished the uncertain operation. Only its verified
        // recovery may open the gate; never replay the earlier mutation.
        submit_operation(owner, Operation::Recover)?;
        submit_operation(owner, Operation::Status)
    } else {
        decode_operation(first)
    }
}

#[derive(Debug, Error)]
enum DaemonError {
    #[error("socket setup failed: {0}")]
    Socket(std::io::Error),
    #[error("another daemon is already listening on {0}")]
    AlreadyRunning(PathBuf),
    #[error("invalid request: {0}")]
    Json(#[from] serde_json::Error),
    #[error("device not found")]
    NoDevice,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("timed out waiting for fresh status; readback required before another command")]
    StatusTimeout,
    #[error("device is asleep; run wake() first")]
    Asleep,
    #[error("command {command:#04x} rejected with ACK {status:#04x}; readback required before another command")]
    AckRejected { command: u8, status: u8 },
    #[error("command {0:#04x} not confirmed; readback required before another command")]
    Unconfirmed(u8),
    #[error("missing ACK for {0:#04x}; readback required before another command")]
    AckTimeout(u8),
    #[error("short HID write ({actual}/{expected}); readback required before another command")]
    ShortWrite { actual: usize, expected: usize },
}

fn default_socket_in(runtime: Option<PathBuf>) -> PathBuf {
    runtime
        .unwrap_or_else(std::env::temp_dir)
        .join(SOCKET_NAME)
}

fn default_socket() -> PathBuf {
    default_socket_in(env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from))
}

fn socket_path() -> PathBuf {
    env::var_os("FLYDIGI_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(default_socket)
}

fn write_json<T: serde::Serialize>(stream: &mut UnixStream, value: &T) -> Result<(), DaemonError> {
    serde_json::to_writer(&mut *stream, value).map_err(DaemonError::Json)?;
    stream.write_all(b"\n").map_err(DaemonError::Io)?;
    stream.flush().map_err(DaemonError::Io)?;
    Ok(())
}

fn handle_connection(mut stream: UnixStream, owner: Arc<Owner>) -> Result<(), DaemonError> {
    // Keep command and subscription connections alive: the GUI sends multiple
    // newline-delimited requests over each Unix socket.
    let mut reader = BufReader::new(stream.try_clone()?);
    loop {
        let mut line = String::new();
        let len = reader.read_line(&mut line)?;
        if len == 0 {
            return Ok(());
        }
        let request: serde_json::Value = match serde_json::from_str(&line) {
        Ok(v) => v,
        Err(_) => {
            write_json(&mut stream, &serde_json::json!({
                "reply": "error",
                "message": "invalid json",
            }))?;
            continue;
        }
        };
        let request_name = request.get("request").and_then(serde_json::Value::as_str);

    match request_name {
        Some("set_automatic") => {
            match submit_operation(&owner, Operation::Automatic) {
                Ok(_) => {
                    write_json(&mut stream, &serde_json::json!({"reply":"ok","readback_confirmed":true,"smart_mode":true,"host_auto":true,"policy_source":"community-thrm-provisional"}))?;
                }
                Err(message) => write_json(&mut stream, &serde_json::json!({"reply":"error","message":message}))?,
            }
        }
        Some("set_manual") => {
            let Some(rpm) = request.get("rpm").and_then(serde_json::Value::as_u64).and_then(|value| u16::try_from(value).ok()) else {
                write_json(&mut stream, &serde_json::json!({"reply": "error", "message": "rpm must be an integer"}))?;
                return Ok(());
            };
            let result = owner.try_submit(Operation::Manual(rpm), OPERATION_TIMEOUT);
            match decode_operation(result) {
                Ok((status, _)) => write_json(&mut stream, &serde_json::json!({"reply": "ok", "readback_confirmed": true, "status": status}))?,
                Err(message) => write_json(&mut stream, &serde_json::json!({"reply": "error", "message": message}))?,
            }
        }
        Some("set_gear") => {
            let gear = match request.get("gear").and_then(serde_json::Value::as_str) {
                Some("quiet") => 0,
                Some("standard") => 1,
                Some("strong") => 2,
                Some("overclock") => 3,
                _ => {
                    write_json(&mut stream, &serde_json::json!({"reply": "error", "message": "gear must be quiet, standard, strong, or overclock"}))?;
                    return Ok(());
                }
            };
            let Some(rpm) = request.get("rpm").and_then(serde_json::Value::as_u64).and_then(|value| u16::try_from(value).ok()) else {
                write_json(&mut stream, &serde_json::json!({"reply": "error", "message": "rpm must be an integer"}))?;
                return Ok(());
            };
            let result = owner.try_submit(Operation::Gear(gear, rpm), OPERATION_TIMEOUT);
            match decode_operation(result) {
                Ok((status, _)) => write_json(&mut stream, &serde_json::json!({
                    "reply": "ok",
                    "readback_confirmed": true,
                    "status": status,
                }))?,
                Err(message) => write_json(&mut stream, &serde_json::json!({"reply": "error", "message": message}))?,
            }
        }
        Some("status") | Some("subscribe") => {
            match submit_status(&owner) {
                Ok((status, host_auto)) => {
                    let json_status = serde_json::json!({
                        "reply": status["reply"],
                        "model": status["model"],
                        "connected": status["connected"],
                        "current_rpm": status["current_rpm"],
                        "target_rpm": status["target_rpm"],
                        "smart_mode": host_auto || status["smart_mode"].as_bool().unwrap_or(false),
                        "host_auto": host_auto,
                        "fixed_gear": status["fixed_gear"].as_bool().unwrap_or(false) && !host_auto,
                        "manual": status["manual"].as_bool().unwrap_or(false) && !host_auto,
                        "manual_rpm": status["manual_rpm"],
                        "supply": status["supply"],
                        "supply_max_rpm": status["supply_max_rpm"],
                        "transport": status["transport"],
                        "lighting": status["lighting"],
                        "strip_on": status["strip_on"],
                        "revision": status["revision"],
                        "demands": status["demands"],
                    });
                    write_json(&mut stream, &json_status)?;
                }
                Err(message) => write_json(&mut stream, &serde_json::json!({"reply":"error","message":message}))?,
            }
        }
        Some("sensors") => {
            let readings = flydigi_bs2pro_linux_daemon::sensors::read_all();
            write_json(&mut stream, &serde_json::json!({
                "reply": "sensors",
                "sensors": readings
            }))?;
        }
        Some("gears") => {
            let status = match submit_status(&owner) {
                Ok((status, _)) => status,
                Err(message) => {
                    write_json(&mut stream, &serde_json::json!({"reply":"error","message":message}))?;
                    continue;
                }
            };
            let max_rpm = status["supply_max_rpm"].as_u64().unwrap_or(0) as u16;
            let gears = [
                ("quiet", [1300u16, 1700, 1900]),
                ("standard", [2100u16, 2400, 2700]),
                ("strong", [2800u16, 3000, 3300]),
                ("overclock", [3500u16, 3700, 4000]),
            ];
            let values = gears.into_iter().map(|(name, levels)| {
                serde_json::json!({
                    "name": name,
                    "rpm": levels.iter().copied().filter(|rpm| *rpm <= max_rpm).last().unwrap_or(levels[0]),
                    "levels": levels,
                    "allowed": levels.iter().any(|rpm| *rpm <= max_rpm),
                })
            }).collect::<Vec<_>>();
            write_json(&mut stream, &serde_json::json!({
                "reply": "gears",
                "gears": values
            }))?;
        }
        Some("set_lighting") => {
            let mode = request.get("lighting").and_then(|value| value.get("mode"));
            let mode_name = mode.and_then(|value| value.get("mode")).and_then(serde_json::Value::as_str);
            if mode_name == Some("effect") {
                write_json(&mut stream, &serde_json::json!({"reply":"error","message":"RGB presets are unavailable while they can alter cooling realtime state"}))?;
            } else {
                let Some(enabled) = mode_name.map(|name| name != "off") else {
                    write_json(&mut stream, &serde_json::json!({"reply":"error","message":"lighting mode must be off, static, or effect"}))?;
                    return Ok(());
                };
                match submit_operation(&owner, Operation::Rgb(enabled)) {
                    Ok((status, _)) => write_json(&mut stream, &serde_json::json!({"reply":"ok","readback_confirmed":true,"status":status}))?,
                    Err(message) => write_json(&mut stream, &serde_json::json!({"reply":"error","message":message}))?,
                }
            }
        }
        Some("set_curve_preset") => {
            let Some(preset) = request.get("preset").and_then(serde_json::Value::as_str) else {
                write_json(&mut stream, &serde_json::json!({"reply":"error","message":"preset is required"}))?;
                return Ok(());
            };
            if !matches!(preset, "quiet" | "performance" | "custom") {
                write_json(&mut stream, &serde_json::json!({"reply":"error","message":"preset must be quiet, performance, or custom"}))?;
                return Ok(());
            }
            let mut policy = if preset == "custom" {
                let Some(points) = request.get("points").cloned() else {
                    write_json(&mut stream, &serde_json::json!({"reply":"error","message":"custom preset requires points"}))?;
                    return Ok(());
                };
                let Ok(points) = serde_json::from_value(points) else {
                    write_json(&mut stream, &serde_json::json!({"reply":"error","message":"invalid curve points"}))?;
                    return Ok(());
                };
                flydigi_bs2pro_linux_daemon::curve::CurvePolicy { source: "user-custom".into(), preset: preset.into(), points, hysteresis_c: flydigi_bs2pro_linux_daemon::curve::HYSTERESIS_C }
            } else {
                flydigi_bs2pro_linux_daemon::curve::community_default(preset)
            };
            if policy.points.len() != 8 || policy.points.windows(2).any(|pair| pair[0].temp_c >= pair[1].temp_c || pair[0].rpm < 500 || pair[0].rpm > 4000) || policy.points.last().is_some_and(|point| point.rpm < 500 || point.rpm > 4000) {
                write_json(&mut stream, &serde_json::json!({"reply":"error","message":"curve must contain 8 ordered points with RPM 500..4000"}))?;
                return Ok(());
            }
            match flydigi_bs2pro_linux_daemon::curve::save(&policy) {
                Ok(()) => write_json(&mut stream, &serde_json::json!({"reply":"ok","readback_confirmed":true,"config":{"curve_policy":policy,"writable":true}}))?,
                Err(error) => write_json(&mut stream, &serde_json::json!({"reply":"error","message":error.to_string()}))?,
            }
        }
        Some("get_config") => {
            let policy = flydigi_bs2pro_linux_daemon::curve::load_active();
            write_json(&mut stream, &serde_json::json!({
                "reply": "config",
                "config": {"curve_policy": policy},
                "writable": true
            }))?;
        }
        Some("query_supply") => {
            // Pure encoded report; no device opened, no HW access.
            // Firmware may return a status report shortly; we honour
            // the documented opcode 0x07 and wait for fresh status
            // below in the executor.
            write_json(&mut stream, &serde_json::json!({
                "reply": "error",
                "message": "hardware backend is not implemented",
            }))?;
        }
        Some(_) => {
            write_json(&mut stream, &serde_json::json!({
                "reply": "error",
                "message": "unknown request",
            }))?;
        }
        None => {
            write_json(&mut stream, &serde_json::json!({
                "reply": "error",
                "message": "request field is required",
            }))?;
        }
        }
    }
}

/// Bind the daemon socket without stealing a live one. A stale socket left by
/// a crashed daemon refuses connections and is replaced; a live daemon is
/// reported instead so two instances can never split clients between sockets.
fn bind_listener(path: &Path) -> Result<UnixListener, DaemonError> {
    if path.exists() {
        match UnixStream::connect(path) {
            Ok(_) => return Err(DaemonError::AlreadyRunning(path.to_path_buf())),
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
                fs::remove_file(path)?;
            }
            Err(error) => return Err(DaemonError::Socket(error)),
        }
    }
    UnixListener::bind(path).map_err(DaemonError::Socket)
}

fn run() -> Result<(), DaemonError> {
    let path = socket_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let listener = bind_listener(Path::new(&path))?;
    // Set restrictive permissions so only the owner + group can talk.
    if let Some(p) = path.parent() {
        fs::set_permissions(p, fs::Permissions::from_mode(0o755))?;
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o660))?;
    eprintln!("flydigi-bs2pro-linux-daemon listening on {}", path.display());
    let owner = Arc::new(Owner::start(HardwareBackend::new(persisted_auto()), 16, Duration::from_secs(1)));

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let owner = owner.clone();
                std::thread::spawn(move || {
                    if let Err(error) = handle_connection(stream, owner) {
                        eprintln!("connection error: {error}");
                    }
                });
            }
            Err(error) => eprintln!("accept error: {error}"),
        }
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("flydigi-bs2pro-linux-daemon: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::{auto_tick_connection, bind_listener, cooling_recovery_confirmed, default_socket_in, handle_connection, rgb_cooling_confirmed, Backend, DaemonError, HardwareBackend, Operation, Owner};
    use flydigi_bs2pro_linux_daemon::session::StatusResponse;
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::net::Shutdown;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex};
    use std::time::Duration;

    #[derive(Clone)]
    struct FakeBackend {
        events: Arc<Mutex<Vec<Operation>>>,
        fail_status_once: Arc<AtomicBool>,
    }
    impl FakeBackend {
        fn new(events: Arc<Mutex<Vec<Operation>>>) -> Self {
            Self { events, fail_status_once: Arc::new(AtomicBool::new(false)) }
        }
    }
    impl Backend for FakeBackend {
        fn startup_recovery(&mut self) -> Result<bool, String> { Ok(false) }
        fn execute(&mut self, operation: Operation) -> Result<String, String> {
            self.events.lock().unwrap().push(operation.clone());
            if operation == Operation::Status && self.fail_status_once.swap(false, Ordering::SeqCst) {
                return Err("injected status failure".into());
            }
            Ok(serde_json::json!({
                "reply":"status", "model":"BS2 Pro", "connected":true,
                "current_rpm":2400, "target_rpm":2400, "smart_mode":false,
                "fixed_gear":true, "manual":false, "manual_rpm":null,
                "supply":"full", "supply_max_rpm":4000,
                "transport":"cable", "lighting":null, "strip_on":true,
                "revision":0, "demands":[]
            }).to_string())
        }
        fn recover(&mut self) -> Result<String, String> {
            self.events.lock().unwrap().push(Operation::Recover);
            self.execute(Operation::Status)
        }
        fn auto_tick(&mut self) -> Result<(), String> { Ok(()) }
    }
    fn ipc(owner: Arc<Owner>, request: &str) -> serde_json::Value {
        let (mut client, server) = UnixStream::pair().unwrap();
        let handler = std::thread::spawn(move || handle_connection(server, owner));
        client.write_all(request.as_bytes()).unwrap();
        client.write_all(b"\n").unwrap();
        client.shutdown(Shutdown::Write).unwrap();
        let mut response = String::new();
        BufReader::new(client).read_line(&mut response).unwrap();
        handler.join().unwrap().unwrap();
        serde_json::from_str(&response).unwrap()
    }

    #[test]
    fn status_gears_and_rgb_use_the_owner_without_changing_ipc_shapes() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let owner = Arc::new(Owner::start(FakeBackend::new(events.clone()), 8, Duration::from_secs(10)));
        let status = ipc(owner.clone(), r#"{"request":"status"}"#);
        assert_eq!(status["reply"], "status");
        assert_eq!(status["host_auto"], false);
        assert_eq!(status["current_rpm"], 2400);
        assert_eq!(status["transport"], "cable");
        let gears = ipc(owner.clone(), r#"{"request":"gears"}"#);
        assert_eq!(gears["reply"], "gears");
        assert_eq!(gears["gears"][1]["rpm"], 2700);
        let rgb = ipc(owner, r#"{"request":"set_lighting","lighting":{"mode":{"mode":"static"}}}"#);
        assert_eq!(rgb["reply"], "ok");
        assert_eq!(rgb["readback_confirmed"], true);
        assert_eq!(rgb["status"]["strip_on"], true);
        assert_eq!(*events.lock().unwrap(), [Operation::Status, Operation::Status, Operation::Rgb(true)]);
    }

    #[test]
    fn automatic_manual_and_gear_change_actor_state_in_ipc_order() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let owner = Arc::new(Owner::start(FakeBackend::new(events.clone()), 8, Duration::from_secs(10)));
        let automatic = ipc(owner.clone(), r#"{"request":"set_automatic"}"#);
        assert_eq!(automatic["reply"], "ok");
        assert_eq!(automatic["host_auto"], true);
        assert_eq!(ipc(owner.clone(), r#"{"request":"status"}"#)["host_auto"], true);
        assert_eq!(ipc(owner.clone(), r#"{"request":"set_manual","rpm":2400}"#)["reply"], "ok");
        assert_eq!(ipc(owner.clone(), r#"{"request":"subscribe"}"#)["host_auto"], false);
        assert_eq!(ipc(owner.clone(), r#"{"request":"set_gear","gear":"standard","rpm":2400}"#)["reply"], "ok");
        assert_eq!(*events.lock().unwrap(), [
            Operation::Automatic, Operation::Status, Operation::Manual(2400),
            Operation::Status, Operation::Gear(1, 2400),
        ]);
    }

    #[test]
    fn rejected_manual_and_gear_requests_do_not_reach_hardware_owner() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let owner = Arc::new(Owner::start(FakeBackend::new(events.clone()), 8, Duration::from_secs(10)));
        let invalid_manual = ipc(owner.clone(), r#"{"request":"set_manual","rpm":"fast"}"#);
        assert_eq!(invalid_manual, serde_json::json!({"reply":"error","message":"rpm must be an integer"}));
        let invalid_gear = ipc(owner, r#"{"request":"set_gear","gear":"turbo","rpm":2400}"#);
        assert_eq!(invalid_gear, serde_json::json!({"reply":"error","message":"gear must be quiet, standard, strong, or overclock"}));
        assert!(events.lock().unwrap().is_empty());
    }

    #[test]
    fn recovery_rejects_zero_rpm_or_unconfirmed_mode() {
        let mut status = StatusResponse::disconnected();
        status.connected = true;
        status.fixed_gear = true;
        status.smart_mode = Some(false);
        status.target_rpm = Some(2400);
        status.current_rpm = Some(2400);
        assert!(cooling_recovery_confirmed(&status, 2400));
        status.current_rpm = Some(0);
        assert!(!cooling_recovery_confirmed(&status, 2400));
        status.current_rpm = Some(2400);
        status.target_rpm = Some(0);
        assert!(!cooling_recovery_confirmed(&status, 2400));
        status.target_rpm = Some(2400);
        status.smart_mode = Some(true);
        assert!(!cooling_recovery_confirmed(&status, 2400));
    }

    #[test]
    fn disconnected_startup_does_not_resume_persisted_auto() {
        assert!(HardwareBackend::new(true).startup_recovery_with_status(StatusResponse::disconnected()).is_err());
        let mut safe = StatusResponse::disconnected();
        safe.connected = true;
        safe.fixed_gear = true;
        safe.smart_mode = Some(false);
        safe.target_rpm = Some(2400);
        safe.current_rpm = Some(2400);
        assert_eq!(HardwareBackend::new(true).startup_recovery_with_status(safe), Ok(true));
    }

    #[test]
    fn disconnected_auto_tick_is_a_failure_not_a_successful_noop() {
        let mut status = StatusResponse::disconnected();
        assert!(auto_tick_connection(&status).is_err());
        status.connected = true;
        assert_eq!(auto_tick_connection(&status), Ok(true));
    }

    #[test]
    fn rgb_requires_confirmed_fixed_cooling_mode_and_positive_rpm() {
        let mut status = StatusResponse::disconnected();
        status.connected = true;
        status.fixed_gear = true;
        status.smart_mode = Some(false);
        status.target_rpm = Some(2400);
        status.current_rpm = Some(2400);
        assert!(rgb_cooling_confirmed(&status));
        status.smart_mode = Some(true);
        assert!(!rgb_cooling_confirmed(&status));
        status.smart_mode = Some(false);
        status.fixed_gear = false;
        assert!(!rgb_cooling_confirmed(&status));
        status.fixed_gear = true;
        status.current_rpm = Some(0);
        assert!(!rgb_cooling_confirmed(&status));
        status.current_rpm = None;
        assert!(!rgb_cooling_confirmed(&status));
        status.current_rpm = Some(2400);
        status.target_rpm = Some(0);
        assert!(!rgb_cooling_confirmed(&status));
        status.target_rpm = None;
        assert!(!rgb_cooling_confirmed(&status));
        status.target_rpm = Some(2400);
        status.smart_mode = None;
        assert!(!rgb_cooling_confirmed(&status));
        status.smart_mode = Some(false);
        status.connected = false;
        assert!(!rgb_cooling_confirmed(&status));
    }

    #[test]
    fn status_after_uncertain_operation_uses_owner_recovery_once() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let fake = FakeBackend::new(events.clone());
        fake.fail_status_once.store(true, Ordering::SeqCst);
        let owner = Arc::new(Owner::start(fake, 8, Duration::from_secs(10)));
        let first = ipc(owner.clone(), r#"{"request":"status"}"#);
        assert_eq!(first, serde_json::json!({"reply":"error","message":"injected status failure"}));
        let recovered = ipc(owner, r#"{"request":"status"}"#);
        assert_eq!(recovered["reply"], "status");
        assert_eq!(recovered["host_auto"], false);
        assert_eq!(*events.lock().unwrap(), [Operation::Status, Operation::Recover, Operation::Status, Operation::Status]);
    }

    #[test]
    fn a_live_socket_is_never_stolen() {
        let dir = std::env::temp_dir().join(format!("flydigi-daemon-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("test directory");
        let path = dir.join("test.sock");

        let first = bind_listener(&path).expect("first bind");
        assert!(matches!(
            bind_listener(&path),
            Err(DaemonError::AlreadyRunning(reported)) if reported == path
        ));

        drop(first);
        let replacement = bind_listener(&path).expect("stale socket must be replaceable");
        drop(replacement);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn packaged_socket_lives_in_the_session_runtime_dir() {
        assert_eq!(
            default_socket_in(Some(PathBuf::from("/run/user/1000"))),
            PathBuf::from("/run/user/1000/flydigi-bs2pro-linux.sock")
        );
    }

    #[test]
    fn missing_runtime_dir_falls_back_to_a_temp_socket() {
        assert!(default_socket_in(None).ends_with("flydigi-bs2pro-linux.sock"));
    }
}
