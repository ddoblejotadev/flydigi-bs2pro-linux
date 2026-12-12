//! Offline-only reproduction of the Windows renderer's RGB byte codec.
//! This encoder is not a device command and must never be invoked from user/device commands.
//! The native service's BS2 Pro transport and cooling behavior remain unverified.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Off,
    StaticSingle,
    Breathing,
    Wave,
    Rainbow,
    Flash,
    Streaming,
    StaticMulti,
    Rotation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    pub effect: Effect,
    pub brightness: u8,
    pub speed: u32,
    pub led_count: u8,
    pub colors: Vec<Rgb>,
}

const BLACK: Rgb = Rgb {
    red: 0,
    green: 0,
    blue: 0,
};
fn scaled(color: Rgb, factor: f64) -> Rgb {
    Rgb {
        red: ((color.red as f64 * factor).floor() as u16).min(255) as u8,
        green: ((color.green as f64 * factor).floor() as u16).min(255) as u8,
        blue: ((color.blue as f64 * factor).floor() as u16).min(255) as u8,
    }
}
fn rainbow(i: usize) -> Rgb {
    [
        Rgb {
            red: 255,
            green: 0,
            blue: 0,
        },
        Rgb {
            red: 255,
            green: 127,
            blue: 0,
        },
        Rgb {
            red: 255,
            green: 255,
            blue: 0,
        },
        Rgb {
            red: 0,
            green: 255,
            blue: 0,
        },
        Rgb {
            red: 0,
            green: 0,
            blue: 255,
        },
        Rgb {
            red: 75,
            green: 0,
            blue: 130,
        },
        Rgb {
            red: 148,
            green: 0,
            blue: 211,
        },
    ][i % 7]
}
fn streaming(i: usize) -> Rgb {
    [
        Rgb {
            red: 0,
            green: 0,
            blue: 255,
        },
        Rgb {
            red: 0,
            green: 127,
            blue: 127,
        },
        Rgb {
            red: 0,
            green: 255,
            blue: 0,
        },
        Rgb {
            red: 127,
            green: 127,
            blue: 0,
        },
        Rgb {
            red: 255,
            green: 0,
            blue: 0,
        },
        Rgb {
            red: 127,
            green: 0,
            blue: 127,
        },
    ][i % 6]
}

/// Frame colors ported from the service `ConvertFrameColor` (the path
/// `CoolerRepository.SetRgbConfig` actually uses): ten slots for each
/// outer LED index `e`; `t` is LoopEnd+1. Rainbow/Streamer tables match
/// the service helpers exactly.
fn kt(p: &Preset, e: usize, t: usize) -> [Rgb; 10] {
    let first = p.colors.first().copied().unwrap_or(BLACK);
    std::array::from_fn(|a| match p.effect {
        Effect::Off => BLACK,
        Effect::StaticSingle => first,
        Effect::Breathing => {
            if p.colors.is_empty() || a > p.colors.len() * 2 || a % 2 == 0 {
                BLACK
            } else {
                p.colors[(a / 2) % p.colors.len()]
            }
        }
        Effect::Wave => {
            if a >= t || t == 0 {
                BLACK
            } else {
                let idx = (a + e) % t;
                let half = (t / 2).max(1);
                let factor = if idx < half {
                    idx as f64 / half as f64
                } else {
                    (t - idx) as f64 / half as f64
                };
                scaled(first, factor)
            }
        }
        Effect::Rainbow if a < 7 => rainbow((a + e) % 7),
        Effect::Rainbow => BLACK,
        Effect::Flash => {
            if a % 2 == 0 {
                first
            } else {
                BLACK
            }
        }
        Effect::Streaming if a < 6 => streaming((a + e) % 6),
        Effect::Streaming => BLACK,
        Effect::StaticMulti => {
            if a != 0 || p.colors.is_empty() {
                BLACK
            } else {
                let count = p.colors.len().min(3);
                let i = e % 3;
                if i < count {
                    p.colors[i]
                } else {
                    BLACK
                }
            }
        }
        Effect::Rotation => {
            if e >= 6 {
                BLACK
            } else {
                p.colors
                    .iter()
                    .enumerate()
                    .find(|(i, _)| (6 + i - e) % 6 == a)
                    .map(|(_, c)| *c)
                    .unwrap_or(BLACK)
            }
        }
    })
}

