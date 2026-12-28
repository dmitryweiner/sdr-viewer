//! A synthetic source: tones, bursts and keyed codes over Gaussian noise,
//! fully repeatable.

use std::sync::LazyLock;

use num_complex::Complex64;

use crate::rng::SplitMix64;
use crate::source::{Iq, Source, SourceError, SourceInfo};
use crate::{acars, pocsag, rds, rs41, vdl2};

/// A carrier at an absolute frequency, optionally switched on and off.
#[derive(Debug, Clone, PartialEq)]
pub struct Tone {
    pub freq_hz: f64,
    /// Power relative to full scale.
    pub level_dbfs: f32,
    pub gate: Option<Gate>,
}

/// On for `on_s` at the start of every `period_s`, silent for the rest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gate {
    pub period_s: f64,
    pub on_s: f64,
}

/// A carrier keyed on and off by a code, as a remote or a sensor sends:
/// from `first_s` into every `period_s`, on and off for each of `pulses`
/// in turn (seconds on, then off), each pulse rising and falling over
/// `edge_s`.
#[derive(Debug, Clone, PartialEq)]
pub struct Code {
    pub freq_hz: f64,
    pub level_dbfs: f32,
    pub first_s: f64,
    pub period_s: f64,
    pub pulses: Vec<(f64, f64)>,
    pub edge_s: f64,
}

/// A carrier frequency-modulated by a sound, as a radio amateur's packet
/// is sent: from `first_s` into every `period_s` for the sound's length,
/// each of its samples (at `sound_rate`, full scale ±1) moving the
/// carrier by up to `deviation_hz`; silent between.
#[derive(Debug, Clone, PartialEq)]
pub struct Fm {
    pub freq_hz: f64,
    pub level_dbfs: f32,
    pub first_s: f64,
    pub period_s: f64,
    pub sound: Vec<f32>,
    pub sound_rate: u32,
    pub deviation_hz: f64,
}

/// An APRS packet's sound, as direwolf's `gen_packets -r 24000` made it:
/// `N0CALL-9>APDW18,WIDE1-1:!4043.50N/07400.00W>090/027/A=000150
/// sdr-viewer demo` (a car in New York), 16-bit little-endian, its peaks
/// at 8191: the WAV `gen_packets -r 24000 -o FILE` writes of a file with
/// that line, without its 44 bytes of header.
const APRS_DEMO: &[u8] = include_bytes!("aprs-demo.s16");

impl Fm {
    /// The demo's APRS station, a car beaconing its position: ±3 kHz,
    /// as stations send.
    pub fn aprs_demo(freq_hz: f64, level_dbfs: f32, first_s: f64, period_s: f64) -> Self {
        let (pairs, _) = APRS_DEMO.as_chunks::<2>();
        let sound = pairs
            .iter()
            .map(|&pair| f32::from(i16::from_le_bytes(pair)) / 8191.0)
            .collect();
        Fm {
            freq_hz,
            level_dbfs,
            first_s,
            period_s,
            sound,
            sound_rate: 24_000,
            deviation_hz: 3_000.0,
        }
    }

    /// The demo's pager: an alphanumeric page to `DEMO_PAGER`, at 1200
    /// baud, ±4.5 kHz, as the network heard in Haifa sends.
    pub fn pocsag_demo(freq_hz: f64, level_dbfs: f32, first_s: f64, period_s: f64) -> Self {
        Fm {
            freq_hz,
            level_dbfs,
            first_s,
            period_s,
            sound: pocsag::sound(DEMO_PAGER.0, DEMO_PAGER.1),
            sound_rate: pocsag::BAUD,
            deviation_hz: 4_500.0,
        }
    }

    /// The demo's radiosonde, sending all the time: ±2.4 kHz, a frame a
    /// second.
    pub fn rs41_demo(freq_hz: f64, level_dbfs: f32) -> Self {
        // A degree of longitude there, metres.
        const DEGREE_M: f64 = 84_400.0;
        let (_, east, up) = DEMO_SONDE.velocity;
        let frames: Vec<_> = (0..DEMO_FLIGHT_S)
            .map(|second| {
                let flown = f64::from(second);
                rs41::frame(&rs41::Sonde {
                    number: DEMO_SONDE.number + second,
                    longitude: DEMO_SONDE.longitude + east * flown / DEGREE_M,
                    altitude_m: DEMO_SONDE.altitude_m + up * flown,
                    gps: (
                        DEMO_SONDE.gps.0,
                        DEMO_SONDE.gps.1 + 1_000 * u32::from(second),
                    ),
                    ..DEMO_SONDE
                })
            })
            .collect();
        Fm {
            freq_hz,
            level_dbfs,
            first_s: 0.0,
            period_s: f64::from(DEMO_FLIGHT_S),
            sound: rs41::sound(&frames),
            sound_rate: rs41::BAUD,
            deviation_hz: 2_400.0,
        }
    }

    /// A broadcast station sending RDS, all the time: ±75 kHz, its MPX
    /// one cycle of its groups, looped.
    pub fn rds(freq_hz: f64, level_dbfs: f32, mpx: Vec<f32>) -> Self {
        Fm {
            freq_hz,
            level_dbfs,
            first_s: 0.0,
            period_s: mpx.len() as f64 / f64::from(MPX_RATE),
            sound: mpx,
            sound_rate: MPX_RATE,
            deviation_hz: 75_000.0,
        }
    }
}

/// A carrier whose level and phase are given: from `first_s` into every
/// `period_s` for the samples' length, `level_dbfs` for a sample of 1,
/// straight lines between them; silent between.
#[derive(Debug, Clone, PartialEq)]
pub struct Baseband {
    pub freq_hz: f64,
    pub level_dbfs: f32,
    pub first_s: f64,
    pub period_s: f64,
    pub samples: Vec<Iq>,
    pub sample_rate: u32,
}

impl Baseband {
    /// The demo's aircraft on an ACARS channel, `DEMO_ACARS`: AM, 80% of
    /// the carrier.
    pub fn acars_demo(freq_hz: f64, level_dbfs: f32, first_s: f64, period_s: f64) -> Self {
        Baseband {
            freq_hz,
            level_dbfs,
            first_s,
            period_s,
            samples: (acars::sound(&DEMO_ACARS).into_iter())
                .map(|sound| Iq::new(1.0 + 0.8 * sound, 0.0))
                .collect(),
            sample_rate: acars::SOUND_RATE,
        }
    }
}

