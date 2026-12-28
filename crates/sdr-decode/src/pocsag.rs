//! POCSAG: pagers, read by multimon-ng. While the pager's channel is in
//! the band — 166.350 MHz, the network heard in Haifa, or another named
//! with `--pocsag` — the bridge narrows it to 24 kS/s, demodulates FM,
//! lets the channel's own offset go and resamples it to multimon-ng's
//! 22 050 S/s (`Sound`), written to its standard input; multimon-ng
//! writes each page as it ends (`parse`). A page has no place in the
//! samples: it is of when it came.

use serde_json::{Map, Value};

use sdr_core::Iq;

use crate::bridge::Decoder;
use crate::fm::Fm;
use crate::{Message, rtl433};

/// The program, found on the `PATH`.
pub const PROGRAM: &str = "multimon-ng";

/// The model its messages are of.
pub const MODEL: &str = "POCSAG";

/// The pager heard in Haifa (2026-12-04): POCSAG at 1200 baud.
pub const FREQ_HZ: f64 = 166.35e6;

/// The rate the channel is narrowed to, and the rate of the sound
/// multimon-ng takes: its raw input has no other.
pub const RATE: u32 = 24_000;
pub const SOUND_RATE: u32 = 22_050;

/// The deviation that is full scale in the sound: a pager's ±4.5 kHz,
/// and room for its error.
const DEVIATION_HZ: f32 = 6_000.0;

/// Room on either side of the channel's middle the band needs, and the
/// share of the band either side of its middle heard well.
const HALF_WIDTH_HZ: f64 = 8e3;
const HEARD: f64 = 0.4;

/// The channel's own offset — its transmitter's error — is followed over
/// this long and let go, as `rtl_fm -E dc` does: multimon-ng tells bits
/// apart by the sound's sign. The preamble, 0.48 s of 1010…, has none.
const OFFSET_S: f32 = 0.1;

/// Whether a band holds the pager's channel at `freq_hz` at a rate the
/// channel's is a part of.
pub fn hears(center_hz: f64, rate: u32, freq_hz: f64) -> bool {
    rate >= RATE
        && rate.is_multiple_of(RATE)
        && (freq_hz - center_hz).abs() + HALF_WIDTH_HZ <= HEARD * f64::from(rate)
}

/// How many of the band's samples make one of the channel's.
pub fn decimation(rate: u32) -> usize {
    (rate / RATE) as usize
}

/// Its arguments: raw sound from its standard input, no banner, every
/// POCSAG rate.
pub fn args() -> Vec<String> {
    let args = [
        "-t",
        "raw",
        "-q",
        "-a",
        "POCSAG512",
        "-a",
        "POCSAG1200",
        "-a",
        "POCSAG2400",
        "-",
    ];
    args.map(String::from).into()
}

/// Samples of sound are handed over by multiples of this, and one before
/// them all. multimon-ng looks at every 2nd sample for 1200 baud and every
/// 5th for 512; it holds one sample back of all it has read, and before
/// its 1.3.1 (Ubuntu 24.04 has 1.3.0) lost a step whenever the rest of a
/// read was no multiple of them — of our small ones, every page.
const WHOLE: usize = 10;

/// The narrowed channel as multimon-ng's sound: its frequency, the
/// channel's offset let go, at 22 050 S/s by straight lines between the
/// channel's samples, 16-bit little-endian.
#[derive(Debug, Clone)]
pub struct Sound {
    fm: Fm,
    offset: f32,
    /// Where the next sound sample is, in the channel's samples after
    /// the one before the latest: in (0, 1] it is between those two.
    at: f64,
    last: f32,
    /// Sound that does not make a `WHOLE` yet, some 0.4 ms at most.
    held: Vec<u8>,
    /// Whether the one sample before them all was handed over.
    begun: bool,
}

impl Default for Sound {
    fn default() -> Self {
        Sound {
            fm: Fm::new(f64::from(RATE), DEVIATION_HZ),
            offset: 0.0,
            at: 1.0,
            last: 0.0,
            held: Vec::new(),
            begun: false,
        }
    }
}

