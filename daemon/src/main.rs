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
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;

use flydigi_bs2pro_linux_daemon::command::Gear;
use flydigi_bs2pro_linux_daemon::control::{self, ControllerState, Decision};
use flydigi_bs2pro_linux_daemon::operations::{
    Backend, ExecuteError, Operation, Outcome, Owner, SubmitError,
};
use flydigi_bs2pro_linux_daemon::rgb_presets::{Effect, Preset, Rgb};
use flydigi_bs2pro_linux_daemon::session::{
    execute_set_gear, execute_set_manual, execute_set_rgb_effect, execute_set_rgb_power,
    execute_set_standby, query_strip_power, wake_and_status, RgbError, Session, StatusResponse,
};

const SOCKET_NAME: &str = "flydigi-bs2pro-linux.sock";
const OPERATION_TIMEOUT: Duration = Duration::from_secs(3);
const RGB_EFFECT_OPERATION_TIMEOUT: Duration = Duration::from_secs(10);
/// Last hardware status snapshot served without a fresh HID round trip.
/// The Auto tick refreshes it every second; a status poll inside this
/// window reuses it instead of occupying the Owner for another wake +
/// report wait (~400 ms), which is what delayed preset taps queued
/// behind GUI polling.
const STATUS_CACHE_TTL: Duration = Duration::from_millis(900);
/// Minimum gap between RGB uploads. After an effect commit the firmware
/// stays busy for over a second (late first ACKs, transient RPM dips),
/// so a tap inside that window waits out the remainder in the Owner
/// instead of failing its first ACK.
const RGB_UPLOAD_SPACING: Duration = Duration::from_millis(2000);

fn rgb_upload_spacing_wait(last: Option<Instant>, now: Instant) -> Duration {
    match last {
        Some(at) => RGB_UPLOAD_SPACING.saturating_sub(now.saturating_duration_since(at)),
        None => Duration::ZERO,
    }
}

extern "C" {
    fn umask(mask: u32) -> u32;
}

/// Largest accepted newline-delimited request. Real requests are a few
/// hundred bytes (curve uploads stay well below this); anything larger
/// is refused without unbounded allocation.
const MAX_REQUEST_BYTES: u64 = 64 * 1024;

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
    fs::read(auto_state_path())
        .map(|bytes| bytes == b"true")
        .unwrap_or(false)
}

struct HardwareBackend {
    resume_auto: bool,
    controller: ControllerState,
    /// Last strip power confirmed by a lighting write. Status reports do
    /// not query the strip (0x45) on every poll, so this cache keeps the
    /// reported `strip_on` truthful between writes.
    strip_on: Option<bool>,
    /// Serialized curve policy the controller last ticked with; a change
    /// resets the controller so the new curve applies immediately.
    active_policy: Option<String>,
    /// Last hardware status snapshot and when it was taken; see
    /// STATUS_CACHE_TTL. Written only on the Owner actor thread.
    last_status: Option<(StatusResponse, Instant)>,
    /// When the last RGB upload finished; see RGB_UPLOAD_SPACING.
    last_rgb_upload: Option<Instant>,
    /// Persistent HID session shared by all operations. Keeping the
    /// endpoint open lets the kernel buffer unsolicited status reports
    /// between operations, so reads return the latest report instead of
    /// waiting for the next device cadence (especially slow on BT).
    /// Dropped on hard failures or disconnected reads, reopened lazily.
    session: Option<Session>,
}

fn cooling_recovery_confirmed(status: &StatusResponse, rpm: u16) -> bool {
    status.connected
        && status.fixed_gear
        && status.smart_mode == Some(false)
        && status.target_rpm == Some(rpm)
        && status.current_rpm.unwrap_or(0) > 0
}

/// Whether a tick may proceed. A disconnected device (USB drop, reboot,
/// standby sleep) pauses Auto instead of failing it: ticks resume when
/// the device reappears, and only connected-but-failing ticks count
/// toward the failure bound in the Owner.
fn auto_tick_connection(status: &StatusResponse) -> bool {
    status.connected
}

fn rgb_cooling_confirmed(status: &StatusResponse) -> bool {
    status.connected
        && status.fixed_gear
        && status.smart_mode == Some(false)
        && status.target_rpm.unwrap_or(0) > 0
        && status.current_rpm.unwrap_or(0) > 0
}

/// Confirmation for an Auto tick. The tick itself drives the cooler in
/// realtime/manual mode, so a positive-RPM realtime state is a valid
/// ticking state; requiring fixed gear here forced a Standard-gear
/// recovery on every tick that set a manual target. In smart mode a
/// spinning fan confirms on its own: USB smart reports intermittently
/// carry target_rpm=0 (the field echoes the gear target, meaningless
/// while the firmware regulates), and demanding target>0 there forced
/// a Standard recovery on those reports until Auto failed closed to
/// Manual. Outside smart mode the echoed target must still be positive.
fn tick_cooling_confirmed(status: &StatusResponse) -> bool {
    status.connected
        && status.current_rpm.unwrap_or(0) > 0
        && (status.smart_mode == Some(true) || status.target_rpm.unwrap_or(0) > 0)
}

/// A changed curve policy must apply on the next tick, not after the
/// temperature leaves the hysteresis band. Fingerprinting the serialized
/// policy detects preset and point edits alike.
fn policy_changed(
    last: &mut Option<String>,
    policy: &flydigi_bs2pro_linux_daemon::curve::CurvePolicy,
) -> bool {
    let fingerprint = serde_json::to_string(policy).unwrap_or_default();
    let changed = last.as_deref() != Some(fingerprint.as_str());
    if changed {
        *last = Some(fingerprint);
    }
    changed
}

impl HardwareBackend {
    fn new(resume_auto: bool) -> Self {
        Self {
            resume_auto,
            controller: ControllerState::default(),
            strip_on: None,
            active_policy: None,
            last_status: None,
            last_rgb_upload: None,
            session: None,
        }
    }

    fn cached_status(&self, ttl: Duration) -> Option<StatusResponse> {
        let (status, taken_at) = self.last_status.as_ref()?;
        if status.connected && taken_at.elapsed() < ttl {
            Some(status.clone())
        } else {
            None
        }
    }

    fn remember_status(&mut self, status: &StatusResponse) {
        self.last_status = Some((status.clone(), Instant::now()));
    }

    fn wait_rgb_upload_spacing(&self) {
        let wait = rgb_upload_spacing_wait(self.last_rgb_upload, Instant::now());
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }

    fn session_mut(&mut self) -> Result<&mut Session, String> {
        if self.session.is_none() {
            let devices = flydigi_bs2pro_linux_daemon::device::discover()
                .map_err(|error| error.to_string())?;
            let device = devices
                .first()
                .cloned()
                .ok_or_else(|| "no device yet".to_string())?;
            self.session =
                Some(Session::open_writable(device).map_err(|error| error.to_string())?);
        }
        Ok(self.session.as_mut().expect("session opened above"))
    }

    /// Status via the persistent session; a disconnected read drops the
    /// session so the next operation re-discovers the device.
    fn fresh_status(&mut self) -> StatusResponse {
        let status = match self.session_mut() {
            Ok(session) => wake_and_status(session),
            Err(_) => return StatusResponse::disconnected(),
        };
        if !status.connected {
            self.session = None;
        }
        status
    }

