//! Read-only, bounded status snapshots with wake sequence.
//!
//! The device requires a `SetStandby(Off)` command followed by a brief pause
//! before it begins emitting spontaneous status reports. The `wake()` method
//! on `Session` performs this sequence and can be called before `status()`.
//! After wake, the first `status` read will return `connected=true` with
//! valid RPM/gear/supply data.

use crate::command::Report;
use crate::rgb_presets::{self, Preset};
use crate::device::{self, Device, Transport};
use crate::protocol::{self, Gear, Mode, Supply};
use serde::Serialize;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::thread;
use std::time::{Duration, Instant};

/// Maximum wait for an unsolicited status report on the preferred endpoint.
pub const STATUS_TIMEOUT: Duration = Duration::from_millis(250);

/// ACK wait for RGB effect uploads. A healthy device ACKs in a few
/// milliseconds, but one finishing a just-committed effect can take
/// longer to ACK the next session's first reports; timing out there
/// would poison the Owner for a merely busy firmware.
const RGB_ACK_TIMEOUT: Duration = Duration::from_millis(1200);

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct StatusResponse {
    pub reply: &'static str,
    pub model: &'static str,
    pub connected: bool,
    pub current_rpm: Option<u16>,
    pub target_rpm: Option<u16>,
    pub smart_mode: Option<bool>,
    pub fixed_gear: bool,
    pub gear_index: Option<u8>,
    pub standby: Option<&'static str>,
    pub asleep: Option<bool>,
    pub manual: Option<bool>,
    pub manual_rpm: Option<u16>,
    pub supply: Option<&'static str>,
    pub supply_max_rpm: Option<u16>,
    pub transport: Option<Transport>,
    pub lighting: Option<serde_json::Value>,
    pub strip_on: Option<bool>,
    pub revision: u64,
    pub demands: Vec<serde_json::Value>,
}

impl StatusResponse {
    pub fn disconnected() -> Self {
        Self {
            reply: "status",
            model: "",
            connected: false,
            current_rpm: None,
            target_rpm: None,
            smart_mode: Some(false),
            fixed_gear: false,
            gear_index: None,
            standby: None,
            asleep: None,
            manual: Some(false),
            manual_rpm: None,
            supply: None,
            supply_max_rpm: None,
            transport: None,
            lighting: None,
            strip_on: None,
            revision: 0,
            demands: Vec::new(),
        }
    }

    /// Decode a complete report with metadata supplied by discovery.
    pub fn from_report(
        report: &[u8],
        model: &'static str,
        transport: Transport,
    ) -> Result<Self, protocol::ParseError> {
        let status = protocol::parse_status(report, model, transport)?;
        Ok(Self {
            reply: "status",
            model,
            connected: true,
            current_rpm: Some(status.current_rpm),
            target_rpm: Some(status.target_rpm),
            smart_mode: Some(status.mode == Mode::Realtime),
            fixed_gear: status.mode == Mode::Gear,
            gear_index: status.gear.index(),
            standby: Some(match status.standby {
                crate::protocol::Standby::Off => "off",
                crate::protocol::Standby::Instant => "instant",
                crate::protocol::Standby::Delayed => "delayed",
                crate::protocol::Standby::Unknown(_) => "unknown",
            }),
            asleep: Some(status.asleep),
            manual: Some(false),
            manual_rpm: None,
            supply: match status.supply {
                Supply::Undecided => None,
                Supply::Low => Some("low"),
                Supply::Medium => Some("medium"),
                Supply::Full => Some("full"),
            },
            supply_max_rpm: Some(status.supply.max_rpm()),
            transport: Some(transport),
            lighting: None,
            strip_on: None,
            revision: 0,
            demands: Vec::new(),
        })
    }
}

/// Owns only a read-only handle obtained from a discovered Device, never an IPC path.
pub struct Session {
    pub(crate) device: Device,
    pub(crate) input: File,
}

impl Session {
    pub fn open(device: Device) -> io::Result<Self> {
        let input = open_endpoint(&device, false)?;
        Ok(Self { device, input })
    }

    pub fn open_writable(device: Device) -> io::Result<Self> {
        let input = open_endpoint(&device, true)?;
        Ok(Self { device, input })
    }