impl Baseband {
    /// The demo's aircraft on a VDL Mode 2 channel: `DEMO_VDL2`.
    pub fn vdl2_demo(freq_hz: f64, level_dbfs: f32, first_s: f64, period_s: f64) -> Self {
        let (aircraft, ground, block) = DEMO_VDL2;
        Baseband {
            freq_hz,
            level_dbfs,
            first_s,
            period_s,
            samples: vdl2::baseband(aircraft, ground, &block),
            sample_rate: vdl2::SAMPLE_RATE,
        }
    }
}

/// The demo's aircraft on VDL Mode 2, the ground station it speaks to, and
/// what it tells: by ACARS too, as most of what goes there is.
pub const DEMO_VDL2: (vdl2::Station, vdl2::Station, acars::Block) = (
    vdl2::Station::Aircraft(0x738DE0),
    vdl2::Station::Ground(0x104DE0),
    acars::Block {
        number: "M02A",
        text: "SDR-VIEWER DEMO: GATE 7 PLEASE",
        ..DEMO_ACARS
    },
);

/// What the demo's aircraft tells by ACARS.
pub const DEMO_ACARS: acars::Block = acars::Block {
    tail: "N738DE",
    flight: "ZZ0001",
    label: "5Z",
    number: "M01A",
    text: "SDR-VIEWER DEMO: ALL IS WELL",
};

/// The demo's radiosonde as its loop of `DEMO_FLIGHT_S` begins: 12 km
/// over New York, climbing 5 m/s in a wind of 20 m/s from the west.
pub const DEMO_SONDE: rs41::Sonde = rs41::Sonde {
    serial: "SDR00001",
    number: 3_000,
    latitude: 40.78,
    longitude: -73.95,
    altitude_m: 12_000.0,
    velocity: (0.0, 20.0, 5.0),
    gps: (2_450, 43_200_000),
};

/// The seconds of its flight, a frame each, before they come round.
const DEMO_FLIGHT_S: u16 = 20;

/// The demo pager's address and text.
pub const DEMO_PAGER: (u32, &str) = (1_234_567, "sdr-viewer demo page");

/// The rate of a station's MPX: a tenth of 2.4 MS/s.
pub const MPX_RATE: u32 = 240_000;

/// The demo's two broadcast stations, tuned to 100 MHz: one with a
/// RadioText, one with its name alone, as many stations send.
pub const DEMO_STATIONS: [(f64, rds::Station); 2] = [
    (
        99.6e6,
        rds::Station {
            pi: 0x4DE0,
            pty: 10,
            name: "SDR DEMO",
            radiotext: Some("sdr-viewer demo station"),
        },
    ),
    (
        100.4e6,
        rds::Station {
            pi: 0x4DE1,
            pty: 3,
            name: "SDR NEWS",
            radiotext: None,
        },
    ),
];

/// Their MPX, worked out once: a cycle is 400 000 samples each.
static DEMO_MPX: LazyLock<Vec<Vec<f32>>> = LazyLock::new(|| {
    (DEMO_STATIONS.iter())
        .map(|(_, station)| rds::mpx(station, MPX_RATE))
        .collect()
});

/// A remote's pulses rise and fall over this long, as a transmitter's
/// do: keyed hard, they would splash over a hundred kilohertz around it.
pub const CODE_EDGE_S: f64 = 20e-6;

/// A Mode S half microsecond: a pulse, or none.
const MODE_S_CHIP_S: f64 = 0.5e-6;

/// An EV1527 remote's unit: a short pulse; a long one is three.
pub const EV1527_UNIT_S: f64 = 464e-6;

/// An EV1527 remote sends its frame this many times a press.
const EV1527_FRAMES: usize = 5;

impl Code {
    /// An EV1527 remote (and its kin, the SC226x) pressed every
    /// `period_s`: its 24-bit `word` (a 20-bit id and 4 keys), the
    /// highest bit first, a one long and a zero short, each in four units;
    /// then a short pulse and 31 units of silence, the sync; the frame
    /// five times. `rtl_433` reads it as a "Generic-Remote".
    pub fn ev1527(freq_hz: f64, level_dbfs: f32, word: u32, first_s: f64, period_s: f64) -> Self {
        let unit = EV1527_UNIT_S;
        let bits = (0..24).rev().map(|bit| match (word >> bit) & 1 {
            1 => (3.0 * unit, unit),
            _ => (unit, 3.0 * unit),
        });
        let frame: Vec<(f64, f64)> = bits.chain([(unit, 31.0 * unit)]).collect();
        Code {
            freq_hz,
            level_dbfs,
            first_s,
            period_s,
            pulses: frame.repeat(EV1527_FRAMES),
            edge_s: CODE_EDGE_S,
        }
    }

    /// An aircraft's Mode S frames, `(seconds into the period, hex)`, in
    /// order, from `first_s` into every `period_s`: each its preamble
    /// (pulses at 0, 1, 3.5 and 4.5 us), then its bits, a one a pulse in
    /// the first half microsecond, a zero in the second; keyed hard, as a
    /// pulse is 0.5 us. ADS-B reads them.
    pub fn mode_s(
        freq_hz: f64,
        level_dbfs: f32,
        frames: &[(f64, &str)],
        first_s: f64,
        period_s: f64,
    ) -> Self {
        const PREAMBLE: [bool; 16] = [
            true, false, true, false, false, false, false, true, false, true, false, false, false,
            false, false, false,
        ];
        let mut pulses: Vec<(f64, f64)> = Vec::new();
        for (index, &(at, hex)) in frames.iter().enumerate() {
            let bits = (0..hex.len() * 4).map(|bit| {
                let digit = u8::from_str_radix(&hex[bit / 4..bit / 4 + 1], 16).unwrap_or(0);
                digit & (8 >> (bit % 4)) != 0
            });
            let data = bits.flat_map(|one| [one, !one]);
            let chips: Vec<bool> = PREAMBLE.into_iter().chain(data).collect();
            // A frame begins with a pulse: a new one, after the silence.
            pulses.push((0.0, 0.0));
            for (chip, &on) in chips.iter().enumerate() {
                let last = pulses.last_mut().expect("pushed above");
                match (on, chip > 0 && chips[chip - 1]) {
                    (true, true) | (true, false) if last.1 == 0.0 => last.0 += MODE_S_CHIP_S,
                    (true, _) => pulses.push((MODE_S_CHIP_S, 0.0)),
                    (false, _) => last.1 += MODE_S_CHIP_S,
                }
            }
            // Silent to the next frame, or to the first of the next period.
            let next = frames
                .get(index + 1)
                .map_or(frames[0].0 + period_s, |&(at, _)| at);
            let frame_s = chips.len() as f64 * MODE_S_CHIP_S;
            if let Some(last) = pulses.last_mut() {
                last.1 += next - at - frame_s;
            }
        }
        Code {
            freq_hz,
            level_dbfs,
            first_s: first_s + frames.first().map_or(0.0, |&(at, _)| at),
            period_s,
            pulses,
            edge_s: 0.0,
        }
    }
}