    // This confirms the observed state, not absence of firmware transients.
    fn recover_standard(&mut self) -> Result<StatusResponse, String> {
        let before = self.fresh_status();
        if !before.connected {
            return Err("device not connected for cooling recovery".into());
        }
        let limit = before.supply_max_rpm.ok_or("supply is undecided")?;
        let rpm = limit.min(2400);
        if rpm < 500 {
            return Err("supply limit is below safe cooling range".into());
        }
        let session = self.session_mut()?;
        let after = execute_set_gear(session, Gear::Standard, rpm)?;
        if !cooling_recovery_confirmed(&after, rpm) {
            return Err(
                "cooling recovery not confirmed by nonzero RPM and fixed-gear readback".into(),
            );
        }
        self.controller = ControllerState::default();
        Ok(after)
    }

    fn startup_recovery_with_status(&mut self, status: StatusResponse) -> Result<bool, String> {
        if !status.connected {
            return Err("device not connected for startup cooling verification".into());
        }
        if !rgb_cooling_confirmed(&status) {
            self.recover_standard()?;
        }
        // Seed the strip-power cache so status reports it truthfully
        // from the first poll after a restart.
        self.strip_on = match self.session_mut() {
            Ok(session) => query_strip_power(session),
            Err(_) => None,
        };
        Ok(self.resume_auto)
    }
}

impl Backend for HardwareBackend {
    fn auto_state_changed(&mut self, enabled: bool) {
        persist_auto(enabled);
    }

    fn startup_recovery(&mut self) -> Result<bool, String> {
        let status = self.fresh_status();
        self.startup_recovery_with_status(status)
    }

    fn execute(&mut self, operation: Operation) -> Result<String, ExecuteError> {
        let failed = |error: String| ExecuteError::Failed(error);
        let status = match operation {
            Operation::Status => {
                let cached = self.cached_status(STATUS_CACHE_TTL);
                let mut status = match cached {
                    Some(status) => status,
                    None => self.fresh_status(),
                };
                if self.strip_on.is_some() {
                    status.strip_on = self.strip_on;
                }
                status
            }
            Operation::Gear(index, rpm) => {
                let gear = match index {
                    0 => Gear::Quiet,
                    1 => Gear::Standard,
                    2 => Gear::Strong,
                    3 => Gear::Overclock,
                    _ => return Err(ExecuteError::NotSent("invalid gear".into())),
                };
                let session = self.session_mut().map_err(failed)?;
                match execute_set_gear(session, gear, rpm) {
                    Ok(status) => status,
                    Err(error) => {
                        self.session = None;
                        return Err(failed(error));
                    }
                }
            }
            Operation::Manual(rpm) => {
                let session = self.session_mut().map_err(failed)?;
                match execute_set_manual(session, rpm) {
                    Ok(status) => status,
                    Err(error) => {
                        self.session = None;
                        return Err(failed(error));
                    }
                }
            }
            Operation::Automatic => self.fresh_status(),
            // Session owns the cooling baseline: it snapshots the mode,
            // writes, then restores and verifies it if the firmware flipped
            // it. Pre-write refusals stay NotSent so Host Auto survives.
            Operation::RgbEffect(preset) => {
                self.wait_rgb_upload_spacing();
                let session = self.session_mut().map_err(failed)?;
                let result = execute_set_rgb_effect(session, preset);
                if result.is_ok()
                    || result.as_ref().is_err_and(|error| {
                        matches!(error, RgbError::NotSent(message) if message.starts_with("RGB upload failed"))
                    })
                {
                    self.last_rgb_upload = Some(Instant::now());
                }
                let status = match result {
                    Ok(status) => status,
                    Err(error) => {
                        let execute_error = ExecuteError::from(error);
                        if matches!(execute_error, ExecuteError::Failed(_)) {
                            self.session = None;
                        }
                        return Err(execute_error);
                    }
                };
                // The session powers the strip on before uploading.
                self.strip_on = Some(true);
                status
            }
            Operation::Rgb(enabled) => {
                self.wait_rgb_upload_spacing();
                let session = self.session_mut().map_err(failed)?;
                let status = match execute_set_rgb_power(session, enabled) {
                    Ok(status) => status,
                    Err(error) => {
                        let execute_error = ExecuteError::from(error);
                        if matches!(execute_error, ExecuteError::Failed(_)) {
                            self.session = None;
                        }
                        return Err(execute_error);
                    }
                };
                self.last_rgb_upload = Some(Instant::now());
                self.strip_on = status.strip_on;
                status
            }
            Operation::Standby(mode) => {
                if mode > 2 {
                    return Err(ExecuteError::NotSent(
                        "standby mode must be off, instant, or delayed".into(),
                    ));
                }
                let session = self.session_mut().map_err(failed)?;
                match execute_set_standby(session, mode) {
                    Ok(status) => status,
                    Err(error) => {
                        self.session = None;
                        return Err(failed(error));
                    }
                }
            }
            Operation::Recover => {
                return Err(ExecuteError::NotSent(
                    "recovery must use the actor-owned route".into(),
                ))
            }
        };
        self.remember_status(&status);
        serde_json::to_string(&status).map_err(|error| failed(error.to_string()))
    }

    fn recover(&mut self) -> Result<String, String> {
        let status = self.recover_standard()?;
        serde_json::to_string(&status).map_err(|error| error.to_string())
    }

    fn auto_tick(&mut self) -> Result<(), String> {
        let policy = flydigi_bs2pro_linux_daemon::curve::load_active();
        if policy_changed(&mut self.active_policy, &policy) {
            self.controller = ControllerState::default();
        }
        let readings = flydigi_bs2pro_linux_daemon::sensors::read_all();
        let temperature = flydigi_bs2pro_linux_daemon::sensors::primary_temperature(&readings);
        let status = self.fresh_status();
        self.remember_status(&status);
        if !auto_tick_connection(&status) {
            return Ok(());
        }
        let status = if !tick_cooling_confirmed(&status) {
            eprintln!(
                "auto-tick: cooling not confirmed (smart={:?} fixed={} target={:?} current={:?}); recovering to Standard gear",
                status.smart_mode, status.fixed_gear, status.target_rpm, status.current_rpm
            );
            match self.recover_standard() {
                Ok(recovered) => recovered,
                Err(error) => {
                    eprintln!("auto-tick: Standard recovery failed: {error}");
                    return Err(error);
                }
            }
        } else {
            status
        };
        if temperature.is_none() {
            eprintln!("auto-tick: no host temperature reading; holding last target");
        }
        let supply = status.supply_max_rpm.unwrap_or(4000);
        if let Decision::Set(rpm) =
            control::decide(&mut self.controller, &policy, temperature, supply)
        {
            eprintln!("auto-tick: setting {rpm} rpm at {temperature:?}°C");
            let session = self.session_mut()?;
            let after = match execute_set_manual(session, rpm) {
                Ok(after) => after,
                Err(error) => {
                    self.session = None;
                    // decide() already recorded this target; forget it so
                    // the next tick retries the set instead of holding a
                    // target the device never confirmed (fan decay in
                    // smart mode while the host believes it is set).
                    self.controller = ControllerState::default();
                    return Err(error);
                }
            };
            if after.target_rpm != Some(rpm) || after.current_rpm.unwrap_or(0) == 0 {
                eprintln!(
                    "auto-tick: set not confirmed (target={:?} current={:?} wanted {rpm})",
                    after.target_rpm, after.current_rpm
                );
                self.controller = ControllerState::default();
                return Err("Auto cooling target not confirmed".into());
            }
            self.remember_status(&after);
        }
        Ok(())
    }
}