    /// Wake the device by sending SetStandby(Off) if it appears asleep.
    /// Requires a writable handle; caller must open with writable=true.
    pub fn wake(&mut self) -> io::Result<StatusResponse> {
        // Always send the 0x0D write: it is the keepalive that stops the
        // device USB-suspending between polls. The payload echoes the
        // standby mode the device itself just reported, so keepalive
        // never clobbers a user-configured Delayed/Instant back to Off;
        // only a device that did not answer at all gets the Off wake.
        let before = self.status();
        let mode = standby_mode_byte(before.standby);
        let report = crate::command::encode_set_standby(self.device.transport(), mode)
            .map(|reports| reports.into_iter().next().map(|r| r.bytes))
            .ok()
            .flatten()
            .unwrap_or_else(|| {
                match self.device.transport() {
                    Transport::Bluetooth => vec![0x02, 0x5a, 0xa5, 0x0d, 0x03, 0x00, 0x10],
                    Transport::Usb => vec![0x5a, 0xa5, 0x0d, 0x03, 0x00, 0x10],
                }
            });
        let mut padded = report;
        padded.resize(
            if self.device.transport() == Transport::Bluetooth { 25 } else { 31 },
            0,
        );
        self.input.write_all(&padded)?;
        self.input.flush()?;
        // A just-woken device needs a moment to process the wake write;
        // an already-awake device (it just answered the status read
        // above) answers the next command immediately.
        if !before.connected {
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(before)
    }

    pub fn status(&mut self) -> StatusResponse {
        read_status(&mut self.input, self.device.model(), self.device.transport(), STATUS_TIMEOUT)
    }

    pub fn query_rgb_power(&mut self) -> Result<bool, String> {
        let report = crate::command::encode_get_rgb_power(self.device.transport());
        self.input.write_all(&report.bytes).map_err(|error| error.to_string())?;
        self.input.flush().map_err(|error| error.to_string())?;
        let started = Instant::now();
        let mut raw = [0u8; 33];
        while started.elapsed() < STATUS_TIMEOUT {
            match self.input.read(&mut raw) {
                Ok(length) => {
                    if let Ok(frame) = protocol::parse_frame(&raw[..length], self.device.transport()) {
                        if frame.command() == 0x45 {
                            return frame.payload().first().copied().map(|value| value != 0)
                                .ok_or_else(|| "RGB power readback payload was empty".to_string());
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(2)),
                Err(error) => return Err(error.to_string()),
            }
        }
        Err("timed out waiting for RGB power readback".to_string())
    }

    /// Send reports and require a positive ACK for each command.
    pub fn execute_reports(&mut self, reports: &[Report]) -> io::Result<()> {
        self.execute_reports_with_ack_timeout(reports, STATUS_TIMEOUT)
    }

    /// Write reports without requiring HID ACKs. The realtime 0x21
    /// command is applied by USB firmware without an ACK (observed
    /// live: the target echo reaches the requested RPM while every
    /// 0x21 waits out the ACK timeout); callers confirm such commands
    /// semantically via status readback instead of treating the
    /// missing ACK as failure.
    pub fn execute_reports_unacked(&mut self, reports: &[Report]) -> io::Result<()> {
        for report in reports {
            self.input.write_all(&report.bytes)?;
            self.input.flush()?;
            thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    pub fn execute_reports_with_ack_timeout(
        &mut self,
        reports: &[Report],
        ack_timeout: Duration,
    ) -> io::Result<()> {
        for report in reports {
            self.input.write_all(&report.bytes)?;
            self.input.flush()?;
            thread::sleep(Duration::from_millis(5));
            wait_for_ack_timeout(
                &mut self.input,
                self.device.transport(),
                report.command(self.device.transport()),
                ack_timeout,
            )?;
        }
        Ok(())
    }

    /// Effect reports carry the command at index 3 on both transports
    /// (USB: [0, 0x5a, 0xa5, cmd, ..], Bluetooth: [0x02, 0x5a, 0xa5, cmd, ..]).
    fn execute_rgb_reports(&mut self, reports: &[Report]) -> io::Result<()> {
        for report in reports {
            self.input.write_all(&report.bytes)?;
            self.input.flush()?;
            thread::sleep(Duration::from_millis(5));
            wait_for_ack_timeout(
                &mut self.input,
                self.device.transport(),
                report.bytes[3],
                RGB_ACK_TIMEOUT,
            )?;
        }
        Ok(())
    }
}

/// Shared guarded open for snapshots and command execution. Never accepts an
/// IPC-supplied path, creates/truncates a file, or follows a final symlink.
pub(crate) fn open_endpoint(device: &Device, writable: bool) -> io::Result<File> {
    // Linux flags; std also applies CLOEXEC. NOCTTY prevents acquiring a
    // controlling terminal if a node is replaced during discovery.
    const O_NONBLOCK: i32 = 0x800;
    const O_NOFOLLOW: i32 = 0x20000;
    const O_NOCTTY: i32 = 0x100;
    let input = OpenOptions::new().read(true).write(writable)
        .custom_flags(O_NONBLOCK | O_NOFOLLOW | O_NOCTTY).open(device.path())?;
    if !input.metadata()?.file_type().is_char_device() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not a hidraw character device"));
    }
    // Reuse discovery's identity validation for both access modes.
    if !device::discover()?.contains(device) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "device disappeared"));
    }
    Ok(input)
}

fn ack_is_positive(command: u8, payload: &[u8]) -> bool {
    payload == [1] || (command == 0x23 && payload == [3])
}

#[cfg(test)]
fn wait_for_ack(input: &mut impl Read, transport: Transport, command: u8) -> io::Result<()> {
    wait_for_ack_timeout(input, transport, command, STATUS_TIMEOUT)
}

fn wait_for_ack_timeout(
    input: &mut impl Read,
    transport: Transport,
    command: u8,
    timeout: Duration,
) -> io::Result<()> {
    let started = Instant::now();
    let mut report = [0u8; 33];
    while started.elapsed() < timeout {
        match input.read(&mut report) {
            Ok(length) => {
                if let Ok(frame) = protocol::parse_frame(&report[..length], transport) {
                    if frame.command() == command {
                        if ack_is_positive(command, frame.payload()) {
                            return Ok(());
                        }
                        let payload = frame.payload().iter().map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().join(" ");
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("negative HID ACK command 0x{command:02x}, payload [{payload}]"),
                        ));
                    }
                }
            }
            Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
            Err(error) => return Err(error),
        }
        thread::sleep(Duration::from_millis(5).min(timeout.saturating_sub(started.elapsed())));
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "missing HID ACK"))
}