/// The demo's aircraft, Mode S address 738DE0: callsign DEMO1, 12 000 ft
/// over 40.75 N 73.98 W, New York (the even and the odd half of its
/// position, CPR-encoded at 17 bits as the decoder reads them), 250 kt
/// due east, level; four frames a second, at 0.6 s into it, 0.85, 1.1
/// and 1.35 (0.1 and 0.35 of the next).
const DEMO_AIRCRAFT: [(f64, &str); 4] = [
    (0.0, "8D738DE02010534FC60820DB7F95"),
    (0.25, "8D738DE05841832AAB8148123198"),
    (0.5, "8D738DE09900FB00200400F1C52D"),
    (0.75, "8D738DE0584186B6C3EA7FD3D65B"),
];

#[derive(Debug, Clone, PartialEq)]
pub struct GeneratorConfig {
    pub sample_rate: u32,
    pub center_hz: f64,
    /// Total noise power relative to full scale; `None` for no noise.
    pub noise_dbfs: Option<f32>,
    pub tones: Vec<Tone>,
    pub codes: Vec<Code>,
    pub fm: Vec<Fm>,
    pub baseband: Vec<Baseband>,
    pub seed: u64,
}

impl GeneratorConfig {
    /// The scene the app shows without hardware: noise, a steady carrier,
    /// a burst repeating every 2.04 s (the plan's periodicity example), a
    /// remote pressed every 7 s within the window `rtl_433` hears; tuned
    /// to 1090 MHz, an aircraft; tuned to 144.8 MHz, an APRS station
    /// beaconing every 10 s; tuned to 166.35 MHz, a pager paged every
    /// 10 s from 1.5 s; tuned to 405.3 MHz, a radiosonde; tuned to
    /// 131.725 MHz, an aircraft's ACARS every 10 s from 2 s; tuned to
    /// 136.975 MHz, one's VDL Mode 2 every 5 s from 1 s; tuned to 100 MHz, two broadcast stations sending
    /// RDS.
    pub fn demo() -> Self {
        GeneratorConfig {
            sample_rate: 2_400_000,
            center_hz: 433_920_000.0,
            noise_dbfs: Some(-60.0),
            tones: vec![
                Tone {
                    freq_hz: 433_500_000.0,
                    level_dbfs: -30.0,
                    gate: None,
                },
                Tone {
                    freq_hz: 434_200_000.0,
                    level_dbfs: -25.0,
                    gate: Some(Gate {
                        period_s: 2.04,
                        on_s: 0.3,
                    }),
                },
            ],
            codes: vec![
                Code::ev1527(433_950_000.0, -45.0, DEMO_REMOTE, 3.5, 7.0),
                Code::mode_s(1090e6, -30.0, &DEMO_AIRCRAFT, 0.6, 1.0),
            ],
            fm: [
                Fm::aprs_demo(144.8e6, -40.0, 2.5, 10.0),
                Fm::pocsag_demo(166.35e6, -40.0, 1.5, 10.0),
                Fm::rs41_demo(405.3e6, -40.0),
            ]
            .into_iter()
            .chain(
                DEMO_STATIONS
                    .iter()
                    .zip(DEMO_MPX.iter())
                    .map(|((freq_hz, _), mpx)| Fm::rds(*freq_hz, -30.0, mpx.clone())),
            )
            .collect(),
            baseband: vec![
                Baseband::acars_demo(131.725e6, -40.0, 2.0, 10.0),
                Baseband::vdl2_demo(136.975e6, -40.0, 1.0, 5.0),
            ],
            seed: 1,
        }
    }
}

/// The demo's remote: its id and the key pressed.
const DEMO_REMOTE: u32 = (0x5a3c6 << 4) | 0b0001;

pub struct Generator {
    config: GeneratorConfig,
    rng: SplitMix64,
    /// Index of the next sample: the generator's clock.
    index: u64,
    tones: Vec<ToneState>,
    fm: Vec<FmState>,
    baseband: Vec<BasebandState>,
    /// Gaussian values already scaled to the noise level; empty for no noise.
    noise: Vec<f32>,
}

/// A tone is a unit vector turned by a fixed angle every sample: one complex
/// multiplication instead of a sine and a cosine (on the CM4 the
/// trigonometry made the generator 70% of a core, `docs/hardware.md`).
struct ToneState {
    amplitude: f32,
    phasor: Complex64,
    /// The turn per sample at the current centre frequency.
    rotation: Complex64,
    /// Within the band received: a receiver's filters keep out what is
    /// beyond it, which sampling would otherwise fold into it.
    heard: bool,
    gate: Option<GateState>,
}

/// A sound's carrier, turned by the turn of the sound's sample it is at.
struct FmState {
    amplitude: f32,
    phasor: Complex64,
    /// The turn per sample for each of the sound's samples, at the
    /// current centre frequency.
    turns: Vec<Complex64>,
    heard: bool,
    /// In samples of the band: the period, where in it the sound starts,
    /// and where in it the next sample is.
    period: u64,
    first: u64,
    position: u64,
}