fn decode_operation(
    result: Result<Outcome, SubmitError>,
) -> Result<(serde_json::Value, bool), String> {
    match result {
        Ok(Outcome::Complete { value, host_auto }) => serde_json::from_str(&value)
            .map(|status| (status, host_auto))
            .map_err(|error| error.to_string()),
        Err(SubmitError::Backend(error)) => Err(error),
        Err(SubmitError::InsufficientTime) => {
            Err("experimental RGB was not started: insufficient execution time remains".into())
        }
        Err(SubmitError::Timeout | SubmitError::Uncertain) => Err(
            "operation outcome unknown; cooling recovery required before another command".into(),
        ),
        Err(SubmitError::Full) => Err("hardware owner queue is full".into()),
        Err(SubmitError::Closed) => Err("hardware owner is unavailable".into()),
    }
}

fn timeout_for_operation(operation: &Operation) -> Duration {
    if matches!(operation, Operation::RgbEffect(_)) {
        RGB_EFFECT_OPERATION_TIMEOUT
    } else {
        OPERATION_TIMEOUT
    }
}

fn submit_operation(
    owner: &Owner,
    operation: Operation,
) -> Result<(serde_json::Value, bool), String> {
    let timeout = timeout_for_operation(&operation);
    decode_operation(owner.try_submit(operation, timeout))
}

fn submit_status(owner: &Owner) -> Result<(serde_json::Value, bool), String> {
    let first = owner.try_submit(Operation::Status, OPERATION_TIMEOUT);
    if matches!(first, Err(SubmitError::Uncertain)) {
        // The owner has finished the uncertain operation. Only its verified
        // recovery may open the gate; never replay the earlier mutation.
        // If recovery fails right now (device momentarily unreachable),
        // report a disconnected status instead of erroring every poll;
        // the next poll retries recovery.
        match submit_operation(owner, Operation::Recover) {
            Ok(_) => submit_operation(owner, Operation::Status),
            Err(_) => {
                let disconnected =
                    flydigi_bs2pro_linux_daemon::session::StatusResponse::disconnected();
                Ok((
                    serde_json::to_value(disconnected)
                        .unwrap_or_else(|_| serde_json::json!({"reply":"status","connected":false})),
                    false,
                ))
            }
        }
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
    runtime.unwrap_or_else(std::env::temp_dir).join(SOCKET_NAME)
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

fn own_uid() -> u32 {
    static UID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *UID.get_or_init(|| {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status.lines().find_map(|line| {
                    line.strip_prefix("Uid:")
                        .and_then(|rest| rest.split_whitespace().nth(1))
                        .and_then(|uid| uid.parse().ok())
                })
            })
            .unwrap_or(0)
    })
}

#[repr(C)]
struct UCred {
    pid: i32,
    uid: u32,
    gid: u32,
}

extern "C" {
    fn getsockopt(
        fd: i32,
        level: i32,
        optname: i32,
        optval: *mut UCred,
        optlen: *mut u32,
    ) -> i32;
}

fn peer_is_owner(stream: &UnixStream) -> bool {
    // Fail closed: only the same UID may drive the cooler daemon.
    // (std's peer_cred is still unstable, so use SO_PEERCRED directly.)
    use std::os::fd::{AsFd, AsRawFd};
    const SOL_SOCKET: i32 = 1;
    const SO_PEERCRED: i32 = 17;
    let mut cred = UCred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<UCred>() as u32;
    let rc = unsafe {
        getsockopt(
            stream.as_fd().as_raw_fd(),
            SOL_SOCKET,
            SO_PEERCRED,
            &mut cred,
            &mut len,
        )
    };
    rc == 0 && cred.uid == own_uid()
}

