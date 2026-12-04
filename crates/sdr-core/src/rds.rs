//! The Radio Data System as the generator's stations send it: a
//! station's name in groups 0A and its RadioText in groups 2A, each
//! block with its checkword, the bits sent differentially as biphase
//! symbols on 57 kHz, beside the pilot and a programme of tones — the
//! MPX an FM transmitter is modulated by.

use std::f64::consts::TAU;

/// The bit rate: 57 kHz over 48.
pub const BIT_RATE: f64 = 1187.5;

/// The subcarrier, three times the pilot.
const SUBCARRIER_HZ: f64 = 57_000.0;
const PILOT_HZ: f64 = 19_000.0;

/// The groups of a cycle: 19, so a cycle is a whole number of samples
/// at 2.4 MS/s (a bit is 38400/19 of them) and the MPX loops without a
/// seam; four for the name, fifteen for 60 characters of RadioText.
pub const GROUPS: usize = 19;

/// The checkword's generator: x^10 + x^8 + x^7 + x^5 + x^4 + x^3 + 1.
const POLY: u32 = 0b101_1011_1001;

/// The offset words added to each block's checkword, by its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offset {
    A = 0x0FC,
    B = 0x198,
    C = 0x168,
    D = 0x1B4,
}

/// The shares of the deviation: the programme, the pilot and the data.
const PROGRAMME: [(f64, f64); 4] = [
    (400.0, 0.25),
    (1_100.0, 0.2),
    (2_900.0, 0.15),
    (7_300.0, 0.1),
];
const PILOT: f64 = 0.09;
const DATA: f64 = 0.05;

/// What a station tells.
#[derive(Debug, Clone, PartialEq)]
pub struct Station {
    /// Programme identification: its country, area and programme.
    pub pi: u16,
    /// Programme type, of the European list (10: pop music).
    pub pty: u8,
    /// Its name, eight characters.
    pub name: &'static str,
    pub radiotext: Option<&'static str>,
}

/// A block of 26 bits: the information word and its checkword with the
/// offset of its place.
pub fn block(info: u16, offset: Offset) -> u32 {
    let mut rest = u32::from(info) << 10;
    for bit in (10..26).rev() {
        if rest & (1 << bit) != 0 {
            rest ^= POLY << (bit - 10);
        }
    }
    (u32::from(info) << 10) | (rest ^ offset as u32)
}

/// A cycle's groups, their four information words each: the name in
/// groups 0A by its four pairs of characters, again and again; with a
/// RadioText, four 0A and fifteen 2A of four characters, the text ended
/// by a carriage return and padded with spaces.
pub fn groups(station: &Station) -> Vec<[u16; 4]> {
    let name = padded(station.name, 8);
    let second =
        |kind: u16, flags: u16| (kind << 12) | (u16::from(station.pty & 0x1F) << 5) | flags;
    // 0A: no traffic programme or announcement, music, no AFs told.
    let name_group = |segment: usize| {
        let pair = &name[2 * segment..2 * segment + 2];
        [
            station.pi,
            second(0, 1 << 3 | segment as u16),
            0xE0CD,
            u16::from_be_bytes([pair[0], pair[1]]),
        ]
    };
    let Some(text) = station.radiotext else {
        return (0..GROUPS).map(|at| name_group(at % 4)).collect();
    };
    let mut text = text.as_bytes()[..text.len().min(59)].to_vec();
    text.push(b'\r');
    let text = padded_bytes(&text, 60);
    let text_group = |segment: usize| {
        let four = &text[4 * segment..4 * segment + 4];
        [
            station.pi,
            second(2, segment as u16),
            u16::from_be_bytes([four[0], four[1]]),
            u16::from_be_bytes([four[2], four[3]]),
        ]
    };
    (0..4)
        .map(name_group)
        .chain((0..15).map(text_group))
        .collect()
}

fn padded(text: &str, len: usize) -> Vec<u8> {
    padded_bytes(text.as_bytes(), len)
}

fn padded_bytes(text: &[u8], len: usize) -> Vec<u8> {
    let mut bytes = text[..text.len().min(len)].to_vec();
    bytes.resize(len, b' ');
    bytes
}

/// The bits of groups as sent, the first first: each block's 26.
pub fn bits(groups: &[[u16; 4]]) -> Vec<bool> {
    let places = [Offset::A, Offset::B, Offset::C, Offset::D];
    groups
        .iter()
        .flat_map(|group| group.iter().zip(places))
        .flat_map(|(&info, offset)| {
            let block = block(info, offset);
            (0..26).rev().map(move |bit| block & (1 << bit) != 0)
        })
        .collect()
}