/// A carrier turned by a fixed angle, times the sample it is at.
struct BasebandState {
    amplitude: f32,
    phasor: Complex64,
    rotation: Complex64,
    heard: bool,
    /// As `FmState`'s.
    period: u64,
    first: u64,
    position: u64,
}

/// A gate counted in samples, so it is exact and needs no division: on
/// in each of `on`, ranges of the period in order.
struct GateState {
    period: u64,
    on: Vec<(u64, u64)>,
    position: u64,
    /// The first of `on` that does not end before `position`.
    next: usize,
    /// The carrier's rise at the start of each range, by the samples into
    /// it, and its fall at the end the same backwards; none for a burst
    /// keyed hard.
    ramp: Vec<f32>,
}

impl GateState {
    fn new(period: u64, on: Vec<(u64, u64)>, ramp: usize) -> Self {
        // A raised cosine, from near 0 to near 1.
        let ramp = (0..ramp)
            .map(|at| {
                let share = (at as f64 + 0.5) / ramp as f64;
                (0.5 - 0.5 * (std::f64::consts::PI * share).cos()) as f32
            })
            .collect();
        GateState {
            period,
            on,
            position: 0,
            next: 0,
            ramp,
        }
    }

    /// The carrier's amplitude for this sample, 0 when off; moves on to
    /// the next.
    fn step(&mut self) -> f32 {
        while self
            .on
            .get(self.next)
            .is_some_and(|&(_, end)| end <= self.position)
        {
            self.next += 1;
        }
        let gain = match self.on.get(self.next) {
            Some(&(start, end)) if start <= self.position => {
                let edge = (self.position - start).min(end - 1 - self.position);
                usize::try_from(edge)
                    .ok()
                    .and_then(|edge| self.ramp.get(edge))
                    .copied()
                    .unwrap_or(1.0)
            }
            _ => 0.0,
        };
        self.position += 1;
        if self.position == self.period {
            self.position = 0;
            self.next = 0;
        }
        gain
    }
}

/// Rounding makes a phasor's length drift; it is pulled back to 1 this often.
const RENORMALIZE_EVERY: u64 = 1024;

/// Size of the noise table, a power of two; 16 KiB fits the CM4's L1 cache.
const NOISE_TABLE: usize = 4096;

impl Generator {
    pub fn new(config: GeneratorConfig) -> Self {
        let rate = f64::from(config.sample_rate);
        let samples = |seconds: f64| (seconds * rate).round() as u64;
        let state = |level_dbfs: f32, gate| ToneState {
            amplitude: 10f32.powf(level_dbfs / 20.0),
            phasor: Complex64::new(1.0, 0.0),
            rotation: Complex64::new(1.0, 0.0),
            heard: true,
            gate,
        };
        let tones = config.tones.iter().map(|tone| {
            let gate = tone.gate.map(|gate| {
                let on = vec![(0, samples(gate.on_s))];
                GateState::new(samples(gate.period_s).max(1), on, 0)
            });
            state(tone.level_dbfs, gate)
        });
        let codes = config.codes.iter().map(|code| {
            let period = samples(code.period_s).max(1);
            let mut at = code.first_s;
            // Past the period's end a pulse comes round to its start, cut
            // in two where it crosses it.
            let mut on: Vec<(u64, u64)> = Vec::new();
            for &(on_s, off_s) in &code.pulses {
                let (start, end) = (samples(at), samples(at + on_s));
                let (from, to) = (start % period, start % period + (end - start));
                if to <= period {
                    on.push((from, to));
                } else {
                    on.extend([(from, period), (0, to - period)]);
                }
                at += on_s + off_s;
            }
            on.sort_unstable();
            let ramp = samples(code.edge_s) as usize;
            let gate = GateState::new(period, on, ramp);
            state(code.level_dbfs, Some(gate))
        });
        let tones = tones.chain(codes).collect();
        let fm = config
            .fm
            .iter()
            .map(|fm| {
                let period = samples(fm.period_s).max(1);
                FmState {
                    amplitude: 10f32.powf(fm.level_dbfs / 20.0),
                    phasor: Complex64::new(1.0, 0.0),
                    turns: Vec::new(),
                    heard: true,
                    period,
                    first: samples(fm.first_s) % period,
                    position: 0,
                }
            })
            .collect();
        let baseband = (config.baseband.iter())
            .map(|sent| {
                let period = samples(sent.period_s).max(1);
                BasebandState {
                    amplitude: 10f32.powf(sent.level_dbfs / 20.0),
                    phasor: Complex64::new(1.0, 0.0),
                    rotation: Complex64::new(1.0, 0.0),
                    heard: true,
                    period,
                    first: samples(sent.first_s) % period,
                    position: 0,
                }
            })
            .collect();
        let mut rng = SplitMix64::new(config.seed);
        let noise = config
            .noise_dbfs
            .map_or_else(Vec::new, |db| noise_table(&mut rng, db));
        let mut generator = Generator {
            rng,
            index: 0,
            tones,
            fm,
            baseband,
            noise,
            config,
        };
        generator.update_rotations();
        generator
    }

    fn update_rotations(&mut self) {
        let rate = f64::from(self.config.sample_rate);
        let tones = self.config.tones.iter().map(|tone| tone.freq_hz);
        let codes = self.config.codes.iter().map(|code| code.freq_hz);
        for (state, freq_hz) in self.tones.iter_mut().zip(tones.chain(codes)) {
            let offset = freq_hz - self.config.center_hz;
            let step = std::f64::consts::TAU * offset / rate;
            state.rotation = Complex64::from_polar(1.0, step);
            state.heard = offset.abs() < rate / 2.0;
        }
        for (state, sent) in self.baseband.iter_mut().zip(&self.config.baseband) {
            let offset = sent.freq_hz - self.config.center_hz;
            state.rotation = Complex64::from_polar(1.0, std::f64::consts::TAU * offset / rate);
            state.heard = offset.abs() < rate / 2.0;
        }
        for (state, fm) in self.fm.iter_mut().zip(&self.config.fm) {
            let offset = fm.freq_hz - self.config.center_hz;
            state.heard = offset.abs() < rate / 2.0;
            state.turns = match state.heard {
                true => (fm.sound.iter())
                    .map(|&sound| {
                        let hz = offset + fm.deviation_hz * f64::from(sound);
                        Complex64::from_polar(1.0, std::f64::consts::TAU * hz / rate)
                    })
                    .collect(),
                false => Vec::new(),
            };
        }
    }