impl Sound {
    pub fn push(&mut self, samples: &[Iq], out: &mut Vec<u8>) {
        let follows = 1.0 / (OFFSET_S * RATE as f32);
        let step = f64::from(RATE) / f64::from(SOUND_RATE);
        if !self.begun {
            self.begun = true;
            out.extend_from_slice(&[0, 0]);
        }
        let begin = out.len();
        out.append(&mut self.held);
        for &sample in samples {
            let frequency = self.fm.frequency(sample);
            self.offset += (frequency - self.offset) * follows;
            let now = frequency - self.offset;
            while self.at <= 1.0 {
                let value = self.last + (now - self.last) * self.at as f32;
                let value = (value.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                out.extend_from_slice(&value.to_le_bytes());
                self.at += step;
            }
            self.at -= 1.0;
            self.last = now;
        }
        let left = (out.len() - begin) % (2 * WHOLE);
        self.held = out.split_off(out.len() - left);
    }
}

/// A page multimon-ng wrote, heard at `freq_hz`: "POCSAG1200: Address:
/// 1234567  Function: 3  Alpha:   text<EOT>". Not a page: another line,
/// and an address under 8 — a codeword of zeros, which it reads as the
/// address of its frame.
pub fn parse(line: &str, freq_hz: f64) -> Option<Message> {
    let rest = line.trim_end().strip_prefix("POCSAG")?;
    let (baud, rest) = rest.split_once(": Address:")?;
    let baud: u32 = baud.parse().ok()?;
    let (address, rest) = rest.split_once("Function:")?;
    let address: u32 = address.trim().parse().ok()?;
    if address < 8 {
        return None;
    }
    let rest = rest.trim_start();
    let function = rest
        .get(..1)
        .filter(|f| f.chars().all(|c| c.is_ascii_digit()))?;
    let text = ["Alpha:", "Numeric:", "Skyper:"]
        .iter()
        .find_map(|kind| rest.split_once(kind).map(|(_, text)| text));
    let mut said = Map::new();
    said.insert("model".into(), Value::from(MODEL));
    said.insert("id".into(), Value::from(address.to_string()));
    match text.map(clean) {
        Some(text) if !text.is_empty() => {
            said.insert("message".into(), Value::from(text));
        }
        _ => {
            said.insert("kind".into(), Value::from("tone"));
        }
    }
    said.insert("function".into(), Value::from(function));
    said.insert("baud".into(), Value::from(baud));
    said.insert("freq".into(), Value::from(freq_hz / 1e6));
    rtl433::parse(&Value::Object(said).to_string()).map(|(_, message)| Message {
        decoder: Decoder::Pocsag,
        ..message
    })
}

/// A page's text without the fill multimon-ng shows: the separator
/// before it, NULs, and the end of text or transmission at its end.
fn clean(text: &str) -> String {
    let mut text = text.replace("<NUL>", "");
    loop {
        let trimmed = text.trim_end();
        let ended = ["<EOT>", "<ETX>", "<ETB>"]
            .iter()
            .find_map(|end| trimmed.strip_suffix(end));
        match ended {
            Some(shorter) => text = shorter.to_string(),
            None => return trimmed.trim_start().to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field<'a>(message: &'a Message, name: &str) -> Option<&'a str> {
        let found = message.fields.iter().find(|(field, _)| field == name);
        found.map(|(_, value)| value.as_str())
    }

    #[test]
    fn a_band_hears_the_pager_with_room_at_a_part_of_its_rate() {
        assert!(hears(166.35e6, 2_400_000, FREQ_HZ));
        assert!(hears(167.0e6, 2_400_000, FREQ_HZ));
        assert!(!hears(167.5e6, 2_400_000, FREQ_HZ));
        assert!(!hears(166.35e6, 2_048_000, FREQ_HZ));
        assert!(hears(160e6, 2_400_000, 160.5e6));
        assert_eq!(decimation(2_400_000), 100);
        assert_eq!(
            args().join(" "),
            "-t raw -q -a POCSAG512 -a POCSAG1200 -a POCSAG2400 -"
        );
    }

    /// Lines as multimon-ng writes them, the texts made up: no real page
    /// is kept here.
    #[test]
    fn a_page_is_its_address_and_text() {
        let line =
            "POCSAG1200: Address: 2000043  Function: 1  Alpha:   test page 12<EOT><NUL><NUL>";
        let page = parse(line, FREQ_HZ).unwrap();
        assert_eq!(page.device.model, "POCSAG");
        assert_eq!(page.decoder, Decoder::Pocsag);
        assert_eq!(page.device.id.as_deref(), Some("2000043"));
        assert_eq!(field(&page, "message"), Some("test page 12"));
        assert_eq!(field(&page, "function"), Some("1"));
        assert_eq!(field(&page, "baud"), Some("1200"));
        assert!((page.freq_hz.unwrap() - FREQ_HZ).abs() < 1.0);
        assert!(!page.placed);
        let numeric = parse(
            "POCSAG512: Address:  1049098  Function: 0  Numeric: 5551234",
            FREQ_HZ,
        )
        .unwrap();
        assert_eq!(field(&numeric, "message"), Some("5551234"));
    }

    #[test]
    fn a_page_without_text_is_a_tone_and_a_zero_codeword_no_page() {
        let tone = parse("POCSAG1200: Address: 1516069  Function: 2 ", FREQ_HZ).unwrap();
        assert_eq!(field(&tone, "kind"), Some("tone"));
        assert_eq!(field(&tone, "message"), None);
        assert_eq!(
            parse("POCSAG1200: Address:    5  Function: 0 ", FREQ_HZ),
            None
        );
        assert_eq!(
            parse(
                "POCSAG1200: Address:    3  Function: 0  Numeric: 2",
                FREQ_HZ
            ),
            None
        );
        assert_eq!(parse("multimon-ng 1.3.1", FREQ_HZ), None);
    }

    #[test]
    fn the_sound_is_handed_over_in_whole_steps_and_none_of_it_is_lost() {
        let tone: Vec<Iq> = (0..2400)
            .map(|n| Iq::from_polar(1.0, (n as f32 * 0.05).sin()))
            .collect();
        let mut whole = Vec::new();
        Sound::default().push(&tone, &mut whole);
        let (mut sound, mut parts) = (Sound::default(), Vec::new());
        for piece in tone.chunks(655) {
            let before = parts.len();
            sound.push(piece, &mut parts);
            let handed = (parts.len() - before) / 2;
            // The first piece with the one sample multimon-ng holds back.
            assert_eq!(handed % WHOLE, usize::from(before == 0));
        }
        assert_eq!(parts, whole);
        assert_eq!(parts[..2], [0, 0]);
    }

    #[test]
    fn the_sound_is_at_22_050_s_s_without_the_channel_s_offset() {
        let mut sound = Sound::default();
        // A carrier 3.5 kHz over the channel's middle: at first the
        // sound is 3.5 kHz high, then, as it never changes, the
        // channel's offset, let go.
        let rate = RATE as f32;
        let samples: Vec<Iq> = (0..RATE as usize)
            .map(|n| Iq::from_polar(0.5, std::f32::consts::TAU * 3_500.0 * n as f32 / rate))
            .collect();
        let mut out = Vec::new();
        sound.push(&samples, &mut out);
        assert_eq!(out.len() / 2, SOUND_RATE as usize + 1);
        let out = &out[2..];
        let value = |at: usize| f32::from(i16::from_le_bytes([out[2 * at], out[2 * at + 1]]));
        assert!(
            (value(1) / 32767.0 - 3.5 / 6.0).abs() < 0.02,
            "{}",
            value(1)
        );
        assert!(value(SOUND_RATE as usize - 1).abs() < 50.0);
    }
}