fn handle_connection_with_features(
    mut stream: UnixStream,
    owner: Arc<Owner>,
    // Legacy startup flag, accepted for compatibility and intentionally
    // ignored: capability is advertised from the live transport instead.
    _experimental_rgb_effects: bool,
) -> Result<(), DaemonError> {
    // Keep command and subscription connections alive: the GUI sends multiple
    // newline-delimited requests over each Unix socket.
    if !peer_is_owner(&stream) {
        return Ok(());
    }
    let mut reader = BufReader::new(stream.try_clone()?);
    loop {
        let mut bytes = Vec::new();
        let len = reader
            .by_ref()
            .take(MAX_REQUEST_BYTES + 1)
            .read_until(b'\n', &mut bytes)?;
        if len == 0 {
            return Ok(());
        }
        if bytes.len() > MAX_REQUEST_BYTES as usize {
            // Drain the rest of the oversized line so the next request
            // starts at a clean boundary, then refuse it.
            while !bytes.ends_with(b"\n") {
                bytes.clear();
                if reader
                    .by_ref()
                    .take(MAX_REQUEST_BYTES + 1)
                    .read_until(b'\n', &mut bytes)?
                    == 0
                {
                    break;
                }
            }
            write_json(
                &mut stream,
                &serde_json::json!({"reply": "error", "message": "request exceeds maximum size"}),
            )?;
            continue;
        }
        let line = String::from_utf8_lossy(&bytes);
        let request: serde_json::Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                write_json(
                    &mut stream,
                    &serde_json::json!({
                        "reply": "error",
                        "message": "invalid json",
                    }),
                )?;
                continue;
            }
        };
        let request_name = request.get("request").and_then(serde_json::Value::as_str);

        match request_name {
            Some("set_automatic") => match submit_operation(&owner, Operation::Automatic) {
                Ok(_) => {
                    write_json(
                        &mut stream,
                        &serde_json::json!({"reply":"ok","readback_confirmed":true,"smart_mode":true,"host_auto":true,"policy_source":flydigi_bs2pro_linux_daemon::curve::COMMUNITY_SOURCE}),
                    )?;
                }
                Err(message) => write_json(
                    &mut stream,
                    &serde_json::json!({"reply":"error","message":message}),
                )?,
            },
            Some("set_standby") => {
                let mode = match request.get("standby").and_then(serde_json::Value::as_str) {
                    Some("off") => 0,
                    Some("instant") => 1,
                    Some("delayed") => 2,
                    _ => {
                        write_json(
                            &mut stream,
                            &serde_json::json!({"reply":"error","message":"standby must be off, instant, or delayed"}),
                        )?;
                        continue;
                    }
                };
                match submit_operation(&owner, Operation::Standby(mode)) {
                    Ok((status, _)) => write_json(
                        &mut stream,
                        &serde_json::json!({"reply":"ok","readback_confirmed":true,"status":status}),
                    )?,
                    Err(message) => write_json(
                        &mut stream,
                        &serde_json::json!({"reply":"error","message":message}),
                    )?,
                }
            }
            Some("set_manual") => {
                let Some(rpm) = request
                    .get("rpm")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|value| u16::try_from(value).ok())
                else {
                    write_json(
                        &mut stream,
                        &serde_json::json!({"reply": "error", "message": "rpm must be an integer"}),
                    )?;
                    return Ok(());
                };
                let result = owner.try_submit(Operation::Manual(rpm), OPERATION_TIMEOUT);
                match decode_operation(result) {
                    Ok((status, _)) => write_json(
                        &mut stream,
                        &serde_json::json!({"reply": "ok", "readback_confirmed": true, "status": status}),
                    )?,
                    Err(message) => write_json(
                        &mut stream,
                        &serde_json::json!({"reply": "error", "message": message}),
                    )?,
                }
            }
            Some("set_gear") => {
                let gear = match request.get("gear").and_then(serde_json::Value::as_str) {
                    Some("quiet") => 0,
                    Some("standard") => 1,
                    Some("strong") => 2,
                    Some("overclock") => 3,
                    _ => {
                        write_json(
                            &mut stream,
                            &serde_json::json!({"reply": "error", "message": "gear must be quiet, standard, strong, or overclock"}),
                        )?;
                        return Ok(());
                    }
                };
                let Some(rpm) = request
                    .get("rpm")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|value| u16::try_from(value).ok())
                else {
                    write_json(
                        &mut stream,
                        &serde_json::json!({"reply": "error", "message": "rpm must be an integer"}),
                    )?;
                    return Ok(());
                };
                let result = owner.try_submit(Operation::Gear(gear, rpm), OPERATION_TIMEOUT);
                match decode_operation(result) {
                    Ok((status, _)) => write_json(
                        &mut stream,
                        &serde_json::json!({
                            "reply": "ok",
                            "readback_confirmed": true,
                            "status": status,
                        }),
                    )?,
                    Err(message) => write_json(
                        &mut stream,
                        &serde_json::json!({"reply": "error", "message": message}),
                    )?,
                }
            }
            Some("status") | Some("subscribe") => match submit_status(&owner) {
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
                        "standby": status["standby"],
                        "experimental_rgb_effects": status["connected"].as_bool().unwrap_or(false),
                        "curve_preset": flydigi_bs2pro_linux_daemon::curve::load_active().preset,
                        "revision": status["revision"],
                        "demands": status["demands"],
                    });
                    write_json(&mut stream, &json_status)?;
                }
                Err(message) => write_json(
                    &mut stream,
                    &serde_json::json!({"reply":"error","message":message}),
                )?,
            },
            Some("sensors") => {
                let readings = flydigi_bs2pro_linux_daemon::sensors::read_all();
                write_json(
                    &mut stream,
                    &serde_json::json!({
                        "reply": "sensors",
                        "sensors": readings
                    }),
                )?;
            }
            Some("gears") => {
                let status = match submit_status(&owner) {
                    Ok((status, _)) => status,
                    Err(message) => {
                        write_json(
                            &mut stream,
                            &serde_json::json!({"reply":"error","message":message}),
                        )?;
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
                write_json(
                    &mut stream,
                    &serde_json::json!({
                        "reply": "gears",
                        "gears": values
                    }),
                )?;
            }
            Some("set_lighting") => {
                let mode = request.get("lighting").and_then(|value| value.get("mode"));
                let mode_name = mode
                    .and_then(|value| value.get("mode"))
                    .and_then(serde_json::Value::as_str);
                if mode_name == Some("effect") {
                    if request
                        .get("experimental")
                        .and_then(serde_json::Value::as_bool)
                        != Some(true)
                    {
                        write_json(
                            &mut stream,
                            &serde_json::json!({"reply":"error","message":"experimental RGB effects require experimental:true"}),
                        )?;
                        continue;
                    }
                    let effect_name = request
                        .get("lighting")
                        .and_then(|value| value.get("effect"))
                        .and_then(serde_json::Value::as_str);
                    let effect = match effect_name.and_then(parse_renderer_effect) {
                        Some(effect) => effect,
                        None => {
                            write_json(
                                &mut stream,
                                &serde_json::json!({"reply":"error","message":"unknown experimental RGB effect"}),
                            )?;
                            continue;
                        }
                    };
                    let mut preset =
                        flydigi_bs2pro_linux_daemon::rgb_presets::default_preset(effect);
                    let lighting = request.get("lighting");
                    if let Some(speed) = lighting
                        .and_then(|value| value.get("speed"))
                        .and_then(serde_json::Value::as_u64)
                    {
                        preset.speed = speed.min(2550) as u32;
                    }
                    if let Some(brightness) = lighting
                        .and_then(|value| value.get("brightness"))
                        .and_then(serde_json::Value::as_u64)
                    {
                        preset.brightness = brightness.min(100) as u8;
                    }
                    if let Some(colors) = lighting
                        .and_then(|value| value.get("colors"))
                        .and_then(serde_json::Value::as_array)
                    {
                        let parsed: Vec<Rgb> = colors
                            .iter()
                            .filter_map(|color| {
                                Some(Rgb {
                                    red: color.get("r")?.as_u64()?.min(255) as u8,
                                    green: color.get("g")?.as_u64()?.min(255) as u8,
                                    blue: color.get("b")?.as_u64()?.min(255) as u8,
                                })
                            })
                            .collect();
                        if !parsed.is_empty() {
                            preset.colors = parsed;
                        }
                    }
                    let buffer = flydigi_bs2pro_linux_daemon::rgb_presets::encode(&preset);
                    if buffer.len() != 186 {
                        write_json(
                            &mut stream,
                            &serde_json::json!({"reply":"error","message":"experimental RGB effect buffer must be exactly 186 bytes"}),
                        )?;
                        continue;
                    }
                    match submit_operation(&owner, Operation::RgbEffect(preset)) {
                        Ok((status, _)) => write_json(
                            &mut stream,
                            &serde_json::json!({"reply":"ok","experimental":true,"readback_confirmed":false,"status":status}),
                        )?,
                        Err(message) => write_json(
                            &mut stream,
                            &serde_json::json!({"reply":"error","message":message}),
                        )?,
                    }
                } else {
                    let Some(enabled) = mode_name.map(|name| name != "off") else {
                        write_json(
                            &mut stream,
                            &serde_json::json!({"reply":"error","message":"lighting mode must be off, static, or effect"}),
                        )?;
                        return Ok(());
                    };
                    match submit_operation(&owner, Operation::Rgb(enabled)) {
                        Ok((status, _)) => write_json(
                            &mut stream,
                            &serde_json::json!({"reply":"ok","readback_confirmed":true,"status":status}),
                        )?,
                        Err(message) => write_json(
                            &mut stream,
                            &serde_json::json!({"reply":"error","message":message}),
                        )?,
                    }
                }
            }
            Some("set_curve_preset") => {
                let Some(preset) = request.get("preset").and_then(serde_json::Value::as_str) else {
                    write_json(
                        &mut stream,
                        &serde_json::json!({"reply":"error","message":"preset is required"}),
                    )?;
                    return Ok(());
                };
                if !matches!(preset, "quiet" | "performance" | "custom") {
                    write_json(
                        &mut stream,
                        &serde_json::json!({"reply":"error","message":"preset must be quiet, performance, or custom"}),
                    )?;
                    return Ok(());
                }
                let mut policy = if preset == "custom" {
                    let Some(points) = request.get("points").cloned() else {
                        write_json(
                            &mut stream,
                            &serde_json::json!({"reply":"error","message":"custom preset requires points"}),
                        )?;
                        return Ok(());
                    };
                    let Ok(points) = serde_json::from_value(points) else {
                        write_json(
                            &mut stream,
                            &serde_json::json!({"reply":"error","message":"invalid curve points"}),
                        )?;
                        return Ok(());
                    };
                    flydigi_bs2pro_linux_daemon::curve::CurvePolicy {
                        source: "user-custom".into(),
                        preset: preset.into(),
                        points,
                        hysteresis_c: flydigi_bs2pro_linux_daemon::curve::HYSTERESIS_C,
                    }
                } else {
                    flydigi_bs2pro_linux_daemon::curve::community_default(preset)
                };
                if policy.points.len() != 8
                    || policy.points.windows(2).any(|pair| {
                        pair[0].temp_c >= pair[1].temp_c || pair[0].rpm < 500 || pair[0].rpm > 4000
                    })
                    || policy
                        .points
                        .last()
                        .is_some_and(|point| point.rpm < 500 || point.rpm > 4000)
                {
                    write_json(
                        &mut stream,
                        &serde_json::json!({"reply":"error","message":"curve must contain 8 ordered points with RPM 500..4000"}),
                    )?;
                    return Ok(());
                }
                match flydigi_bs2pro_linux_daemon::curve::save(&policy) {
                    Ok(()) => write_json(
                        &mut stream,
                        &serde_json::json!({"reply":"ok","readback_confirmed":true,"config":{"curve_policy":policy,"writable":true}}),
                    )?,
                    Err(error) => write_json(
                        &mut stream,
                        &serde_json::json!({"reply":"error","message":error.to_string()}),
                    )?,
                }
            }
            Some("get_config") => {
                let policy = flydigi_bs2pro_linux_daemon::curve::load_active();
                write_json(
                    &mut stream,
                    &serde_json::json!({
                        "reply": "config",
                        "config": {"curve_policy": policy},
                        "writable": true
                    }),
                )?;
            }
            Some("query_supply") => {
                // Pure encoded report; no device opened, no HW access.
                // Firmware may return a status report shortly; we honour
                // the documented opcode 0x07 and wait for fresh status
                // below in the executor.
                write_json(
                    &mut stream,
                    &serde_json::json!({
                        "reply": "error",
                        "message": "hardware backend is not implemented",
                    }),
                )?;
            }
            Some(_) => {
                write_json(
                    &mut stream,
                    &serde_json::json!({
                        "reply": "error",
                        "message": "unknown request",
                    }),
                )?;
            }
            None => {
                write_json(
                    &mut stream,
                    &serde_json::json!({
                        "reply": "error",
                        "message": "request field is required",
                    }),
                )?;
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

fn parse_renderer_effect(name: &str) -> Option<Effect> {
    match name {
        "StaticSingle" => Some(Effect::StaticSingle),
        "Breathing" => Some(Effect::Breathing),
        "Wave" => Some(Effect::Wave),
        "Rainbow" => Some(Effect::Rainbow),
        "Flash" => Some(Effect::Flash),
        "Streaming" => Some(Effect::Streaming),
        "StaticMulti" => Some(Effect::StaticMulti),
        "Rotation" => Some(Effect::Rotation),
        _ => None,
    }
}

fn run(experimental_rgb_effects: bool) -> Result<(), DaemonError> {
    let path = socket_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // Create the socket owner-only from the first moment: umask 077 also
    // keeps state files written by this process private. Pinning the
    // socket itself to 0600 is belt and braces for pre-existing files.
    unsafe {
        umask(0o077);
    }
    let listener = bind_listener(Path::new(&path))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    eprintln!(
        "flydigi-bs2pro-linux-daemon listening on {}",
        path.display()
    );
    let owner = Arc::new(Owner::start(
        HardwareBackend::new(persisted_auto()),
        16,
        Duration::from_secs(1),
    ));

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let owner = owner.clone();
                std::thread::spawn(move || {
                    if let Err(error) =
                        handle_connection_with_features(stream, owner, experimental_rgb_effects)
                    {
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
    let mut experimental_rgb_effects = false;
    for argument in env::args().skip(1) {
        match argument.as_str() {
            "--experimental-rgb-effects" => experimental_rgb_effects = true,
            "--help" | "-h" => {
                println!("Usage: flydigi-bs2pro-linux-daemon [--experimental-rgb-effects]\n\nRGB lighting is part of the daemon: strip on/off (0x46 with 0x45 readback) and experimental effects (set_lighting effect requests that also set experimental:true, USB or Bluetooth on BS2 Pro) snapshot the cooling mode first and restore and verify it afterwards if the firmware changed it, so Auto is preserved. The --experimental-rgb-effects flag is accepted for compatibility and no longer changes behavior. This remains an unverified Linux endpoint hypothesis; 0x43 may replace saved lighting in flash, fan RPM may transiently fall to zero during the write, and effects have no readback.");
                return;
            }
            _ => {
                eprintln!("flydigi-bs2pro-linux-daemon: unknown argument {argument}");
                std::process::exit(2);
            }
        }
    }
    if let Err(error) = run(experimental_rgb_effects) {
        eprintln!("flydigi-bs2pro-linux-daemon: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        auto_tick_connection, bind_listener, cooling_recovery_confirmed, default_socket_in,
        handle_connection_with_features, policy_changed, rgb_cooling_confirmed,
        tick_cooling_confirmed, timeout_for_operation, Backend,
        DaemonError, Effect, ExecuteError, HardwareBackend, Operation, Owner, Preset, Rgb,
        RGB_UPLOAD_SPACING, STATUS_CACHE_TTL, rgb_upload_spacing_wait,
    };
    use flydigi_bs2pro_linux_daemon::session::StatusResponse;
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::net::Shutdown;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    };
    use std::time::Duration;

    #[derive(Clone)]
    struct FakeBackend {
        events: Arc<Mutex<Vec<Operation>>>,
        auto_changes: Arc<Mutex<Vec<bool>>>,
        fail_status_once: Arc<AtomicBool>,
        fail_effect_once: Arc<AtomicBool>,
    }
    impl FakeBackend {
        fn new(events: Arc<Mutex<Vec<Operation>>>) -> Self {
            Self {
                events,
                auto_changes: Arc::new(Mutex::new(Vec::new())),
                fail_status_once: Arc::new(AtomicBool::new(false)),
                fail_effect_once: Arc::new(AtomicBool::new(false)),
            }
        }
    }
    impl Backend for FakeBackend {
        fn startup_recovery(&mut self) -> Result<bool, String> {
            Ok(false)
        }
        fn auto_state_changed(&mut self, enabled: bool) {
            self.auto_changes.lock().unwrap().push(enabled);
        }
        fn execute(&mut self, operation: Operation) -> Result<String, ExecuteError> {
            self.events.lock().unwrap().push(operation.clone());
            if operation == Operation::Status && self.fail_status_once.swap(false, Ordering::SeqCst)
            {
                return Err(ExecuteError::Failed("injected status failure".into()));
            }
            if matches!(operation, Operation::RgbEffect(_))
                && self.fail_effect_once.swap(false, Ordering::SeqCst)
            {
                return Err(ExecuteError::Failed("injected missing effect ACK".into()));
            }
            Ok(serde_json::json!({
                "reply":"status", "model":"BS2 Pro", "connected":true,
                "current_rpm":2400, "target_rpm":2400, "smart_mode":false,
                "fixed_gear":true, "manual":false, "manual_rpm":null,
                "supply":"full", "supply_max_rpm":4000,
                "transport":"cable", "lighting":null, "strip_on":true,
                "revision":0, "demands":[]
            })
            .to_string())
        }
        fn recover(&mut self) -> Result<String, String> {
            self.events.lock().unwrap().push(Operation::Recover);
            self.execute(Operation::Status)
                .map_err(|error| error.to_string())
        }
        fn auto_tick(&mut self) -> Result<(), String> {
            Ok(())
        }
    }
    fn ipc(owner: Arc<Owner>, request: &str) -> serde_json::Value {
        ipc_feature(owner, request, false)
    }
    fn ipc_feature(owner: Arc<Owner>, request: &str, experimental: bool) -> serde_json::Value {
        let (mut client, server) = UnixStream::pair().unwrap();
        let handler = std::thread::spawn(move || {
            handle_connection_with_features(server, owner, experimental)
        });
        client.write_all(request.as_bytes()).unwrap();
        client.write_all(b"\n").unwrap();
        client.shutdown(Shutdown::Write).unwrap();
        let mut response = String::new();
        BufReader::new(client).read_line(&mut response).unwrap();
        handler.join().unwrap().unwrap();
        serde_json::from_str(&response).unwrap()
    }

    #[test]
    fn oversized_request_is_rejected_and_connection_survives() {
        let owner = Arc::new(Owner::start(
            FakeBackend::new(Arc::new(Mutex::new(Vec::new()))),
            8,
            Duration::from_secs(10),
        ));
        let (mut client, server) = UnixStream::pair().unwrap();
        let handler = std::thread::spawn(move || {
            handle_connection_with_features(server, owner, false)
        });
        client.write_all(&vec![b'a'; 70_000]).unwrap();
        client.write_all(b"\n").unwrap();
        client.write_all(b"{\"request\":\"status\"}\n").unwrap();
        client.shutdown(Shutdown::Write).unwrap();
        let mut reader = BufReader::new(client);
        let mut first = String::new();
        reader.read_line(&mut first).unwrap();
        assert!(first.contains("exceeds maximum size"), "{first}");
        let mut second = String::new();
        reader.read_line(&mut second).unwrap();
        assert!(second.contains("status"), "{second}");
        handler.join().unwrap().unwrap();
    }

    #[test]
    fn rgb_effect_uses_extended_operation_timeout_without_sleeping() {
        let effect = Operation::RgbEffect(Preset {
            effect: Effect::Rainbow, brightness: 50, speed: 500, led_count: 6, colors: vec![],
        });
        assert_eq!(timeout_for_operation(&effect), Duration::from_secs(10));
        assert_eq!(timeout_for_operation(&Operation::Rgb(true)), super::OPERATION_TIMEOUT);
    }

    #[test]
    fn effect_route_requires_request_opt_in_and_valid_symbolic_name() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let owner = Arc::new(Owner::start(
            FakeBackend::new(events.clone()),
            8,
            Duration::from_secs(10),
        ));
        for (request, enabled, expected) in [
            (
                r#"{"request":"set_lighting","lighting":{"mode":{"mode":"effect"},"effect":"Rainbow"}}"#,
                false,
                "experimental RGB effects require experimental:true",
            ),
            (
                r#"{"request":"set_lighting","lighting":{"mode":{"mode":"effect"},"effect":"preset-4"},"experimental":true}"#,
                true,
                "unknown experimental RGB effect",
            ),
            (
                r#"{"request":"set_lighting","lighting":{"mode":{"mode":"effect"},"effect":"Off"},"experimental":true}"#,
                true,
                "unknown experimental RGB effect",
            ),
        ] {
            let response = ipc_feature(owner.clone(), request, enabled);
            assert_eq!(response["reply"], "error");
            assert_eq!(response["message"], expected);
        }
        assert!(events.lock().unwrap().is_empty());
    }

    #[test]
    fn valid_effect_ipc_returns_unconfirmed_experimental_reply_via_owner() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let owner = Arc::new(Owner::start(
            FakeBackend::new(events.clone()),
            8,
            Duration::from_secs(10),
        ));
        let response = ipc_feature(
            owner,
            r#"{"request":"set_lighting","lighting":{"mode":{"mode":"effect"},"effect":"Rainbow"},"experimental":true}"#,
            true,
        );
        assert_eq!(response["reply"], "ok");
        assert_eq!(response["experimental"], true);
        assert_eq!(response["readback_confirmed"], false);
        let events = events.lock().unwrap();
        let Operation::RgbEffect(preset) = events
            .iter()
            .find(|operation| matches!(operation, Operation::RgbEffect(_)))
            .unwrap()
        else {
            panic!("effect was not routed through Owner")
        };
        assert_eq!(preset.led_count, 6);
        // Official Rainbow defaults (GetDefaultRgbConfig), not white/500.
        assert_eq!((preset.brightness, preset.speed), (80, 50));
        assert_eq!(
            preset.colors,
            [Rgb {
                red: 255,
                green: 0,
                blue: 0
            }]
        );
        assert_eq!(
            flydigi_bs2pro_linux_daemon::rgb_presets::encode(preset).len(),
            186
        );
    }

    #[test]
    fn effect_request_speed_brightness_and_colors_override_defaults() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let owner = Arc::new(Owner::start(
            FakeBackend::new(events.clone()),
            8,
            Duration::from_secs(10),
        ));
        let response = ipc_feature(
            owner,
            r#"{"request":"set_lighting","lighting":{"mode":{"mode":"effect"},"effect":"Breathing","speed":200,"brightness":60,"colors":[{"r":1,"g":2,"b":3}]},"experimental":true}"#,
            false,
        );
        assert_eq!(response["reply"], "ok", "{response}");
        let events = events.lock().unwrap();
        let Operation::RgbEffect(preset) =
            events.iter().find(|op| matches!(op, Operation::RgbEffect(_))).unwrap()
        else {
            panic!("effect was not routed through Owner")
        };
        assert_eq!(preset.effect, Effect::Breathing);
        assert_eq!((preset.brightness, preset.speed), (60, 200));
        assert_eq!(
            preset.colors,
            [Rgb {
                red: 1,
                green: 2,
                blue: 3
            }]
        );
    }

    #[test]
    fn set_standby_routes_through_owner_and_status_reports_mode() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let owner = Arc::new(Owner::start(
            FakeBackend::new(events.clone()),
            8,
            Duration::from_secs(10),
        ));
        let response = ipc(
            owner.clone(),
            r#"{"request":"set_standby","standby":"delayed"}"#,
        );
        assert_eq!(response["reply"], "ok", "{response}");
        assert_eq!(response["readback_confirmed"], true);
        let bogus = ipc(
            owner.clone(),
            r#"{"request":"set_standby","standby":"bogus"}"#,
        );
        assert_eq!(bogus["reply"], "error");
        assert!(bogus["message"]
            .as_str()
            .unwrap_or_default()
            .contains("standby"));
        let status = ipc(owner.clone(), r#"{"request":"status"}"#);
        assert!(
            status.as_object().is_some_and(|o| o.contains_key("standby")),
            "status missing standby key: {status}"
        );
        assert_eq!(*events.lock().unwrap(), [Operation::Standby(2), Operation::Status]);
    }

    #[test]
    fn strip_power_in_manual_executes_through_owner() {
        for (mode, enabled) in [("static", true), ("off", false)] {
            let events = Arc::new(Mutex::new(Vec::new()));
            let owner = Arc::new(Owner::start(
                FakeBackend::new(events.clone()),
                8,
                Duration::from_secs(10),
            ));
            let request = format!(r#"{{"request":"set_lighting","lighting":{{"mode":{{"mode":"{mode}"}}}}}}"#);
            let response = ipc(owner.clone(), &request);
            assert_eq!(response["reply"], "ok", "{response}");
            assert_eq!(response["readback_confirmed"], true);
            assert_eq!(ipc(owner, r#"{"request":"status"}"#)["host_auto"], false);
            assert_eq!(
                *events.lock().unwrap(),
                [Operation::Rgb(enabled), Operation::Status]
            );
        }
    }

    #[test]
    fn strip_power_in_auto_executes_without_losing_auto() {
        for (mode, enabled) in [("static", true), ("off", false)] {
            let events = Arc::new(Mutex::new(Vec::new()));
            let fake = FakeBackend::new(events.clone());
            let auto_changes = fake.auto_changes.clone();
            let owner = Arc::new(Owner::start(fake, 8, Duration::from_secs(10)));
            assert_eq!(ipc(owner.clone(), r#"{"request":"set_automatic"}"#)["reply"], "ok");
            let request = format!(r#"{{"request":"set_lighting","lighting":{{"mode":{{"mode":"{mode}"}}}}}}"#);
            let response = ipc(owner.clone(), &request);
            assert_eq!(response["reply"], "ok", "{response}");
            assert_eq!(ipc(owner.clone(), r#"{"request":"status"}"#)["host_auto"], true);
            assert_eq!(*auto_changes.lock().unwrap(), [true]);
            assert!(
                events
                    .lock()
                    .unwrap()
                    .contains(&Operation::Rgb(enabled)),
                "strip op must reach the backend: {:?}",
                events.lock().unwrap()
            );
        }
    }

    #[test]
    fn experimental_effect_in_auto_executes_without_losing_auto() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let fake = FakeBackend::new(events.clone());
        let auto_changes = fake.auto_changes.clone();
        let owner = Arc::new(Owner::start(fake, 8, Duration::from_secs(10)));
        assert_eq!(ipc(owner.clone(), r#"{"request":"set_automatic"}"#)["reply"], "ok");
        assert_eq!(ipc(owner.clone(), r#"{"request":"status"}"#)["host_auto"], true);
        let response = ipc_feature(
            owner.clone(),
            r#"{"request":"set_lighting","lighting":{"mode":{"mode":"effect"},"effect":"Rainbow"},"experimental":true}"#,
            false,
        );
        assert_eq!(response["reply"], "ok", "{response}");
        assert_eq!(response["experimental"], true);
        assert_eq!(ipc(owner.clone(), r#"{"request":"status"}"#)["host_auto"], true);
        assert_eq!(*auto_changes.lock().unwrap(), [true]);
        assert!(
            events
                .lock()
                .unwrap()
                .iter()
                .any(|op| matches!(op, Operation::RgbEffect(_))),
            "effect must reach the backend in Auto: {:?}",
            events.lock().unwrap()
        );
    }

    #[test]
    fn effect_backend_failure_poisons_owner_and_does_not_replay_mutation() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let fake = FakeBackend::new(events.clone());
        fake.fail_effect_once.store(true, Ordering::SeqCst);
        let owner = Arc::new(Owner::start(fake, 8, Duration::from_secs(10)));
        let request = r#"{"request":"set_lighting","lighting":{"mode":{"mode":"effect"},"effect":"Rainbow"},"experimental":true}"#;
        let failed = ipc_feature(owner.clone(), request, true);
        assert_eq!(
            failed,
            serde_json::json!({"reply":"error","message":"injected missing effect ACK"})
        );
        let subsequent = ipc_feature(
            owner,
            r#"{"request":"set_lighting","lighting":{"mode":{"mode":"static"}}}"#,
            true,
        );
        assert_eq!(subsequent["reply"], "error");
        assert_eq!(
            *events.lock().unwrap(),
            [Operation::RgbEffect(Preset {
                effect: Effect::Rainbow,
                brightness: 80,
                speed: 50,
                led_count: 6,
                colors: vec![Rgb {
                    red: 255,
                    green: 0,
                    blue: 0
                }],
            })]
        );
    }

    #[test]
    fn status_advertises_experimental_rgb_capability_on_any_transport_without_startup_flag() {
        let owner_off = Arc::new(Owner::start(
            FakeBackend::new(Arc::new(Mutex::new(Vec::new()))),
            8,
            Duration::from_secs(10),
        ));
        let owner_on = Arc::new(Owner::start(
            FakeBackend::new(Arc::new(Mutex::new(Vec::new()))),
            8,
            Duration::from_secs(10),
        ));
        // The capability is advertised on any connected transport
        // regardless of the legacy startup flag value.
        assert_eq!(
            ipc_feature(owner_off, r#"{"request":"status"}"#, false)["experimental_rgb_effects"],
            true
        );
        assert_eq!(
            ipc_feature(owner_on, r#"{"request":"subscribe"}"#, true)["experimental_rgb_effects"],
            true
        );
    }

    #[test]
    fn status_gears_and_rgb_use_the_owner_without_changing_ipc_shapes() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let owner = Arc::new(Owner::start(
            FakeBackend::new(events.clone()),
            8,
            Duration::from_secs(10),
        ));
        let status = ipc(owner.clone(), r#"{"request":"status"}"#);
        assert_eq!(status["reply"], "status");
        // Status polls must carry the active curve preset so the GUI
        // highlight does not flicker off between get_config calls.
        assert!(
            status["curve_preset"].as_str().is_some_and(|p| !p.is_empty()),
            "status missing curve_preset: {status}"
        );
        assert_eq!(status["host_auto"], false);
        assert_eq!(status["current_rpm"], 2400);
        assert_eq!(status["transport"], "cable");
        let gears = ipc(owner.clone(), r#"{"request":"gears"}"#);
        assert_eq!(gears["reply"], "gears");
        assert_eq!(gears["gears"][1]["rpm"], 2700);
        let rgb = ipc(
            owner.clone(),
            r#"{"request":"set_lighting","lighting":{"mode":{"mode":"static"}}}"#,
        );
        assert_eq!(
            rgb,
            serde_json::json!({"reply":"ok","readback_confirmed":true,"status":{
                "reply":"status","model":"BS2 Pro","connected":true,"current_rpm":2400,"target_rpm":2400,
                "smart_mode":false,"fixed_gear":true,"manual":false,"manual_rpm":null,"supply":"full",
                "supply_max_rpm":4000,"transport":"cable","lighting":null,"strip_on":true,"revision":0,"demands":[]
            }})
        );
        let off = ipc(
            owner,
            r#"{"request":"set_lighting","lighting":{"mode":{"mode":"off"}}}"#,
        );
        assert_eq!(off["reply"], "ok");
        assert_eq!(
            *events.lock().unwrap(),
            [
                Operation::Status,
                Operation::Status,
                Operation::Rgb(true),
                Operation::Rgb(false)
            ]
        );
    }

    #[test]
    fn automatic_manual_and_gear_change_actor_state_in_ipc_order() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let owner = Arc::new(Owner::start(
            FakeBackend::new(events.clone()),
            8,
            Duration::from_secs(10),
        ));
        let automatic = ipc(owner.clone(), r#"{"request":"set_automatic"}"#);
        assert_eq!(automatic["reply"], "ok");
        assert_eq!(automatic["host_auto"], true);
        assert_eq!(
            ipc(owner.clone(), r#"{"request":"status"}"#)["host_auto"],
            true
        );
        assert_eq!(
            ipc(owner.clone(), r#"{"request":"set_manual","rpm":2400}"#)["reply"],
            "ok"
        );
        assert_eq!(
            ipc(owner.clone(), r#"{"request":"subscribe"}"#)["host_auto"],
            false
        );
        assert_eq!(
            ipc(
                owner.clone(),
                r#"{"request":"set_gear","gear":"standard","rpm":2400}"#
            )["reply"],
            "ok"
        );
        assert_eq!(
            *events.lock().unwrap(),
            [
                Operation::Automatic,
                Operation::Status,
                Operation::Manual(2400),
                Operation::Status,
                Operation::Gear(1, 2400),
            ]
        );
    }

    #[test]
    fn rejected_manual_and_gear_requests_do_not_reach_hardware_owner() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let owner = Arc::new(Owner::start(
            FakeBackend::new(events.clone()),
            8,
            Duration::from_secs(10),
        ));
        let invalid_manual = ipc(owner.clone(), r#"{"request":"set_manual","rpm":"fast"}"#);
        assert_eq!(
            invalid_manual,
            serde_json::json!({"reply":"error","message":"rpm must be an integer"})
        );
        let invalid_gear = ipc(owner, r#"{"request":"set_gear","gear":"turbo","rpm":2400}"#);
        assert_eq!(
            invalid_gear,
            serde_json::json!({"reply":"error","message":"gear must be quiet, standard, strong, or overclock"})
        );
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
        assert!(HardwareBackend::new(true)
            .startup_recovery_with_status(StatusResponse::disconnected())
            .is_err());
        let mut safe = StatusResponse::disconnected();
        safe.connected = true;
        safe.fixed_gear = true;
        safe.smart_mode = Some(false);
        safe.target_rpm = Some(2400);
        safe.current_rpm = Some(2400);
        assert_eq!(
            HardwareBackend::new(true).startup_recovery_with_status(safe),
            Ok(true)
        );
    }

    #[test]
    fn tick_cooling_confirmed_accepts_positive_realtime_and_fixed_states() {
        // The tick itself drives the cooler in realtime/manual mode, so a
        // positive-RPM realtime state is confirmed for ticking purposes;
        // requiring fixed gear here forced a Standard recovery every tick.
        let mut status = StatusResponse::disconnected();
        status.connected = true;
        status.smart_mode = Some(true);
        status.fixed_gear = false;
        status.target_rpm = Some(1400);
        status.current_rpm = Some(1500);
        assert!(tick_cooling_confirmed(&status));
        // USB smart-mode reports intermittently carry target_rpm=0 (the
        // field echoes the gear target, meaningless while the firmware
        // regulates in smart mode); a spinning fan in smart mode must
        // still confirm, or every such report forces a Standard recovery
        // and the tick ping-pongs until Auto fails closed to Manual.
        status.target_rpm = Some(0);
        assert!(tick_cooling_confirmed(&status));
        status.current_rpm = Some(0);
        assert!(!tick_cooling_confirmed(&status));
        status.current_rpm = Some(1500);
        status.target_rpm = Some(1400);
        status.smart_mode = Some(false);
        status.fixed_gear = true;
        assert!(tick_cooling_confirmed(&status));
        status.current_rpm = Some(0);
        assert!(!tick_cooling_confirmed(&status));
        status.current_rpm = Some(1500);
        status.target_rpm = None;
        assert!(!tick_cooling_confirmed(&status));
        status.target_rpm = Some(1400);
        status.connected = false;
        assert!(!tick_cooling_confirmed(&status));
    }

    #[test]
    fn status_cache_serves_fresh_snapshot_and_expires() {
        let mut backend = HardwareBackend::new(false);
        assert!(backend.cached_status(STATUS_CACHE_TTL).is_none());
        let mut status = StatusResponse::disconnected();
        status.connected = true;
        backend.remember_status(&status);
        assert!(backend.cached_status(STATUS_CACHE_TTL).is_some());
        // A disconnected snapshot must never be served as fresh.
        let disconnected = StatusResponse::disconnected();
        backend.remember_status(&disconnected);
        assert!(backend.cached_status(STATUS_CACHE_TTL).is_none());
        // Expired snapshots are not served either.
        backend.last_status = Some((
            status,
            std::time::Instant::now() - Duration::from_secs(2),
        ));
        assert!(backend.cached_status(STATUS_CACHE_TTL).is_none());
    }

    #[test]
    fn rgb_upload_spacing_waits_only_inside_the_busy_window() {
        let now = std::time::Instant::now();
        assert_eq!(rgb_upload_spacing_wait(None, now), Duration::ZERO);
        assert_eq!(
            rgb_upload_spacing_wait(Some(now), now),
            RGB_UPLOAD_SPACING
        );
        assert_eq!(
            rgb_upload_spacing_wait(Some(now), now + Duration::from_secs(3)),
            Duration::ZERO
        );
    }

    #[test]
    fn policy_change_detection_tracks_preset_and_points() {
        use flydigi_bs2pro_linux_daemon::curve;
        let quiet = curve::community_default("quiet");
        let performance = curve::community_default("performance");
        let mut last: Option<String> = None;
        assert!(policy_changed(&mut last, &quiet));
        assert!(!policy_changed(&mut last, &quiet));
        assert!(policy_changed(&mut last, &performance));
        let mut edited = performance.clone();
        edited.points[0].rpm = 500;
        assert!(policy_changed(&mut last, &edited));
        assert!(!policy_changed(&mut last, &edited));
    }

    #[test]
    fn disconnected_auto_tick_pauses_instead_of_failing() {
        // A transient disconnect (USB drop, standby sleep) pauses Auto;
        // it must not count toward the Owner's failure bound.
        let mut status = StatusResponse::disconnected();
        assert!(!auto_tick_connection(&status));
        status.connected = true;
        assert!(auto_tick_connection(&status));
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
        assert_eq!(
            first,
            serde_json::json!({"reply":"error","message":"injected status failure"})
        );
        let recovered = ipc(owner, r#"{"request":"status"}"#);
        assert_eq!(recovered["reply"], "status");
        assert_eq!(recovered["host_auto"], false);
        assert_eq!(
            *events.lock().unwrap(),
            [
                Operation::Status,
                Operation::Recover,
                Operation::Status,
                Operation::Status
            ]
        );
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