    fn next_sample(&mut self) -> Iq {
        let renormalize = self.index.is_multiple_of(RENORMALIZE_EVERY);
        let mut sample = Iq::new(0.0, 0.0);
        for tone in &mut self.tones {
            let gain = tone.gate.as_mut().map_or(1.0, GateState::step);
            // A carrier beyond the band costs no turning: its phase is
            // nobody's until it is tuned to.
            if !tone.heard {
                continue;
            }
            if renormalize {
                tone.phasor /= tone.phasor.norm();
            }
            if gain > 0.0 {
                let phasor = Iq::new(tone.phasor.re as f32, tone.phasor.im as f32);
                sample += phasor * (tone.amplitude * gain);
            }
            tone.phasor *= tone.rotation;
        }
        let rate = u64::from(self.config.sample_rate);
        for (fm, config) in self.fm.iter_mut().zip(&self.config.fm) {
            let at = fm.position;
            fm.position = (fm.position + 1) % fm.period;
            let Some(into) = at.checked_sub(fm.first) else {
                continue;
            };
            let sound = into * u64::from(config.sound_rate) / rate;
            // Beyond the band its turns are none.
            let Some(turn) = usize::try_from(sound).ok().and_then(|at| fm.turns.get(at)) else {
                continue;
            };
            if renormalize {
                fm.phasor /= fm.phasor.norm();
            }
            let phasor = Iq::new(fm.phasor.re as f32, fm.phasor.im as f32);
            sample += phasor * fm.amplitude;
            fm.phasor *= turn;
        }
        for (state, sent) in self.baseband.iter_mut().zip(&self.config.baseband) {
            let at = state.position;
            state.position = (state.position + 1) % state.period;
            let Some(into) = at.checked_sub(state.first).filter(|_| state.heard) else {
                continue;
            };
            let place = into as f64 * f64::from(sent.sample_rate) / rate as f64;
            let index = place as usize;
            let Some(&before) = sent.samples.get(index) else {
                continue;
            };
            let after = sent.samples.get(index + 1).copied().unwrap_or(before);
            let between = before + (after - before) * place.fract() as f32;
            if renormalize {
                state.phasor /= state.phasor.norm();
            }
            let phasor = Iq::new(state.phasor.re as f32, state.phasor.im as f32);
            sample += phasor * between * state.amplitude;
            state.phasor *= state.rotation;
        }
        if !self.noise.is_empty() {
            // One random word picks both values; the table is far shorter
            // than any FFT that will look at the noise is sensitive to.
            let bits = self.rng.next_u64();
            let i = self.noise[bits as usize % NOISE_TABLE];
            let q = self.noise[(bits >> 32) as usize % NOISE_TABLE];
            sample += Iq::new(i, q);
        }
        self.index += 1;
        sample
    }
}

/// Gaussian values with exactly zero mean, scaled so that I and Q drawn from
/// the table carry `noise_dbfs` of power between them.
fn noise_table(rng: &mut SplitMix64, noise_dbfs: f32) -> Vec<f32> {
    let mut values: Vec<f64> = (0..NOISE_TABLE / 2)
        .flat_map(|_| {
            let (a, b) = rng.next_gaussian_pair();
            [a, b]
        })
        .collect();
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    values.iter_mut().for_each(|v| *v -= mean);
    let variance = values.iter().map(|v| v * v).sum::<f64>() / n;
    // Complex noise: the power splits evenly between I and Q.
    let sigma = (10f64.powf(f64::from(noise_dbfs) / 10.0) / 2.0).sqrt();
    values
        .iter()
        .map(|v| (v * sigma / variance.sqrt()) as f32)
        .collect()
}

impl Source for Generator {
    fn info(&self) -> SourceInfo {
        SourceInfo {
            sample_rate: self.config.sample_rate,
            center_hz: self.config.center_hz,
            description: "generator".into(),
        }
    }

    fn read(&mut self, buf: &mut [Iq]) -> Result<usize, SourceError> {
        for sample in buf.iter_mut() {
            *sample = self.next_sample();
        }
        Ok(buf.len())
    }

