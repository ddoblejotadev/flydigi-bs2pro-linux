//! Pure HID output command encoding.
//!
//! Encoders validate all host inputs before producing complete transport reports.
//! They do not open devices, write bytes, or update daemon state.

use crate::device::Transport;
use thiserror::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Gear {
    Quiet,
    Standard,
    Strong,
    Overclock,
}

impl Gear {
    fn index(self) -> u8 {
        match self {
            Self::Quiet => 0,
            Self::Standard => 1,
            Self::Strong => 2,
            Self::Overclock => 3,
        }
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum EncodeError {
    #[error("rpm must be between 500 and 4000")]
    RpmOutOfRange,
    #[error("rpm {rpm} exceeds supply limit {limit}")]
    SupplyLimit { rpm: u16, limit: u16 },
    #[error("standby mode {0} is invalid; expected 0 (off), 1 (instant), or 2 (delayed)")]
    InvalidStandby(u8),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Report {
    pub bytes: Vec<u8>,
}

impl Report {
    pub fn command(&self, transport: Transport) -> u8 {
        self.bytes[match transport {
            Transport::Bluetooth => 3,
            Transport::Usb => 2,
        }]
    }
}

pub fn encode_set_automatic(transport: Transport) -> Vec<Report> {
    vec![encode(transport, 0x23, &[])]
}

/// Set the firmware standby behaviour: 0=off (never sleep), 1=instant
/// (sleep immediately when stopped), 2=delayed (sleep after a delay).
pub fn encode_set_standby(transport: Transport, mode: u8) -> Result<Vec<Report>, EncodeError> {
    if mode > 2 {
        return Err(EncodeError::InvalidStandby(mode));
    }
    Ok(vec![encode(transport, 0x0d, &[mode])])
}

/// Query the six-LED side strip power flag.
pub fn encode_get_rgb_power(transport: Transport) -> Report {
    encode(transport, 0x45, &[])
}

/// Plan the renderer's indexed effect upload as Linux transport reports.
/// This is offline packet planning, not proof of endpoint equivalence.
pub fn plan_rgb_effect(transport: Transport, data: &[u8]) -> Result<Vec<Report>, RgbPlanError> {
    if data.len() != 186 {
        return Err(RgbPlanError::WrongBufferLength);
    }
    let encode = |command: u8, payload: &[u8]| match transport {
        Transport::Usb => encode_rgb_usb(command, payload),
        Transport::Bluetooth => encode_rgb_bt(command, payload),
    };
    let mut reports = vec![encode(0x41, &[])];
    for (chunk, bytes) in data.chunks(10).enumerate() {
        let mut payload = Vec::with_capacity(bytes.len() + 1);
        payload.push(chunk as u8);
        payload.extend_from_slice(bytes);
        reports.push(encode(0x47, &payload));
    }
    reports.push(encode(0x43, &[]));
    Ok(reports)
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum RgbPlanError {
    #[error("RGB effect buffer must be exactly 186 bytes")]
    WrongBufferLength,
}

/// Toggle the six-LED side strip. Firmware command 0x46 accepts only 0/1.
pub fn encode_set_rgb_power(transport: Transport, enabled: bool) -> Vec<Report> {
    vec![encode(transport, 0x46, &[u8::from(enabled)])]
}

pub fn encode_set_manual(
    transport: Transport,
    rpm: u16,
    supply_limit: u16,
) -> Result<Vec<Report>, EncodeError> {
    if !(500..=4000).contains(&rpm) {
        return Err(EncodeError::RpmOutOfRange);
    }
    if rpm > supply_limit {
        return Err(EncodeError::SupplyLimit {
            rpm,
            limit: supply_limit,
        });
    }
    Ok(vec![
        encode(transport, 0x23, &[]),
        encode(transport, 0x21, &[(rpm & 0xff) as u8, (rpm >> 8) as u8]),
    ])
}

/// Encode fixed-gear selection. The caller supplies fresh supply information;
/// no clamping is performed.
pub fn encode_set_gear(
    transport: Transport,
    gear: Gear,
    rpm: u16,
    supply_limit: u16,
) -> Result<Vec<Report>, EncodeError> {
    if !(500..=4000).contains(&rpm) {
        return Err(EncodeError::RpmOutOfRange);
    }
    if rpm > supply_limit {
        return Err(EncodeError::SupplyLimit {
            rpm,
            limit: supply_limit,
        });
    }
    // 0x26 selects the gear and exits realtime on the BS2 Pro. The separate
    // 0x24 entry command is rejected by this firmware with ACK payload 0x02.
    Ok(vec![encode(
        transport,
        0x26,
        &[gear.index(), (rpm & 0xff) as u8, (rpm >> 8) as u8],
    )])
}

// The original cooler SDK writes a 32-byte buffer with a zero report slot.
// Keep this experimental USB encoding separate from proven cooling commands.
fn encode_rgb_usb(command: u8, payload: &[u8]) -> Report {
    let mut bytes = vec![0, 0x5a, 0xa5, command, (payload.len() + 2) as u8];
    bytes.extend_from_slice(payload);
    let checksum = bytes[3..]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    bytes.push(checksum);
    bytes.resize(32, 0);
    Report { bytes }
}

/// Bluetooth RGB reports use the same generic BT framing as the proven
/// cooling commands (0x02 prefix, 25-byte report): the official SDK's
/// RGB factory builds transport-agnostic Prepare/Send/Complete
/// commands, and the transport layer applies this framing.
fn encode_rgb_bt(command: u8, payload: &[u8]) -> Report {
    let mut frame = vec![0x5a, 0xa5, command, (payload.len() + 2) as u8];
    frame.extend_from_slice(payload);
    let checksum = frame[2..]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    frame.push(checksum);
    let mut bytes = vec![0x02];
    bytes.extend_from_slice(&frame);
    bytes.resize(25, 0);
    Report { bytes }
}

fn encode(transport: Transport, command: u8, payload: &[u8]) -> Report {
    let length = (payload.len() + 2) as u8;
    let mut frame = vec![0x5a, 0xa5, command, length];
    frame.extend_from_slice(payload);
    let checksum = frame[2..]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    frame.push(checksum);

    let report_len = match transport {
        Transport::Bluetooth => 25,
        Transport::Usb => 31,
    };
    let mut bytes = if transport == Transport::Bluetooth {
        let mut prefixed = vec![0x02];
        prefixed.extend_from_slice(&frame);
        prefixed
    } else {
        frame
    };
    bytes.resize(report_len, 0);
    Report { bytes }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_standby_reports_match_flydigi_framing() {
        // 0x0D with payload mode: 0=off, 1=instant, 2=delayed.
        let usb = encode_set_standby(Transport::Usb, 2).unwrap();
        assert_eq!(usb.len(), 1);
        assert_eq!(usb[0].bytes.len(), 31);
        assert_eq!(&usb[0].bytes[..6], &[0x5a, 0xa5, 0x0d, 0x03, 0x02, 0x12]);
        assert_eq!(usb[0].command(Transport::Usb), 0x0d);
        let bt = encode_set_standby(Transport::Bluetooth, 1).unwrap();
        assert_eq!(bt[0].bytes.len(), 25);
        assert_eq!(&bt[0].bytes[..7], &[0x02, 0x5a, 0xa5, 0x0d, 0x03, 0x01, 0x11]);
        assert!(encode_set_standby(Transport::Usb, 3).is_err());
    }

    #[test]
    fn rgb_usb_reports_match_original_cooler_sdk_writer_bytes() {
        let reports = plan_rgb_effect(Transport::Usb, &[0x7a; 186]).unwrap();
        assert_eq!(reports.len(), 21);
        let mut prepare = vec![0; 32];
        prepare[..6].copy_from_slice(&[0, 0x5a, 0xa5, 0x41, 2, 0x43]);
        assert_eq!(reports[0].bytes, prepare);
        let mut first = vec![0; 32];
        first[..6].copy_from_slice(&[0, 0x5a, 0xa5, 0x47, 13, 0]);
        first[6..16].copy_from_slice(&[0x7a; 10]);
        first[16] = 0x18;
        assert_eq!(reports[1].bytes, first);
        let mut last = vec![0; 32];
        last[..6].copy_from_slice(&[0, 0x5a, 0xa5, 0x47, 9, 18]);
        last[6..12].copy_from_slice(&[0x7a; 6]);
        last[12] = 0x3e;
        assert_eq!(reports[19].bytes, last);
        let mut complete = vec![0; 32];
        complete[..6].copy_from_slice(&[0, 0x5a, 0xa5, 0x43, 2, 0x45]);
        assert_eq!(reports[20].bytes, complete);
        assert!(reports[1..20].iter().all(|report| report.bytes[3] == 0x47));
        for (index, report) in reports[1..20].iter().enumerate() {
            assert_eq!(report.bytes[5], index as u8);
        }
    }

    #[test]
    fn rgb_effect_plan_rejects_wrong_buffer_length() {
        assert_eq!(
            plan_rgb_effect(Transport::Usb, &[0; 185]),
            Err(RgbPlanError::WrongBufferLength)
        );
    }

    #[test]
    fn rgb_bluetooth_reports_use_generic_bt_framing() {
        let reports = plan_rgb_effect(Transport::Bluetooth, &[0x7a; 186]).unwrap();
        assert_eq!(reports.len(), 21);
        assert!(reports.iter().all(|report| report.bytes.len() == 25));
        let mut prepare = vec![0; 25];
        prepare[..6].copy_from_slice(&[0x02, 0x5a, 0xa5, 0x41, 2, 0x43]);
        assert_eq!(reports[0].bytes, prepare);
        let mut first = vec![0; 25];
        first[..6].copy_from_slice(&[0x02, 0x5a, 0xa5, 0x47, 13, 0]);
        first[6..16].copy_from_slice(&[0x7a; 10]);
        first[16] = 0x18;
        assert_eq!(reports[1].bytes, first);
        let mut last = vec![0; 25];
        last[..6].copy_from_slice(&[0x02, 0x5a, 0xa5, 0x47, 9, 18]);
        last[6..12].copy_from_slice(&[0x7a; 6]);
        last[12] = 0x3e;
        assert_eq!(reports[19].bytes, last);
        let mut complete = vec![0; 25];
        complete[..6].copy_from_slice(&[0x02, 0x5a, 0xa5, 0x43, 2, 0x45]);
        assert_eq!(reports[20].bytes, complete);
        assert!(reports[1..20].iter().all(|report| report.bytes[3] == 0x47));
    }

    #[test]
    fn encodes_official_gear_sequence_for_bluetooth() {
        let reports = encode_set_gear(Transport::Bluetooth, Gear::Strong, 3300, 3300).unwrap();
        assert_eq!(reports.len(), 1);
        assert_eq!(
            &reports[0].bytes[..10],
            &[2, 0x5a, 0xa5, 0x26, 0x05, 0x02, 0xe4, 0x0c, 0x1d, 0x00]
        );
        assert_eq!(reports[0].bytes.len(), 25);
    }

    #[test]
    fn encodes_rgb_power_toggle_for_bluetooth() {
        let reports = encode_set_rgb_power(Transport::Bluetooth, true);
        assert_eq!(
            &reports[0].bytes[..7],
            &[2, 0x5a, 0xa5, 0x46, 0x03, 0x01, 0x4a]
        );
        let off = encode_set_rgb_power(Transport::Bluetooth, false);
        assert_eq!(&off[0].bytes[..7], &[2, 0x5a, 0xa5, 0x46, 0x03, 0x00, 0x49]);
    }

    #[test]
    fn rejects_invalid_and_supply_limited_rpm_without_reports() {
        assert_eq!(
            encode_set_gear(Transport::Usb, Gear::Quiet, 499, 4000),
            Err(EncodeError::RpmOutOfRange)
        );
        assert_eq!(
            encode_set_gear(Transport::Usb, Gear::Quiet, 4001, 4000),
            Err(EncodeError::RpmOutOfRange)
        );
        assert_eq!(
            encode_set_gear(Transport::Usb, Gear::Strong, 3300, 2700),
            Err(EncodeError::SupplyLimit {
                rpm: 3300,
                limit: 2700
            })
        );
    }
}