fn read_status(
    input: &mut impl Read, model: &'static str, transport: Transport, timeout: Duration,
) -> StatusResponse {
    let started = Instant::now();
    // One extra byte prevents an oversized report from being accepted as a
    // valid truncated report. Reads are individual HID reports, not a stream
    // to concatenate into a valid frame.
    let mut report = [0u8; 33];
    while started.elapsed() < timeout {
        match input.read(&mut report) {
            Ok(0) => break,
            Ok(length) => {
                if let Ok(status) = StatusResponse::from_report(&report[..length], model, transport) {
                    return status;
                }
            }
            Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
            Err(_) => break,
        }
        // Bound even malformed-report floods and interruptions by the same
        // deadline, without spinning or extending it on each incoming frame.
        thread::sleep(Duration::from_millis(5).min(timeout.saturating_sub(started.elapsed())));
    }
    StatusResponse::disconnected()
}

/// Rediscover for each snapshot; never retain a previous connected response.
/// Only the first USB-first endpoint is tried; no fallback opens on failure.
/// This read-only access independently of how many devices are present.
fn snapshot_from_discovery(devices: io::Result<Vec<Device>>) -> StatusResponse {
    let devices = match devices {
        Ok(devices) if !devices.is_empty() => devices,
        _ => return StatusResponse::disconnected(),
    };
    let device = &devices[0];
    let mut session = match Session::open(device.clone()) {
        Ok(s) => s,
        Err(_) => return StatusResponse::disconnected(),
    };
    session.status()
}

/// Wake the device and read a status snapshot.
/// Discovers, opens writable, sends SetStandby(Off), waits 50ms, then reads status.
/// Returns disconnected status on any discovery/open/wake/read failure.
fn require_bs2pro_model(model: &str) -> Result<(), String> {
    if model == "BS2 Pro" { Ok(()) } else { Err("experimental RGB effects support only BS2 Pro".into()) }
}

/// Outcome of an RGB mutation attempt. `NotSent` is raised only before the
/// first lighting write, so the Owner can reject the request without
/// disturbing cooling state or Host Auto. Anything at or after the first
/// write is `Failed` and follows the uncertain-outcome path.
#[derive(Debug, PartialEq, Eq)]
pub enum RgbError {
    NotSent(String),
    Failed(String),
}

impl std::fmt::Display for RgbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RgbError::NotSent(message) | RgbError::Failed(message) => f.write_str(message),
        }
    }
}

impl From<RgbError> for crate::operations::ExecuteError {
    fn from(error: RgbError) -> Self {
        match error {
            RgbError::NotSent(message) => crate::operations::ExecuteError::NotSent(message),
            RgbError::Failed(message) => crate::operations::ExecuteError::Failed(message),
        }
    }
}

/// Observable cooling mode that a lighting command must leave untouched.
/// Smart carries no target: the firmware curve chooses it. A fixed gear is
/// identified by its stored gear slot and target RPM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CoolingBaseline {
    Smart,
    FixedGear {
        gear_index: Option<u8>,
        target_rpm: u16,
    },
}

fn cooling_baseline(status: &StatusResponse) -> Option<CoolingBaseline> {
    if !status.connected || status.current_rpm.unwrap_or(0) == 0 {
        return None;
    }
    if status.smart_mode == Some(true) {
        // Smart carries no daemon target: the firmware curve chooses it,
        // and the reported target can be zero before the first tick Set.
        return Some(CoolingBaseline::Smart);
    }
    if status.fixed_gear
        && status.smart_mode == Some(false)
        && status.target_rpm.unwrap_or(0) > 0
    {
        return Some(CoolingBaseline::FixedGear {
            gear_index: status.gear_index,
            target_rpm: status.target_rpm.unwrap_or(0),
        });
    }
    None
}

fn baseline_matches(baseline: CoolingBaseline, status: &StatusResponse) -> bool {
    match baseline {
        CoolingBaseline::Smart => status.connected && status.smart_mode == Some(true),
        CoolingBaseline::FixedGear {
            gear_index,
            target_rpm,
        } => {
            status.connected
                && status.fixed_gear
                && status.smart_mode == Some(false)
                && status.target_rpm == Some(target_rpm)
                && gear_index.is_none_or(|gear| status.gear_index == Some(gear))
        }
    }
}

fn restore_cooling(
    session: &mut Session,
    baseline: CoolingBaseline,
    supply_limit: u16,
) -> Result<StatusResponse, String> {
    let transport = session.device.transport();
    match baseline {
        CoolingBaseline::Smart => finish_command_with(
            session,
            &crate::command::encode_set_automatic(transport),
            |status| status.smart_mode == Some(true),
        ),
        CoolingBaseline::FixedGear {
            gear_index,
            target_rpm,
        } => {
            let gear = match gear_index {
                Some(0) => crate::command::Gear::Quiet,
                Some(2) => crate::command::Gear::Strong,
                Some(3) => crate::command::Gear::Overclock,
                _ => crate::command::Gear::Standard,
            };
            let reports =
                crate::command::encode_set_gear(transport, gear, target_rpm, supply_limit)
                    .map_err(|error| error.to_string())?;
            finish_command_with(session, &reports, |status| {
                baseline_matches(baseline, status)
            })
        }
    }
}

/// The strip/effect write must not change the observable cooling mode. If
/// the firmware flipped it, restore the baseline once on this session and
/// verify; a mode that cannot be restored is a failed mutation. This
/// proves the mode afterwards, never the absence of a transient RPM dip
/// during the lighting write itself.
fn preserve_cooling(
    session: &mut Session,
    baseline: CoolingBaseline,
    after: StatusResponse,
) -> Result<StatusResponse, String> {
    if baseline_matches(baseline, &after) {
        return Ok(after);
    }
    let supply_limit = after.supply_max_rpm.unwrap_or(4000);
    let restored = restore_cooling(session, baseline, supply_limit)?;
    if baseline_matches(baseline, &restored) {
        Ok(restored)
    } else {
        Err("cooling mode changed by RGB command and could not be restored".into())
    }
}