    fn tune(&mut self, center_hz: f64) -> Result<(), SourceError> {
        // As a receiver has its tuner's lowest, or `[` walks below zero.
        if center_hz < f64::from(self.config.sample_rate) / 2.0 {
            return Err(SourceError::Unsupported("a band that reaches below 0 Hz"));
        }
        self.config.center_hz = center_hz;
        self.update_rotations();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 1_000_000;
    const CENTER: f64 = 100_000_000.0;

    fn config(noise_dbfs: Option<f32>, tones: Vec<Tone>) -> GeneratorConfig {
        GeneratorConfig {
            sample_rate: RATE,
            center_hz: CENTER,
            noise_dbfs,
            tones,
            codes: vec![],
            fm: vec![],
            baseband: vec![],
            seed: 42,
        }
    }

    #[test]
    fn a_band_that_reaches_below_zero_hertz_is_refused_and_the_old_one_stays() {
        let mut generator = Generator::new(config(None, vec![]));
        let half = f64::from(RATE) / 2.0;
        for center in [half - 1.0, 0.0, -2e6] {
            assert!(matches!(
                generator.tune(center),
                Err(SourceError::Unsupported("a band that reaches below 0 Hz"))
            ));
            assert_eq!(generator.info().center_hz, CENTER);
        }
        // The lowest band begins at 0 Hz.
        generator.tune(half).unwrap();
        assert_eq!(generator.info().center_hz, half);
    }

    #[test]
    fn a_sound_moves_its_carrier_by_its_deviation_while_it_plays() {
        // Half of full scale for 10 ms, every 50 ms from 20 ms on.
        let fm = Fm {
            freq_hz: CENTER + 10_000.0,
            level_dbfs: -20.0,
            first_s: 0.02,
            period_s: 0.05,
            sound: vec![0.5; 100],
            sound_rate: 10_000,
            deviation_hz: 2_000.0,
        };
        let mut generator = Generator::new(GeneratorConfig {
            fm: vec![fm],
            ..config(None, vec![])
        });
        let quiet = take(&mut generator, 20_000);
        assert_eq!(power(&quiet), 0.0);
        let playing = take(&mut generator, 10_000);
        assert!((frequency_offset(&playing) - 11_000.0).abs() < 1.0);
        assert!((power(&playing) - 0.01).abs() < 1e-4);
        assert_eq!(power(&take(&mut generator, 20_000)), 0.0);
        // Again 20 ms into the next period; beyond the band, nothing.
        assert_eq!(power(&take(&mut generator, 20_000)), 0.0);
        assert!((power(&take(&mut generator, 10_000)) - 0.01).abs() < 1e-4);
        generator.tune(CENTER + 2e6).unwrap();
        assert_eq!(power(&take(&mut generator, 50_000)), 0.0);
    }

    #[test]
    fn a_baseband_s_level_and_phase_are_its_carrier_s_while_it_is_sent() {
        let turned = Iq::new(0.0, 0.6);
        let sent = Baseband {
            freq_hz: CENTER + 10_000.0,
            level_dbfs: -20.0,
            first_s: 0.02,
            period_s: 0.05,
            samples: [vec![Iq::new(1.4, 0.0); 50], vec![turned; 50]].concat(),
            sample_rate: 10_000,
        };
        let mut generator = Generator::new(GeneratorConfig {
            baseband: vec![sent],
            ..config(None, vec![])
        });
        assert_eq!(power(&take(&mut generator, 20_000)), 0.0);
        // 0.14 of full scale, then 0.06; a straight line between them, for
        // one of the hundred samples.
        let up = take(&mut generator, 4_900);
        assert!((power(&up) - 0.14 * 0.14).abs() < 1e-5);
        assert!((frequency_offset(&up) - 10_000.0).abs() < 1.0);
        let line = take(&mut generator, 100);
        let down = take(&mut generator, 5_000);
        assert!((power(&down) - 0.06 * 0.06).abs() < 1e-5);
        // A quarter of a turn on from where the carrier would be: the 100
        // samples are a whole turn of it.
        let turn = (down[0] / up[4_800]).arg();
        assert!((turn - std::f32::consts::FRAC_PI_2).abs() < 1e-2, "{turn}");
        assert!(power(&line) < 0.14 * 0.14);
        assert_eq!(power(&take(&mut generator, 20_000)), 0.0);
        generator.tune(CENTER + 2e6).unwrap();
        assert_eq!(power(&take(&mut generator, 50_000)), 0.0);
    }

    #[test]
    fn the_demo_beacon_is_aprs_at_144_8_mhz() {
        let beacon = Fm::aprs_demo(144.8e6, -40.0, 2.5, 10.0);
        assert_eq!(beacon.sound_rate, 24_000);
        assert_eq!(beacon.sound.len(), 18_930);
        let peak = beacon.sound.iter().fold(0f32, |peak, s| peak.max(s.abs()));
        assert!((0.99..=1.0).contains(&peak), "{peak}");
        assert!(GeneratorConfig::demo().fm.contains(&beacon));
    }

    #[test]
    fn the_demo_pager_is_paged_at_166_35_mhz_every_10_s() {
        let pager = Fm::pocsag_demo(166.35e6, -40.0, 1.5, 10.0);
        assert_eq!(pager.sound_rate, 1200);
        // Two batches after the preamble: 0.94 s.
        assert_eq!(pager.sound.len(), 576 + 34 * 32);
        assert!(GeneratorConfig::demo().fm.contains(&pager));
    }

    #[test]
    fn the_demo_s_broadcast_stations_are_at_99_6_and_100_4_mhz() {
        let demo = GeneratorConfig::demo();
        let stations: Vec<&Fm> = demo
            .fm
            .iter()
            .filter(|fm| fm.deviation_hz == 75e3)
            .collect();
        let freqs: Vec<f64> = stations.iter().map(|fm| fm.freq_hz).collect();
        assert_eq!(freqs, [99.6e6, 100.4e6]);
        // A cycle of 19 groups, looped from the start.
        assert!((stations[0].period_s - 19.0 * 104.0 / rds::BIT_RATE).abs() < 1e-9);
        assert_eq!(stations[0].first_s, 0.0);
        // Tuned there: two carriers, ±75 kHz wide at most.
        let mut generator = Generator::new(GeneratorConfig {
            noise_dbfs: None,
            tones: vec![],
            codes: vec![],
            ..demo
        });
        generator.tune(100e6).unwrap();
        let samples = take(&mut generator, 240_000);
        let power = power(&samples);
        let expected = 2.0 * 10f64.powf(-3.0);
        assert!((power - expected).abs() < 1e-4, "{power}");
    }

    fn tone(freq_hz: f64, level_dbfs: f32) -> Tone {
        Tone {
            freq_hz,
            level_dbfs,
            gate: None,
        }
    }

    fn take(source: &mut impl Source, n: usize) -> Vec<Iq> {
        let mut buf = vec![Iq::new(0.0, 0.0); n];
        assert_eq!(source.read(&mut buf).unwrap(), n);
        buf
    }

    fn power(samples: &[Iq]) -> f64 {
        samples.iter().map(|s| s.norm_sqr() as f64).sum::<f64>() / samples.len() as f64
    }

    /// Mean phase step between neighbours, in hertz.
    fn frequency_offset(samples: &[Iq]) -> f64 {
        let sum: num_complex::Complex64 = samples
            .windows(2)
            .map(|w| {
                let d = w[1] * w[0].conj();
                num_complex::Complex64::new(d.re as f64, d.im as f64)
            })
            .sum();
        sum.arg() * RATE as f64 / std::f64::consts::TAU
    }

    #[test]
    fn reports_its_rate_and_centre() {
        let info = Generator::new(config(None, vec![])).info();
        assert_eq!(info.sample_rate, RATE);
        assert_eq!(info.center_hz, CENTER);
        assert_eq!(info.description, "generator");
    }

    #[test]
    fn a_tone_sits_at_its_offset_from_the_centre_with_its_power() {
        let mut generator = Generator::new(config(None, vec![tone(CENTER + 100_000.0, -20.0)]));
        let samples = take(&mut generator, 10_000);
        assert!((frequency_offset(&samples) - 100_000.0).abs() < 1.0);
        assert!((power(&samples) - 0.01).abs() < 1e-5);
    }

    #[test]
    fn a_tone_below_the_centre_has_a_negative_offset() {
        let mut generator = Generator::new(config(None, vec![tone(CENTER - 250_000.0, 0.0)]));
        let samples = take(&mut generator, 10_000);
        assert!((frequency_offset(&samples) + 250_000.0).abs() < 1.0);
    }

    #[test]
    fn noise_has_its_power_and_no_dc() {
        let mut generator = Generator::new(config(Some(-30.0), vec![]));
        let samples = take(&mut generator, 200_000);
        assert!((power(&samples) / 0.001 - 1.0).abs() < 0.02);
        let mean: Iq = samples.iter().sum::<Iq>() / samples.len() as f32;
        assert!(mean.norm() < 0.001);
    }

    #[test]
    fn the_same_seed_repeats_and_another_differs() {
        let a = take(&mut Generator::new(config(Some(-30.0), vec![])), 100);
        let b = take(&mut Generator::new(config(Some(-30.0), vec![])), 100);
        let mut other = config(Some(-30.0), vec![]);
        other.seed = 43;
        let c = take(&mut Generator::new(other), 100);
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn reading_in_pieces_gives_the_same_stream() {
        let cfg = config(Some(-40.0), vec![tone(CENTER + 12_345.0, -10.0)]);
        let whole = take(&mut Generator::new(cfg.clone()), 1000);
        let mut generator = Generator::new(cfg);
        let mut pieces = take(&mut generator, 300);
        pieces.extend(take(&mut generator, 700));
        assert_eq!(whole, pieces);
    }

    #[test]
    fn a_gated_tone_is_on_only_at_the_start_of_each_period() {
        let gate = Gate {
            period_s: 0.01,
            on_s: 0.002,
        };
        let gated = Tone {
            freq_hz: CENTER,
            level_dbfs: 0.0,
            gate: Some(gate),
        };
        let mut generator = Generator::new(config(None, vec![gated]));
        // 10 ms periods at 1 MS/s: on for samples 0..2000, off for 2000..10000.
        let samples = take(&mut generator, 25_000);
        let on = |i: usize| samples[i].norm() > 0.5;
        assert!(on(0) && on(1999));
        assert!(!on(2000) && !on(9999));
        assert!(on(10_000) && on(11_999));
        assert!(!on(12_000));
        assert!(on(20_000));
    }

    #[test]
    fn a_code_keys_its_carrier_pulse_by_pulse_from_its_first_moment_every_period() {
        let code = Code {
            freq_hz: CENTER,
            level_dbfs: 0.0,
            first_s: 0.001,
            period_s: 0.01,
            pulses: vec![(0.001, 0.0005), (0.002, 0.001)],
            edge_s: CODE_EDGE_S,
        };
        let mut config = config(None, vec![]);
        config.codes = vec![code];
        let mut generator = Generator::new(config);
        // At 1 MS/s: on for samples 1000..2000 and 2500..4500 of every
        // 10 000, rising and falling over 20 of them.
        let samples = take(&mut generator, 25_000);
        let level = |i: usize| samples[i].norm();
        for period in [0, 10_000, 20_000] {
            for (start, end) in [(1000, 2000), (2500, 4500)] {
                let (start, end) = (period + start, period + end);
                assert!((start + 20..end - 20).all(|i| (level(i) - 1.0).abs() < 1e-5));
                assert!(level(start) < 0.01 && level(end - 1) < 0.01);
                assert!((level(start + 10) - 0.5).abs() < 0.1);
            }
        }
        let on = |i: &usize| level(*i) > 0.0;
        let off = (0..1000).chain(2000..2500).chain(4500..11_000);
        assert_eq!(off.filter(on).count(), 0);
    }

    #[test]
    fn a_code_s_pulses_past_its_period_s_end_come_round_to_its_start() {
        // From 8 ms into every 10: on 8..9, 9.5..10.5 (round to 0..0.5) and
        // 11..12 (1..2).
        let code = Code {
            freq_hz: CENTER,
            level_dbfs: 0.0,
            first_s: 0.008,
            period_s: 0.01,
            pulses: vec![(0.001, 0.0005), (0.001, 0.0005), (0.001, 0.0)],
            edge_s: 0.0,
        };
        let mut config = config(None, vec![]);
        config.codes = vec![code];
        let samples = take(&mut Generator::new(config), 10_000);
        let on: Vec<bool> = samples.iter().map(|s| s.norm() > 0.5).collect();
        let runs = |from: usize, to: usize| on[from..to].iter().all(|&on| on);
        assert!(runs(0, 500) && runs(1_000, 2_000) && runs(8_000, 9_000) && runs(9_500, 10_000));
        let off = [(500, 1_000), (2_000, 8_000), (9_000, 9_500)];
        assert!(
            off.iter()
                .all(|&(from, to)| on[from..to].iter().all(|&on| !on))
        );
    }

    #[test]
    fn an_ev1527_code_is_its_word_in_long_and_short_pulses_with_a_sync_five_times() {
        let code = Code::ev1527(CENTER, -10.0, 0b1010_0000_0000_0000_0000_0011, 1.0, 10.0);
        let unit = EV1527_UNIT_S;
        let (one, zero, sync) = ((3.0 * unit, unit), (unit, 3.0 * unit), (unit, 31.0 * unit));
        let mut frame = vec![one, zero, one];
        frame.extend([zero; 19]);
        frame.extend([one, one, sync]);
        assert_eq!(code.pulses, frame.repeat(5));
        assert_eq!((code.first_s, code.period_s), (1.0, 10.0));
    }

    #[test]
    fn a_mode_s_frame_is_its_preamble_and_its_bits_in_half_microseconds() {
        // A frame of all ones but its parity: what matters is the start.
        let code = Code::mode_s(
            CENTER,
            0.0,
            &[(0.0, "8D4840D6202CC371C32CE0576098")],
            1.0,
            1.0,
        );
        let us = |count: f64| count * 1e-6;
        // 1010000101000000, then 8D: 1000 1101 as 10 01 01 01 10 10 01 10,
        // and 4 of 48: 0100 as 01 ...
        let expected = [
            (us(0.5), us(0.5)),
            (us(0.5), us(2.0)),
            (us(0.5), us(0.5)),
            (us(0.5), us(3.0)),
            (us(0.5), us(1.0)),
            (us(0.5), us(0.5)),
            (us(0.5), us(0.5)),
            (us(1.0), us(0.5)),
            (us(0.5), us(1.0)),
            (us(1.0), us(1.0)),
        ];
        for (got, want) in code.pulses.iter().zip(expected) {
            assert!(
                (got.0 - want.0).abs() < 1e-12 && (got.1 - want.1).abs() < 1e-12,
                "{got:?}"
            );
        }
        assert_eq!(code.edge_s, 0.0);
        // 240 half microseconds and the rest of the period silent.
        let total: f64 = code.pulses.iter().map(|(on, off)| on + off).sum();
        assert!((total - 1.0).abs() < 1e-9, "{total}");
    }

    #[test]
    fn the_demo_s_aircraft_says_it_again_every_second_at_1090_mhz() {
        let mut generator = Generator::new(GeneratorConfig::demo());
        take(&mut generator, 2_400_000);
        generator.tune(1090e6).unwrap();
        // Its frames come round every second: 0.6 and 0.85 s into it, and
        // 1.1 and 1.35 s, that is 0.1 and 0.35 s.
        let samples = take(&mut generator, 2_400_000);
        let start = samples.iter().position(|s| s.norm() > 0.02).unwrap();
        assert!(start.abs_diff(240_000) < 3, "{start}");
        let level = 10f32.powf(-30.0 / 20.0);
        assert!((samples[start].norm() - level).abs() < 0.005);
    }

    #[test]
    fn tuning_moves_the_offset_of_a_tone() {
        let mut generator = Generator::new(config(None, vec![tone(CENTER + 100_000.0, 0.0)]));
        generator.tune(CENTER + 150_000.0).unwrap();
        assert_eq!(generator.info().center_hz, CENTER + 150_000.0);
        let samples = take(&mut generator, 10_000);
        assert!((frequency_offset(&samples) + 50_000.0).abs() < 1.0);
    }

    #[test]
    fn a_tone_beyond_the_band_is_not_heard_until_it_is_tuned_to() {
        let far = CENTER + 1.5 * f64::from(RATE);
        let mut generator = Generator::new(config(None, vec![tone(far, 0.0)]));
        assert!(take(&mut generator, 1000).iter().all(|s| s.norm() == 0.0));
        generator.tune(far - 100_000.0).unwrap();
        let samples = take(&mut generator, 10_000);
        assert!((frequency_offset(&samples) - 100_000.0).abs() < 1.0);
    }

    #[test]
    fn a_tone_keeps_its_amplitude_and_frequency_over_a_long_run() {
        let mut generator = Generator::new(config(None, vec![tone(CENTER + 123_456.7, 0.0)]));
        let mut samples = Vec::new();
        for _ in 0..50 {
            samples = take(&mut generator, 100_000);
        }
        assert!(samples.iter().all(|s| (s.norm() - 1.0).abs() < 1e-5));
        assert!((frequency_offset(&samples) - 123_456.7).abs() < 0.1);
    }

    #[test]
    fn noise_is_white_and_i_is_independent_of_q() {
        let mut generator = Generator::new(config(Some(0.0), vec![]));
        let samples = take(&mut generator, 400_000);
        let n = samples.len() as f64;
        // Each of these is ~N(0, 1/sqrt(n)) = 0.0016 for independent values.
        let i_q: f64 = samples.iter().map(|s| f64::from(s.re * s.im)).sum::<f64>() / n * 2.0;
        let lag1: f64 = samples
            .windows(2)
            .map(|w| f64::from(w[0].re * w[1].re))
            .sum::<f64>()
            / n
            * 2.0;
        let lag7: f64 = samples
            .windows(8)
            .map(|w| f64::from(w[0].im * w[7].im))
            .sum::<f64>()
            / n
            * 2.0;
        for (name, value) in [("I·Q", i_q), ("lag 1", lag1), ("lag 7", lag7)] {
            assert!(value.abs() < 0.01, "{name}: {value}");
        }
    }

    #[test]
    fn the_demo_scene_never_ends() {
        let mut generator = Generator::new(GeneratorConfig::demo());
        let mut buf = vec![Iq::new(0.0, 0.0); 4096];
        for _ in 0..10 {
            assert_eq!(generator.read(&mut buf).unwrap(), buf.len());
        }
    }
}

/// The generator's cost per sample, which decides whether the demo scene can
/// run in real time on the CM4:
/// `cargo test --release -p sdr-core -- --ignored --nocapture bench_`
#[cfg(test)]
mod bench {
    use super::*;
    use std::time::Instant;

    fn ns_per_sample(config: GeneratorConfig) -> f64 {
        let mut generator = Generator::new(config);
        let mut buf = vec![Iq::new(0.0, 0.0); 1 << 16];
        let rounds = 40;
        let started = Instant::now();
        for _ in 0..rounds {
            generator.read(&mut buf).unwrap();
        }
        started.elapsed().as_nanos() as f64 / (rounds * buf.len()) as f64
    }

    #[test]
    #[ignore = "a measurement, not a check"]
    fn bench_generator() {
        let demo = GeneratorConfig::demo();
        let rate = f64::from(demo.sample_rate);
        let report = |name: &str, ns: f64| {
            println!(
                "{name:>12}: {ns:5.1} ns/sample, {:4.1}% of a core at 2.4 MS/s",
                ns * rate / 1e7
            );
        };
        report("demo", ns_per_sample(demo.clone()));
        report(
            "tones, code",
            ns_per_sample(GeneratorConfig {
                noise_dbfs: None,
                ..demo.clone()
            }),
        );
        report(
            "noise only",
            ns_per_sample(GeneratorConfig {
                tones: vec![],
                codes: vec![],
                ..demo
            }),
        );
    }
}
