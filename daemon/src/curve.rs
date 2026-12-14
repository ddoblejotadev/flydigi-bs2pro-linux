//! Explicit provisional host-side cooling policy.
//! Values are based on the public THRM community baseline, not Flydigi defaults.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const HYSTERESIS_C: i32 = 2;

/// Generation marker for the bundled community curves. Bumping it makes
/// `load`/`load_active` regenerate a Quiet/Performance curve saved by an
/// older build instead of silently keeping the previous points; Custom
/// curves are user data and are never regenerated.
pub const COMMUNITY_SOURCE: &str = "community-thrm-provisional-v2";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CurvePoint {
    pub temp_c: i32,
    pub rpm: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CurvePolicy {
    pub source: String,
    pub preset: String,
    pub points: Vec<CurvePoint>,
    pub hysteresis_c: i32,
}

pub fn community_default(preset: &str) -> CurvePolicy {
    // v2 retune (moderate): the previous curves balanced the notebook at
    // ~52°C, which still felt warm. Both presets now reach the RPM that
    // previously balanced at 52°C (~1900 RPM) at a cooler temperature —
    // Performance at 45°C, Quiet at 50°C — by raising RPM in the 30–60°C
    // range. The top end is unchanged, so full speed still arrives at the
    // thermal ceiling. Quiet favors silence: lower RPM at every
    // temperature and a later ramp than Performance.
    // Performance (and the Custom fallback) keep the baseline shape.
    let points = if preset == "quiet" {
        vec![
            CurvePoint { temp_c: 30, rpm: 900 },
            CurvePoint { temp_c: 40, rpm: 1500 },
            CurvePoint { temp_c: 50, rpm: 1900 },
            CurvePoint { temp_c: 60, rpm: 2250 },
            CurvePoint { temp_c: 70, rpm: 2650 },
            CurvePoint { temp_c: 80, rpm: 3100 },
            CurvePoint { temp_c: 90, rpm: 3600 },
            CurvePoint { temp_c: 100, rpm: 4000 },
        ]
    } else {
        vec![
            CurvePoint { temp_c: 30, rpm: 1200 },
            CurvePoint { temp_c: 40, rpm: 1700 },
            CurvePoint { temp_c: 50, rpm: 2100 },
            CurvePoint { temp_c: 60, rpm: 2600 },
            CurvePoint { temp_c: 70, rpm: 3100 },
            CurvePoint { temp_c: 80, rpm: 3550 },
            CurvePoint { temp_c: 90, rpm: 4000 },
            CurvePoint { temp_c: 100, rpm: 4000 },
        ]
    };
    CurvePolicy {
        source: COMMUNITY_SOURCE.into(),
        preset: preset.into(),
        points,
        hysteresis_c: HYSTERESIS_C,
    }
}

/// Regenerate a saved community preset from a stale generation (see
/// `COMMUNITY_SOURCE`), preserving the preset name. Custom curves are
/// user data and pass through unchanged.
fn migrate_saved(policy: CurvePolicy) -> CurvePolicy {
    if policy.preset == "custom" || policy.source == COMMUNITY_SOURCE {
        policy
    } else {
        community_default(&policy.preset)
    }
}

pub fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("flydigi-bs2pro-linux").join("curve-policy.json")
}

pub fn load(preset: &str) -> CurvePolicy {
    fs::read(config_path()).ok()
        .and_then(|bytes| serde_json::from_slice::<CurvePolicy>(&bytes).ok())
        .filter(|policy| policy.points.len() == 8 && policy.preset == preset)
        .map(migrate_saved)
        .unwrap_or_else(|| community_default(preset))
}

/// Load the user-selected curve for the host-side Auto controller.
/// Unlike `load`, this does not force a requested preset and therefore preserves
/// the Quiet/Performance/Custom selection made by the GUI.
pub fn load_active() -> CurvePolicy {
    fs::read(config_path()).ok()
        .and_then(|bytes| serde_json::from_slice::<CurvePolicy>(&bytes).ok())
        .filter(|policy| policy.points.len() == 8)
        .map(migrate_saved)
        .unwrap_or_else(|| community_default("performance"))
}

pub fn save(policy: &CurvePolicy) -> std::io::Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
    let bytes = serde_json::to_vec_pretty(policy).map_err(std::io::Error::other)?;
    fs::write(path, bytes)
}