fn prepare_command_session(session: &mut Session) -> Result<StatusResponse, String> {
    let wake_status = session.wake().map_err(|error| error.to_string())?;
    // Wake already read the status to echo the standby mode; reuse it as
    // the pre-command snapshot when the device was already awake instead
    // of paying a second bounded wait for the same report.
    let before = if wake_status.connected {
        wake_status
    } else {
        session.status()
    };
    if !before.connected {
        return Err("device did not return status after wake".to_string());
    }
    Ok(before)
}

fn confirm_status<F>(session: &mut Session, expected: F) -> Result<StatusResponse, String>
where
    F: Fn(&StatusResponse) -> bool,
{
    // Status notifications arrive independently of command ACKs. A single
    // immediate read can land between reports, so retry bounded readback only;
    // never replay the HID mutation. The predicate checks semantic state, not
    // merely transport connectivity.
    for attempt in 0..5 {
        let after = session.status();
        if after.connected && expected(&after) {
            return Ok(after);
        }
        if attempt < 4 {
            thread::sleep(Duration::from_millis(50));
        }
    }
    Err("command not confirmed by status readback".to_string())
}

fn finish_command_with<F>(session: &mut Session, reports: &[Report], expected: F) -> Result<StatusResponse, String>
where
    F: Fn(&StatusResponse) -> bool,
{
    session.execute_reports(reports).map_err(|error| error.to_string())?;
    confirm_status(session, expected)
}

fn finish_command_with_unacked<F>(session: &mut Session, reports: &[Report], expected: F) -> Result<StatusResponse, String>
where
    F: Fn(&StatusResponse) -> bool,
{
    session.execute_reports_unacked(reports).map_err(|error| error.to_string())?;
    confirm_status(session, expected)
}

fn finish_command(session: &mut Session, reports: &[Report]) -> Result<StatusResponse, String> {
    finish_command_with(session, reports, |status| status.connected)
}

/// Map a reported standby mode back to its 0x0D payload byte; unknown or
/// unreported modes wake as Off.
fn standby_mode_byte(standby: Option<&str>) -> u8 {
    match standby {
        Some("instant") => 1,
        Some("delayed") => 2,
        _ => 0,
    }
}

pub fn execute_set_gear(
    session: &mut Session,
    gear: crate::command::Gear,
    rpm: u16,
) -> Result<StatusResponse, String> {
    let before = prepare_command_session(session)?;
    let limit = before.supply_max_rpm.ok_or_else(|| "supply is undecided".to_string())?;
    let reports = crate::command::encode_set_gear(session.device.transport(), gear, rpm, limit)
        .map_err(|error| error.to_string())?;
    finish_command_with(session, &reports, |status| {
        status.fixed_gear && status.smart_mode == Some(false)
    })
}

struct RgbEffectPlans {
    usb: Vec<Report>,
    bluetooth: Vec<Report>,
}

impl RgbEffectPlans {
    fn for_transport(&self, transport: Transport) -> &[Report] {
        match transport {
            Transport::Usb => &self.usb,
            Transport::Bluetooth => &self.bluetooth,
        }
    }
}

fn make_rgb_effect_plans(preset: &Preset) -> Result<RgbEffectPlans, String> {
    if preset.led_count != 6 {
        return Err("experimental RGB effect must use exactly six LEDs".into());
    }
    let buffer = rgb_presets::encode(preset);
    if buffer.len() != 186 {
        return Err("experimental RGB effect codec did not produce 186 bytes".into());
    }
    let usb = crate::command::plan_rgb_effect(Transport::Usb, &buffer)
        .map_err(|error| error.to_string())?;
    let bluetooth = crate::command::plan_rgb_effect(Transport::Bluetooth, &buffer)
        .map_err(|error| error.to_string())?;
    Ok(RgbEffectPlans { usb, bluetooth })
}

fn execute_rgb_effect_with_plans<F>(
    preset: Preset,
    execute: F,
) -> Result<StatusResponse, RgbError>
where
    F: FnOnce(RgbEffectPlans) -> Result<StatusResponse, RgbError>,
{
    // Validation and both transport plans are pure and complete before
    // discovery. Plan failures happen before any write, so they are NotSent.
    let plans = make_rgb_effect_plans(&preset).map_err(RgbError::NotSent)?;
    execute(plans)
}