/// A station's MPX for one cycle of its groups at `rate`, full scale ±1:
/// the programme's tones, the pilot, and the data — each bit sent as the
/// change of the symbol before it, a symbol one cycle of a sine across
/// the bit, positive or negative, on the subcarrier.
pub fn mpx(station: &Station, rate: u32) -> Vec<f32> {
    let bits = bits(&groups(station));
    let mut level = false;
    let symbols: Vec<f64> = bits
        .iter()
        .map(|&bit| {
            level ^= bit;
            if level { 1.0 } else { -1.0 }
        })
        .collect();
    let rate = f64::from(rate);
    let cycle_s = bits.len() as f64 / BIT_RATE;
    let len = (cycle_s * rate).round() as usize;
    // Whole cycles of each tone in the loop: no click where it repeats.
    let programme: Vec<(f64, f64)> = PROGRAMME
        .iter()
        .map(|&(hz, share)| ((hz * cycle_s).round() / cycle_s, share))
        .collect();
    (0..len)
        .map(|n| {
            let t = n as f64 / rate;
            let into = t * BIT_RATE;
            let symbol = symbols[(into as usize).min(symbols.len() - 1)];
            let data = symbol * (TAU * into.fract()).sin() * (TAU * SUBCARRIER_HZ * t).cos();
            let pilot = (TAU * PILOT_HZ * t).cos();
            let tones: f64 = programme
                .iter()
                .map(|&(hz, share)| share * (TAU * hz * t).cos())
                .sum();
            (tones + PILOT * pilot + DATA * data) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEMO: Station = Station {
        pi: 0x4DE0,
        pty: 10,
        name: "SDR DEMO",
        radiotext: Some("sdr-viewer demo station"),
    };

    #[test]
    fn a_checkword_is_the_remainder_by_the_generator_and_the_offset() {
        // Nothing to divide: the offset alone.
        assert_eq!(block(0, Offset::A), 0x0FC);
        // x^10 is the generator less its top: 0b01_1011_1001.
        assert_eq!(block(1, Offset::A), (1 << 10) | (0x1B9 ^ 0x0FC));
        // A checkword is linear: the sum of two blocks' is the block of
        // the sum, offsets aside.
        let sum = block(0x1234, Offset::A) ^ block(0x4321, Offset::A) ^ Offset::A as u32;
        assert_eq!(sum, block(0x1234 ^ 0x4321, Offset::A));
    }

    #[test]
    fn a_cycle_is_the_name_and_sixty_characters_of_text() {
        let groups = groups(&DEMO);
        assert_eq!(groups.len(), GROUPS);
        assert!(groups.iter().all(|group| group[0] == 0x4DE0));
        // 0A, pop music, music, the second pair of the name.
        assert_eq!(groups[1][1], (10 << 5) | (1 << 3) | 1);
        assert_eq!(groups[1][3].to_be_bytes(), *b"R ");
        // 2A, the text's first four characters, then its end.
        assert_eq!(groups[4][1], (2 << 12) | (10 << 5));
        assert_eq!(groups[4][2].to_be_bytes(), *b"sd");
        assert_eq!(groups[4][3].to_be_bytes(), *b"r-");
        assert_eq!(groups[9][3].to_be_bytes(), *b"n\r");
        assert_eq!(bits(&groups).len(), GROUPS * 104);
    }

    #[test]
    fn without_text_a_cycle_is_the_name_again_and_again() {
        let station = Station {
            radiotext: None,
            ..DEMO
        };
        let groups = groups(&station);
        assert_eq!(groups.len(), GROUPS);
        assert!(groups.iter().all(|group| group[1] >> 12 == 0));
        assert_eq!(groups[18][1] & 3, 2);
    }

    #[test]
    fn a_cycle_of_mpx_is_a_whole_number_of_samples_at_2_4_ms_s() {
        let mpx = mpx(&DEMO, 240_000);
        // 1976 bits of 202.1 samples.
        assert_eq!(mpx.len(), 399_360);
        let peak = mpx.iter().fold(0f32, |peak, s| peak.max(s.abs()));
        assert!(peak <= 0.9 && peak > 0.5, "{peak}");
    }

    /// Three cycles' bits through redsea, as text: its name and its text
    /// read back, every checkword right.
    #[test]
    #[ignore = "needs redsea"]
    fn live_redsea_reads_the_bits() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let bits = bits(&groups(&DEMO));
        let text: String = bits
            .iter()
            .cycle()
            .take(3 * bits.len())
            .map(|&bit| if bit { '1' } else { '0' })
            .collect();
        let mut redsea = Command::new("redsea")
            .args(["-i", "bits"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("redsea is installed");
        let mut input = redsea.stdin.take().unwrap();
        input.write_all(text.as_bytes()).unwrap();
        drop(input);
        let out = redsea.wait_with_output().unwrap();
        let out = String::from_utf8_lossy(&out.stdout);
        assert!(out.contains(r#""pi":"0x4DE0""#), "{out}");
        assert!(out.contains(r#""ps":"SDR DEMO""#), "{out}");
        assert!(out.contains(r#""prog_type":"Pop music""#), "{out}");
        assert!(
            out.contains(r#""radiotext":"sdr-viewer demo station""#),
            "{out}"
        );
    }
}