pub fn target_rpm(policy: &CurvePolicy, temp_c: i32, supply_max_rpm: u16) -> u16 {
    let points = &policy.points;
    if points.is_empty() { return 0; }
    let mut rpm = points[0].rpm as i32;
    if temp_c >= points[points.len() - 1].temp_c {
        rpm = points[points.len() - 1].rpm as i32;
    } else {
        for pair in points.windows(2) {
            if temp_c <= pair[1].temp_c {
                let left = &pair[0];
                let right = &pair[1];
                let span = (right.temp_c - left.temp_c).max(1);
                rpm = left.rpm as i32 + (right.rpm as i32 - left.rpm as i32)
                    * (temp_c - left.temp_c).clamp(0, span) / span;
                break;
            }
        }
    }
    rpm.clamp(500, supply_max_rpm as i32).try_into().unwrap_or(supply_max_rpm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baseline_has_eight_bounded_points() {
        let policy = community_default("performance");
        assert_eq!(policy.points.len(), 8);
        assert_eq!(target_rpm(&policy, 30, 4000), 1200);
        assert_eq!(target_rpm(&policy, 65, 4000), 2850);
        assert_eq!(target_rpm(&policy, 100, 2700), 2700);
    }

    #[test]
    fn moderate_presets_reach_previous_balance_rpm_at_cooler_temperatures() {
        // ~1900 RPM is the speed that held the notebook at 52°C under the
        // previous Performance curve. The retuned curves must reach that
        // same balance speed cooler: Performance at 45°C, Quiet at 50°C.
        let performance = community_default("performance");
        let quiet = community_default("quiet");
        assert_eq!(target_rpm(&performance, 45, 4000), 1900);
        assert_eq!(target_rpm(&quiet, 50, 4000), 1900);
    }

    #[test]
    fn quiet_curve_stays_below_performance_at_the_same_temperature() {
        // Selecting Quiet vs Performance must change the target RPM, not
        // just the preset name: Quiet favors silence with a later ramp.
        let quiet = community_default("quiet");
        let performance = community_default("performance");
        assert_eq!(quiet.points.len(), 8);
        for temp in [35, 45, 55, 65, 75] {
            assert!(
                target_rpm(&quiet, temp, 4000) < target_rpm(&performance, temp, 4000),
                "quiet not below performance at {temp}°C: {} vs {}",
                target_rpm(&quiet, temp, 4000),
                target_rpm(&performance, temp, 4000)
            );
        }
        // Both still reach full speed at the top and respect the supply cap.
        assert_eq!(target_rpm(&quiet, 100, 4000), 4000);
        assert_eq!(target_rpm(&quiet, 100, 2700), 2700);
    }

    #[test]
    fn stale_community_saved_curve_migrates_and_custom_is_preserved() {
        // A v1 saved Performance curve (old source, old points) must be
        // regenerated to the current default instead of shadowing it.
        let stale = CurvePolicy {
            source: "community-thrm-provisional".into(),
            preset: "performance".into(),
            points: vec![
                CurvePoint { temp_c: 30, rpm: 1000 },
                CurvePoint { temp_c: 40, rpm: 1400 },
                CurvePoint { temp_c: 50, rpm: 1800 },
                CurvePoint { temp_c: 60, rpm: 2300 },
                CurvePoint { temp_c: 70, rpm: 2900 },
                CurvePoint { temp_c: 80, rpm: 3500 },
                CurvePoint { temp_c: 90, rpm: 4000 },
                CurvePoint { temp_c: 100, rpm: 4000 },
            ],
            hysteresis_c: HYSTERESIS_C,
        };
        let migrated = migrate_saved(stale);
        assert_eq!(migrated.source, COMMUNITY_SOURCE);
        assert_eq!(migrated.points, community_default("performance").points);

        // A Custom curve is user data: it passes through untouched.
        let custom = CurvePolicy {
            source: "user-custom".into(),
            preset: "custom".into(),
            points: vec![CurvePoint { temp_c: 30, rpm: 800 }; 8],
            hysteresis_c: HYSTERESIS_C,
        };
        assert_eq!(migrate_saved(custom.clone()), custom);
    }
}