/// Experimental Windows-renderer upload. ACKs and cooling snapshots do not
/// establish endpoint equivalence, effect readback, or transient safety.
pub fn execute_set_rgb_effect(
    session: &mut Session,
    preset: Preset,
) -> Result<StatusResponse, RgbError> {
    execute_rgb_effect_with_plans(preset, |plans| {
        // Reject unsupported models before any write.
        require_bs2pro_model(session.device.model()).map_err(RgbError::NotSent)?;
        let reports = plans.for_transport(session.device.transport());
        let wake_status = session
            .wake()
            .map_err(|error| RgbError::NotSent(error.to_string()))?;
        // Reuse wake's own status read as the cooling baseline when the
        // device was already awake; only a just-woken device needs a
        // fresh post-wake snapshot. A lighting write can leave the
        // firmware reporting a transient RPM dip for a few hundred
        // milliseconds, so a missing baseline is retried with fresh
        // reads (never writes) before refusing the mutation.
        let mut before = if wake_status.connected {
            wake_status
        } else {
            session.status()
        };
        let mut attempts = 0;
        while cooling_baseline(&before).is_none() && attempts < 4 {
            attempts += 1;
            std::thread::sleep(Duration::from_millis(120));
            before = session.status();
        }
        let baseline = cooling_baseline(&before).ok_or_else(|| {
            RgbError::NotSent("cooling state must be confirmed before RGB mutation".into())
        })?;
        // Power the strip on first: an uploaded effect is only observable
        // while the strip is powered, and the official app drives strip
        // power separately from the effect config. The cooling baseline
        // check afterwards restores the mode if this write flips it.
        let power = crate::command::encode_set_rgb_power(session.device.transport(), true);
        // Every report requires a positive ACK. Any failure returns without replay.
        let mut upload = session.execute_reports_with_ack_timeout(&power, RGB_ACK_TIMEOUT);
        if upload.is_err() {
            // Power-on is idempotent: when the firmware is busy (just
            // after a gear commit or a previous upload) its ACK can
            // outlast the timeout even though the write landed. One
            // retry after a short pause usually lands; cooling is
            // still verified against the baseline below either way.
            std::thread::sleep(Duration::from_millis(300));
            upload = session.execute_reports_with_ack_timeout(&power, RGB_ACK_TIMEOUT);
        }
        if upload.is_ok() {
            upload = session.execute_rgb_reports(reports);
        }
        if let Err(error) = upload {
            // A lost ACK (e.g. firmware still busy committing the previous
            // upload during rapid preset changes) only endangers cooling
            // if the mode actually flipped. Verify against the baseline —
            // restoring it if needed: cooling confirmed unchanged means
            // the lighting outcome is uncertain but Host Auto and the
            // Owner gate stay intact; only an unconfirmed cooling state
            // is a hard failure that poisons the Owner.
            let after = session.status();
            return match preserve_cooling(session, baseline, after) {
                Ok(_) => Err(RgbError::NotSent(format!(
                    "RGB upload failed ({error}) but cooling mode confirmed unchanged"
                ))),
                Err(_) => Err(RgbError::Failed(error.to_string())),
            };
        }
        let after = session.status();
        preserve_cooling(session, baseline, after).map_err(RgbError::Failed)
    })
}

pub fn execute_set_rgb_power(
    session: &mut Session,
    enabled: bool,
) -> Result<StatusResponse, RgbError> {
    let before = prepare_command_session(session).map_err(RgbError::NotSent)?;
    let baseline = cooling_baseline(&before).ok_or_else(|| {
        RgbError::NotSent("cooling state must be confirmed before RGB mutation".into())
    })?;
    let reports = crate::command::encode_set_rgb_power(session.device.transport(), enabled);
    let status = finish_command(session, &reports).map_err(RgbError::Failed)?;
    // Cooling safety first: put the pre-command mode back if 0x46 flipped
    // it, then confirm the strip flag itself.
    let mut confirmed =
        preserve_cooling(session, baseline, status).map_err(RgbError::Failed)?;
    let strip_on = session.query_rgb_power().map_err(RgbError::Failed)?;
    if strip_on != enabled {
        return Err(RgbError::Failed(
            "RGB command ACKed but strip power readback mismatched".into(),
        ));
    }
    confirmed.strip_on = Some(strip_on);
    Ok(confirmed)
}

/// Query the strip power flag on the persistent session (used once at
/// daemon startup to seed the reported strip state).
pub fn query_strip_power(session: &mut Session) -> Option<bool> {
    let _ = session.wake().ok()?;
    session.query_rgb_power().ok()
}

pub fn execute_set_standby(session: &mut Session, mode: u8) -> Result<StatusResponse, String> {
    prepare_command_session(session)?;
    let reports = crate::command::encode_set_standby(session.device.transport(), mode)
        .map_err(|error| error.to_string())?;
    let target = match mode {
        0 => "off",
        1 => "instant",
        _ => "delayed",
    };
    finish_command_with(session, &reports, |status| status.standby == Some(target))
}

pub fn execute_set_automatic(session: &mut Session) -> Result<StatusResponse, String> {
    prepare_command_session(session)?;
    let reports = crate::command::encode_set_automatic(session.device.transport());
    finish_command_with(session, &reports, |status| status.smart_mode == Some(true))
}

pub fn execute_set_manual(session: &mut Session, rpm: u16) -> Result<StatusResponse, String> {
    let before = prepare_command_session(session)?;
    let limit = before.supply_max_rpm.ok_or_else(|| "supply is undecided".to_string())?;
    let reports = crate::command::encode_set_manual(session.device.transport(), rpm, limit)
        .map_err(|error| error.to_string())?;
    // USB firmware applies 0x21 without ACKing it, so confirmation is
    // the status readback echoing the requested target, not an ACK.
    finish_command_with_unacked(session, &reports, |status| {
        status.target_rpm == Some(rpm) && status.current_rpm.unwrap_or(0) > 0
    })
}