/// Official per-effect defaults recovered from the service mapper
/// (`GetDefaultRgbConfig` / `InitializeAllEffectConfigs`): six LEDs.
/// Speeds are proto units (LoopTime = speed/10 in the conversion).
pub fn default_preset(effect: Effect) -> Preset {
    let rgb = |red: u8, green: u8, blue: u8| Rgb { red, green, blue };
    let (colors, brightness, speed) = match effect {
        Effect::Off => (vec![BLACK], 0, 0),
        Effect::StaticSingle => (vec![rgb(0, 116, 255)], 80, 0),
        Effect::Breathing => (vec![rgb(255, 255, 255)], 70, 30),
        Effect::Wave => (vec![rgb(0, 116, 255)], 80, 50),
        Effect::Rainbow => (vec![rgb(255, 0, 0)], 80, 50),
        Effect::Flash => (vec![rgb(255, 255, 255)], 80, 50),
        Effect::Streaming => (vec![rgb(255, 0, 0)], 80, 50),
        Effect::StaticMulti => {
            (vec![rgb(255, 0, 0), rgb(0, 255, 0), rgb(0, 0, 255)], 80, 0)
        }
        Effect::Rotation => {
            (vec![rgb(255, 0, 0), rgb(0, 255, 0), rgb(0, 0, 255)], 80, 50)
        }
    };
    Preset {
        effect,
        brightness,
        speed,
        led_count: 6,
        colors,
    }
}