pub fn wake_and_status(session: &mut Session) -> StatusResponse {
    let wake_status = match session.wake() {
        Ok(status) => status,
        Err(_) => return StatusResponse::disconnected(),
    };
    // The 0x0D keepalive does not change fan fields: when the device was
    // already awake, the status wake read is the current snapshot and a
    // second bounded read would only wait for the same report again.
    if wake_status.connected {
        wake_status
    } else {
        session.status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Transport;
    use crate::protocol::{Gear, Mode, Standby, Supply};
    use serde_json::json;
    use std::collections::VecDeque;
    use std::io;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    const STATUS_TIMEOUT_TEST: Duration = Duration::from_millis(20);

    fn frame(transport: Transport, command: u8, payload: &[u8]) -> Vec<u8> {
        let mut bytes = match transport {
            Transport::Bluetooth => vec![1],
            Transport::Usb => vec![3],
        };
        let length = (payload.len() + 2) as u8;
        bytes.extend_from_slice(&[0x5a, 0xa5, command, length]);
        bytes.extend_from_slice(payload);
        let checksum_start = 3;
        bytes.push(bytes[checksum_start..].iter().fold(0u8, |s, b| s.wrapping_add(*b)));
        bytes.resize(if transport == Transport::Usb { 32 } else { 25 }, 0);
        bytes
    }

    fn status(transport: Transport, supply: u8, mode: u8, gear: u8, rpm: u16) -> Vec<u8> {
        let [lo, hi] = rpm.to_le_bytes();
        frame(transport, 0xef, &[supply << 5 | gear << 1, mode, 0, lo, hi, lo, hi, 0, 0, 0, 0])
    }

    fn report(transport: Transport, supply: u8, mode: u8, gear: u8, rpm: u16) -> Vec<u8> {
        let [lo, hi] = rpm.to_le_bytes();
        frame(transport, 0xef, &[supply << 5 | gear << 1, mode, 0, lo, hi, lo, hi, 0, 0, 0, 0])
    }

    struct Reports(VecDeque<io::Result<Vec<u8>>>);

    impl Read for Reports {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let bytes = self.0.pop_front().unwrap_or_else(|| Err(io::ErrorKind::WouldBlock.into()))?;
            out[..bytes.len()].copy_from_slice(&bytes);
            Ok(bytes.len())
        }
    }

    fn idle() -> io::Result<Vec<u8>> { Err(io::ErrorKind::WouldBlock.into()) }

    fn disconnected() -> StatusResponse {
        StatusResponse {
            reply: "status",
            model: "",
            connected: false,
            current_rpm: None,
            target_rpm: None,
            smart_mode: Some(false),
            fixed_gear: false,
            gear_index: None,
            standby: None,
            asleep: None,
            manual: Some(false),
            manual_rpm: None,
            supply: None,
            supply_max_rpm: None,
            transport: None,
            lighting: None,
            strip_on: None,
            revision: 0,
            demands: Vec::new(),
        }
    }

    #[test]
    fn invalid_rgb_effect_is_rejected_before_any_device_operation() {
        let operations = std::cell::Cell::new(0);
        let invalid = Preset {
            effect: rgb_presets::Effect::Rainbow,
            brightness: 50,
            speed: 500,
            led_count: 5,
            colors: vec![rgb_presets::Rgb { red: 255, green: 255, blue: 255 }],
        };
        let result = execute_rgb_effect_with_plans(invalid, |_| {
            operations.set(operations.get() + 1); // represents discover/open/wake/write
            Ok(StatusResponse::disconnected())
        });
        assert!(result.is_err());
        assert_eq!(operations.get(), 0, "invalid effect reached device operations");
    }

    #[test]
    fn cooling_baseline_accepts_smart_and_fixed_gear_with_positive_rpm_only() {
        let mut status = StatusResponse::disconnected();
        status.connected = true;
        status.fixed_gear = true;
        status.smart_mode = Some(false);
        status.gear_index = Some(2);
        status.target_rpm = Some(2400);
        status.current_rpm = Some(2400);
        assert_eq!(
            cooling_baseline(&status),
            Some(CoolingBaseline::FixedGear {
                gear_index: Some(2),
                target_rpm: 2400
            })
        );
        status.current_rpm = Some(0);
        assert_eq!(cooling_baseline(&status), None);
        status.current_rpm = Some(2400);
        status.target_rpm = Some(0);
        assert_eq!(cooling_baseline(&status), None);
        status.target_rpm = Some(2400);
        status.smart_mode = Some(true);
        status.fixed_gear = false;
        assert_eq!(cooling_baseline(&status), Some(CoolingBaseline::Smart));
        // Smart carries no daemon target: a zero reported target (before
        // the first tick Set) must not refuse the baseline.
        status.target_rpm = Some(0);
        assert_eq!(cooling_baseline(&status), Some(CoolingBaseline::Smart));
        status.target_rpm = Some(2400);
        status.smart_mode = Some(false);
        assert_eq!(cooling_baseline(&status), None);
        status.smart_mode = Some(true);
        status.connected = false;
        assert_eq!(cooling_baseline(&status), None);
    }

    #[test]
    fn baseline_matches_requires_the_same_observable_cooling_mode() {
        let smart = CoolingBaseline::Smart;
        let mut status = StatusResponse::disconnected();
        status.connected = true;
        status.smart_mode = Some(true);
        status.target_rpm = Some(1900);
        status.current_rpm = Some(1900);
        assert!(baseline_matches(smart, &status));
        // The firmware curve may choose a new target in Smart mode.
        status.target_rpm = Some(2300);
        assert!(baseline_matches(smart, &status));
        status.smart_mode = Some(false);
        status.fixed_gear = true;
        assert!(!baseline_matches(smart, &status));

        let fixed = CoolingBaseline::FixedGear {
            gear_index: Some(1),
            target_rpm: 2400,
        };
        let mut fixed_status = StatusResponse::disconnected();
        fixed_status.connected = true;
        fixed_status.fixed_gear = true;
        fixed_status.smart_mode = Some(false);
        fixed_status.gear_index = Some(1);
        fixed_status.target_rpm = Some(2400);
        fixed_status.current_rpm = Some(2400);
        assert!(baseline_matches(fixed, &fixed_status));
        fixed_status.target_rpm = Some(2100);
        assert!(!baseline_matches(fixed, &fixed_status));
        fixed_status.target_rpm = Some(2400);
        fixed_status.gear_index = Some(3);
        assert!(!baseline_matches(fixed, &fixed_status));
        fixed_status.gear_index = Some(1);
        fixed_status.smart_mode = Some(true);
        fixed_status.fixed_gear = false;
        assert!(!baseline_matches(fixed, &fixed_status));
    }

    #[test]
    fn experimental_effect_model_gate_and_synthetic_ack_failures_are_closed() {
        assert!(require_bs2pro_model("BS2 Pro").is_ok());
        for model in ["BS2", "BS3", "BS3 Pro", ""] {
            assert!(require_bs2pro_model(model).is_err(), "accepted {model:?}");
        }
        for transport in [Transport::Usb, Transport::Bluetooth] {
            let positive = frame(transport, 0x47, &[1]);
            let mut input = Reports(VecDeque::from([Ok(positive)]));
            assert!(wait_for_ack_timeout(&mut input, transport, 0x47, Duration::from_millis(5)).is_ok());

            let negative = frame(transport, 0x47, &[2]);
            let mut input = Reports(VecDeque::from([Ok(negative)]));
            assert!(wait_for_ack_timeout(&mut input, transport, 0x47, Duration::from_millis(5)).is_err());

            let mut input = Reports(VecDeque::new());
            assert_eq!(wait_for_ack_timeout(&mut input, transport, 0x47, Duration::from_millis(5)).unwrap_err().kind(), io::ErrorKind::TimedOut);
        }
    }

    #[test]
    fn accepts_realtime_mode_ack_and_rejects_other_non_success_payloads() {
        assert!(ack_is_positive(0x23, &[1]));
        assert!(ack_is_positive(0x23, &[3]));
        assert!(!ack_is_positive(0x21, &[3]));
        assert!(!ack_is_positive(0x23, &[2]));
    }

    #[test]
    fn set_manual_confirms_by_status_when_usb_realtime_ack_is_missing() {
        // Live USB firmware applies the realtime 0x21 command but never
        // ACKs it; requiring the ACK made every Auto tick fail with
        // "missing HID ACK" until Auto failed closed to Manual.
        use std::os::unix::io::{FromRawFd, IntoRawFd};
        use std::os::unix::net::UnixStream;

        let (session_end, peer) = UnixStream::pair().unwrap();
        session_end.set_nonblocking(true).unwrap();
        let mut session = Session {
            device: Device {
                path: PathBuf::from("/nonexistent"),
                model: "BS2 Pro",
                transport: Transport::Usb,
            },
            input: unsafe { File::from_raw_fd(session_end.into_raw_fd()) },
        };
        // Scripted peer (stream socketpair framed like hidraw reports by
        // pacing): prepare/wake status, the 0x23 ACK, then a status
        // readback echoing the realtime target. No 0x21 ACK ever comes.
        let peer_thread = std::thread::spawn(move || {
            let mut peer = peer;
            for frame_bytes in [
                status(Transport::Usb, 3, 1, 1, 1700),
                frame(Transport::Usb, 0x23, &[3]),
                status(Transport::Usb, 3, 1, 1, 1820),
            ] {
                peer.write_all(&frame_bytes).unwrap();
                std::thread::sleep(Duration::from_millis(60));
            }
            std::thread::sleep(Duration::from_secs(2));
        });
        let result = execute_set_manual(&mut session, 1820);
        let _ = peer_thread.join();
        let after = result.expect("status readback confirms the realtime target");
        assert_eq!(after.target_rpm, Some(1820));
        assert!(after.current_rpm.unwrap_or(0) > 0);
    }

    #[test]
    fn standby_mode_byte_maps_reported_modes() {
        assert_eq!(standby_mode_byte(Some("off")), 0);
        assert_eq!(standby_mode_byte(Some("instant")), 1);
        assert_eq!(standby_mode_byte(Some("delayed")), 2);
        assert_eq!(standby_mode_byte(Some("unknown")), 0);
        assert_eq!(standby_mode_byte(None), 0);
    }

    #[test]
    fn synthetic_reports_map_exact_json_without_inventing_policy() {
        for transport in [Transport::Usb, Transport::Bluetooth] {
            for supply in [0, 1, 2, 3] {
                for mode in [0, 1] {
                    let mut reports = vec![
                        Ok(status(transport, supply, mode, 1, 1700)),
                        Ok(status(transport, supply, mode, 1, 1700)),
                    ];
                    let mut input = Reports(VecDeque::from(reports.drain(..).collect::<Vec<_>>()));
                    let status = read_status(&mut input, "BS2 Pro", transport, Duration::from_millis(20));
                    let wire = match supply {
                        0 => None,
                        1 => Some("low"),
                        2 => Some("medium"),
                        3 => Some("full"),
                        _ => None,
                    };
                    assert_eq!(status.connected, true);
                    assert_eq!(status.model, "BS2 Pro");
                    assert_eq!(status.transport, Some(transport));
                    assert_eq!(status.supply, wire);
                    assert_eq!(status.smart_mode, Some(mode == 1));
                    assert_eq!(status.fixed_gear, mode == 0);
                    assert_eq!(status.manual, Some(false));
                    assert_eq!(status.standby, Some("off"));
                    assert_eq!(status.asleep, Some(false));
                    assert_eq!(status.current_rpm, Some(1700));
                    assert_eq!(status.target_rpm, Some(1700));
                }
            }
        }
    }

    #[test]
    fn rgb_effect_plans_select_reports_per_transport() {
        let plans = RgbEffectPlans {
            usb: vec![crate::command::Report { bytes: vec![1] }],
            bluetooth: vec![crate::command::Report { bytes: vec![2] }],
        };
        assert_eq!(plans.for_transport(Transport::Usb)[0].bytes, vec![1]);
        assert_eq!(plans.for_transport(Transport::Bluetooth)[0].bytes, vec![2]);
    }

    #[test]
    fn simulated_rgb_ack_and_readback_can_coexist_with_stopped_cooling() {
        // Diagnostic dry run only: the fake stream does not open or command a device.
        // It verifies why the strip flag alone cannot establish cooling safety.
        for transport in [Transport::Usb, Transport::Bluetooth] {
            let mut input = Reports(VecDeque::from([
                Ok(status(transport, 2, 0, 1, 2400)), // fixed gear before RGB
                Ok(frame(transport, 0x46, &[1])),     // positive RGB setter ACK
                Ok(status(transport, 2, 1, 1, 0)),    // firmware enters realtime, target 0
                Ok(frame(transport, 0x45, &[1])),     // strip power still reads ON
                Ok(frame(transport, 0x26, &[1])),     // positive recovery ACK
                Ok(status(transport, 2, 0, 1, 2400)), // fixed gear restored
            ]));
            let before = read_status(&mut input, "BS2 Pro", transport, STATUS_TIMEOUT_TEST);
            assert!(before.fixed_gear);
            assert_eq!(before.target_rpm, Some(2400));

            let rgb = crate::command::encode_set_rgb_power(transport, true);
            assert_eq!(rgb[0].command(transport), 0x46);
            wait_for_ack(&mut input, transport, 0x46).unwrap();
            let after = read_status(&mut input, "BS2 Pro", transport, STATUS_TIMEOUT_TEST);
            let mut raw = [0u8; 33];
            let length = input.read(&mut raw).unwrap();
            let strip = protocol::parse_frame(&raw[..length], transport).unwrap();
            assert_eq!(strip.command(), 0x45);
            assert_eq!(strip.payload(), &[1]);
            assert_eq!(after.smart_mode, Some(true));
            assert_eq!(after.target_rpm, Some(0));
            assert_ne!(after.smart_mode, before.smart_mode);

            let recovery = crate::command::encode_set_gear(
                transport,
                crate::command::Gear::Standard,
                2400,
                before.supply_max_rpm.unwrap(),
            )
            .unwrap();
            assert_eq!(recovery[0].command(transport), 0x26);
            wait_for_ack(&mut input, transport, 0x26).unwrap();
            let restored = read_status(&mut input, "BS2 Pro", transport, STATUS_TIMEOUT_TEST);
            assert!(restored.fixed_gear);
            assert_eq!(restored.smart_mode, Some(false));
            assert_eq!(restored.target_rpm, Some(2400));
        }
    }

    #[test]
    fn skips_invalid_reports_but_never_reuses_a_connected_snapshot() {
        let bytes = report(Transport::Bluetooth, 3, 1, 1, 1700);
        let mut corrupt = bytes.clone();
        corrupt[16] ^= 1;
        assert!(StatusResponse::from_report(&corrupt, "BS3 Pro", Transport::Bluetooth).is_err());
        let mut input = Reports(VecDeque::from([
            Ok(vec![0; 7]), Ok(corrupt), Ok(bytes.clone()), Ok(vec![]),
        ]));
        let timeout = Duration::from_millis(20);
        assert_eq!(serde_json::to_value(read_status(&mut input, "BS3 Pro", Transport::Bluetooth, timeout)).unwrap(),
            serde_json::to_value(StatusResponse::from_report(&bytes, "BS3 Pro", Transport::Bluetooth).unwrap()).unwrap());
        assert_eq!(serde_json::to_value(read_status(&mut input, "BS3 Pro", Transport::Bluetooth, timeout)).unwrap(), serde_json::to_value(disconnected()).unwrap());
    }

    #[test]
    fn read_errors_eof_and_silence_fail_closed_with_bounded_wait() {
        for error in [io::ErrorKind::PermissionDenied, io::ErrorKind::NotFound] {
            let mut input = Reports(VecDeque::from([Err(error.into())]));
            assert_eq!(read_status(&mut input, "BS3 Pro", Transport::Usb, Duration::from_millis(20)), disconnected());
        }
        let timeout = Duration::from_millis(15);
        let started = Instant::now();
        let mut input = Reports(VecDeque::from([idle()]));
        assert_eq!(read_status(&mut input, "BS3 Pro", Transport::Usb, Duration::from_millis(15)), disconnected());
        assert!(started.elapsed() >= Duration::from_millis(15));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn nonblocking_input_and_invalid_report_flood_share_a_fixed_deadline() {
        let bytes = report(Transport::Bluetooth, 3, 1, 1, 1700);
        let mut input = Reports(VecDeque::from([
            Ok(vec![0; 7]), Ok(bytes.clone()), Ok(vec![0; 7]), Ok(bytes),
        ]));
        let timeout = Duration::from_millis(20);
        let started = Instant::now();
        assert_eq!(read_status(&mut input, "BS3 Pro", Transport::Bluetooth, Duration::from_millis(20)).connected, true);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn no_device_or_discovery_failure_preserves_disconnected_response() {
        assert_eq!(snapshot_from_discovery(Ok(Vec::new())), disconnected());
        assert_eq!(snapshot_from_discovery(Err(io::ErrorKind::NotFound.into())), disconnected());
    }

    #[test]
    fn session_rejects_missing_regular_and_symlink_nodes() {
        for path in ["/dev/null", "/etc/passwd", "/dev/hidraw100"] {
            let mut session = Session { device: Device { path: PathBuf::from(path), model: "BS2 Pro", transport: Transport::Usb }, input: File::open("/dev/null").unwrap() };
            assert!(!session.status().connected);
        }
    }
}