/// Builds the firmware serialization `[Version(0,2), LoopStart=0, LoopEnd,
/// (11 - LoopTime) as u1, LightScale, ...RGB triplets]` exactly as
/// CoolerSdk `SerializeRgbConfig` writes it from the service conversion
/// (`ConvertToSdkRgbConfigFirmware`): LoopTime is 0 for static effects
/// and `max(1, min(255, speed/10))` for animated ones; Rotation's
/// LoopEnd is fixed at 5.
pub fn encode(p: &Preset) -> Vec<u8> {
    let mut variant = 0usize;
    let mut speed = (p.speed / 10).min(255) as u8;
    match p.effect {
        Effect::Off => {
            speed = 0;
        }
        Effect::StaticSingle | Effect::StaticMulti => {
            speed = 0;
        }
        Effect::Breathing => {
            variant = p.colors.len().saturating_mul(2).saturating_sub(1).min(9);
            speed = speed.max(1);
        }
        Effect::Wave => {
            variant = (p.led_count as usize).saturating_sub(1).min(9);
            speed = speed.max(1);
        }
        Effect::Rainbow => {
            variant = 6;
            speed = speed.max(1);
        }
        Effect::Flash => {
            variant = 1;
            speed = speed.max(1);
        }
        Effect::Streaming => {
            variant = 5;
            speed = speed.max(1);
        }
        Effect::Rotation => {
            variant = 5;
            speed = speed.max(1);
        }
    }
    let brightness = p.brightness.min(100);
    let loop_time_byte = 11u8.wrapping_sub(speed);
    let mut out = vec![0, 2, 0, variant as u8, loop_time_byte, brightness];
    for e in 0..p.led_count as usize {
        for c in kt(p, e, variant + 1) {
            out.extend_from_slice(&[c.red, c.green, c.blue]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config(effect: Effect, colors: &[Rgb], led_count: u8) -> Preset {
        Preset {
            effect,
            brightness: 50,
            speed: 500,
            led_count,
            colors: colors.to_vec(),
        }
    }
    #[test]
    fn effect_families_match_renderer_vectors() {
        let red = Rgb {
            red: 255,
            green: 0,
            blue: 0,
        };
        let blue = Rgb {
            red: 0,
            green: 0,
            blue: 255,
        };
        let cases = [
            (Effect::Off, vec![], 0, vec![0, 2, 0, 0, 11, 50]),
            (
                Effect::StaticSingle,
                vec![red],
                1,
                vec![
                    0, 2, 0, 0, 11, 50, 255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 255,
                    0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0,
                ],
            ),
            (
                Effect::Breathing,
                vec![red],
                1,
                vec![
                    // Service ConvertFrameColor: even slots black, odd slots
                    // colors[(slot/2) % count]; slots past 2*count black.
                    0, 2, 0, 1, 217, 50, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                ],
            ),
            (
                Effect::Wave,
                vec![red],
                1,
                vec![
                    0, 2, 0, 0, 217, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                    0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                ],
            ),
            (
                Effect::Rainbow,
                vec![],
                1,
                vec![
                    0, 2, 0, 6, 217, 50, 255, 0, 0, 255, 127, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255,
                    75, 0, 130, 148, 0, 211, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                ],
            ),
            (
                Effect::Flash,
                vec![red],
                1,
                vec![
                    0, 2, 0, 1, 217, 50, 255, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0,
                    255, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0,
                ],
            ),
            (
                Effect::Streaming,
                vec![],
                1,
                vec![
                    0, 2, 0, 5, 217, 50, 0, 0, 255, 0, 127, 127, 0, 255, 0, 127, 127, 0, 255, 0, 0,
                    127, 0, 127, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                ],
            ),
            (
                Effect::StaticMulti,
                vec![red, blue],
                2,
                vec![
                    0, 2, 0, 0, 11, 50, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                ],
            ),
            (
                Effect::Rotation,
                vec![red, blue],
                1,
                vec![
                    // Service ConvertFrameColor rotation chase: colors[i]
                    // lights LED e at slot a when (6 + i - e) % 6 == a.
                    0, 2, 0, 5, 217, 50, 255, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                ],
            ),
        ];
        for (effect, colors, led_count, expected) in cases {
            assert_eq!(
                encode(&config(effect, &colors, led_count)),
                expected,
                "{effect:?}"
            );
        }
    }
    #[test]
    fn official_defaults_per_effect() {
        // CoolerDataMapper GetDefaultRgbConfig / InitializeAllEffectConfigs.
        let statik = default_preset(Effect::StaticSingle);
        assert_eq!((statik.brightness, statik.speed, statik.led_count), (80, 0, 6));
        assert_eq!(
            statik.colors,
            [Rgb {
                red: 0,
                green: 116,
                blue: 255
            }]
        );
        let breathing = default_preset(Effect::Breathing);
        assert_eq!((breathing.brightness, breathing.speed), (70, 30));
        let wave = default_preset(Effect::Wave);
        assert_eq!((wave.brightness, wave.speed), (80, 50));
        assert_eq!(
            wave.colors,
            [Rgb {
                red: 0,
                green: 116,
                blue: 255
            }]
        );
        let flash = default_preset(Effect::Flash);
        assert_eq!(flash.speed, 50);
        assert_eq!(flash.colors.len(), 1);
        let multi = default_preset(Effect::StaticMulti);
        assert_eq!(multi.colors.len(), 3);
        assert_eq!(multi.speed, 0);
        let rotation = default_preset(Effect::Rotation);
        assert_eq!(rotation.colors.len(), 3);
        assert_eq!(rotation.speed, 50);
        assert_eq!(default_preset(Effect::Rainbow).speed, 50);
        assert_eq!(default_preset(Effect::Streaming).speed, 50);
    }
    #[test]
    fn firmware_header_matches_cooler_sdk_serialization() {
        // CoolerSdk SerializeRgbConfig writes Version=[0,2], LoopStart,
        // LoopEnd, (11 - LoopTime) as u1, LightScale, then RGB triplets;
        // the service conversion clamps LoopTime to 0 for static effects
        // and max(1, speed/10) for animated ones, LoopEnd=5 for Rotation.
        let red = Rgb {
            red: 255,
            green: 0,
            blue: 0,
        };
        let rainbow = encode(&config(Effect::Rainbow, &[], 6));
        assert_eq!(&rainbow[..6], &[0, 2, 0, 6, 217, 50]);
        let statik = encode(&config(Effect::StaticSingle, &[red], 6));
        assert_eq!(&statik[..6], &[0, 2, 0, 0, 11, 50]);
        let rotation = encode(&config(Effect::Rotation, &[red], 6));
        assert_eq!(&rotation[..6], &[0, 2, 0, 5, 217, 50]);
        assert_eq!(rainbow.len(), 186);
    }
    #[test]
    fn renderer_emits_ten_phase_shifted_slots_per_outer_led() {
        let p1 = config(Effect::Rainbow, &[], 1);
        assert_eq!(
            encode(&p1),
            vec![
                0, 2, 0, 6, 217, 50, 255, 0, 0, 255, 127, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255, 75,
                0, 130, 148, 0, 211, 0, 0, 0, 0, 0, 0, 0, 0, 0
            ]
        );
        let p2 = config(Effect::Rainbow, &[], 2);
        assert_eq!(
            encode(&p2),
            vec![
                0, 2, 0, 6, 217, 50, 255, 0, 0, 255, 127, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255, 75,
                0, 130, 148, 0, 211, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 127, 0, 255, 255, 0, 0, 255,
                0, 0, 0, 255, 75, 0, 130, 148, 0, 211, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
            ]
        );
    }
    #[test]
    fn documented_speed_brightness_and_led_boundaries() {
        let mut p = config(Effect::Rainbow, &[], 0);
        p.speed = 3000;
        p.brightness = 255;
        assert_eq!(encode(&p), vec![0, 2, 0, 6, 12, 100]);
        p.speed = 0;
        p.led_count = 1;
        assert_eq!(
            encode(&p),
            vec![
                0, 2, 0, 6, 10, 100, 255, 0, 0, 255, 127, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255, 75,
                0, 130, 148, 0, 211, 0, 0, 0, 0, 0, 0, 0, 0, 0
            ]
        );
    }
}
