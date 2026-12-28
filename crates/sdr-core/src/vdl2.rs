//! VDL Mode 2, as the generator's aircraft sends it: an ACARS message in a
//! frame of the link between an aircraft and a ground station, bits
//! stuffed between flags as HDLC does, a Reed-Solomon check after them,
//! all scrambled; three bits a symbol, each a turn of the phase, 10 500
//! symbols a second. The layout is as dumpvdl2 of
//! github.com/szpajder/dumpvdl2 reads it.

use num_complex::Complex32;

use crate::acars;
use crate::reed_solomon::Code;

/// Symbols a second, and the baseband's samples of each.
const SYMBOLS: u32 = 10_500;
const PER_SYMBOL: usize = 10;
pub const SAMPLE_RATE: u32 = SYMBOLS * PER_SYMBOL as u32;

/// The phases a burst begins with, in eighths of a turn: what a receiver
/// knows it by.
const PREAMBLE: [u8; 16] = [0, 3, 5, 1, 1, 2, 0, 4, 5, 4, 6, 3, 1, 6, 5, 0];

/// The turn, in eighths, that sends three bits: neighbours differ in one.
const TURNS: [u8; 8] = [0, 1, 3, 2, 7, 6, 4, 5];

/// Symbols of plain carrier before the preamble and after the burst.
const RAMP: usize = 5;

/// The bytes of data a word of the check holds, and the check's.
const WORD: usize = 249;
const CODE: Code = Code {
    field: 0x87,
    first_root: 120,
    roots: 6,
};

/// Which bits of the header each of its five check bits is the parity of.
const HEADER_CHECK: [u32; 5] = [
    0b0000_0000_1111_1111_1111,
    0b0011_1111_0000_1111_1111,
    0b1100_0111_0011_0000_1111,
    0b1101_1011_0101_0011_0011,
    0b0110_1001_1110_0101_0101,
];

/// Who a frame is from or to: the address, and what kind of station.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Station {
    Aircraft(u32),
    Ground(u32),
}

/// The four bytes of an address, the highest bit of its 28 first, seven a
/// byte above a bit that is set in the last byte of the frame's addresses.
fn address(station: Station, flag: bool, last: bool) -> [u8; 4] {
    let (kind, number) = match station {
        Station::Aircraft(number) => (1, number),
        Station::Ground(number) => (4, number),
    };
    let word = (u32::from(flag) << 27) | (kind << 24) | (number & 0xFF_FFFF);
    let sent = word.reverse_bits() >> 4;
    std::array::from_fn(|at| {
        let seven = (sent >> (7 * at)) as u8 & 0x7F;
        (seven << 1) | u8::from(last && at == 3)
    })
}

/// CRC-16 of a frame: from ones, the lowest bit first, by 0x8408, turned
/// over.
fn crc16(bytes: &[u8]) -> u16 {
    !bytes.iter().fold(0xFFFF, |crc, &byte| {
        (0..8).fold(crc ^ u16::from(byte), |crc, _| {
            let shifted = crc >> 1;
            if crc & 1 != 0 {
                shifted ^ 0x8408
            } else {
                shifted
            }
        })
    })
}

/// The frame of an aircraft's ACARS `block` to a ground station: its
/// addresses, the first information frame, ACARS's mark, the block from
/// its mode on, the CRC.
fn frame(from: Station, to: Station, block: &acars::Block) -> Vec<u8> {
    let mut frame = Vec::new();
    frame.extend(address(to, false, false));
    frame.extend(address(from, false, true));
    frame.push(0);
    frame.extend([0xFF, 0xFF, 0x01]);
    let said = acars::bytes(block);
    frame.extend(&said[acars::BEFORE..]);
    frame.extend(crc16(&frame).to_le_bytes());
    frame
}

/// A byte's bits, the lowest first.
fn bits(byte: u8) -> impl Iterator<Item = bool> {
    (0..8).map(move |bit| byte & (1 << bit) != 0)
}

/// The frame between two flags, a zero put in after five ones.
fn stuffed(frame: &[u8]) -> Vec<bool> {
    const FLAG: u8 = 0x7E;
    let mut sent: Vec<bool> = bits(FLAG).collect();
    let mut ones = 0;
    for bit in frame.iter().copied().flat_map(bits) {
        sent.push(bit);
        ones = if bit { ones + 1 } else { 0 };
        if ones == 5 {
            sent.push(false);
            ones = 0;
        }
    }
    sent.extend(bits(FLAG));
    sent
}

/// The bits of a burst after its preamble, before they are scrambled:
/// the header — a symbol of nothing, how many bits follow, its check —
/// the data and as much of its check as its length asks for.
fn burst(data: &[bool]) -> Vec<bool> {
    let length = data.len() as u32;
    // The length's lowest bit first.
    let header = length.reverse_bits() >> 15;
    let mut sent = vec![false; 3];
    sent.extend((0..17).rev().map(|bit| header & (1 << bit) != 0));
    sent.extend(HEADER_CHECK.map(|of| (header & of).count_ones() % 2 == 1));
    let bytes: Vec<u8> = (data.chunks(8))
        .map(|chunk| {
            (chunk.iter().enumerate()).fold(0, |byte, (at, &bit)| byte | (u8::from(bit) << at))
        })
        .collect();
    assert!(bytes.len() <= WORD, "the demo's messages fit one word");
    let check = CODE.check(bytes.iter().copied().chain(std::iter::repeat(0)).take(WORD));
    let kept = match bytes.len() {
        0..3 => 0,
        3..31 => 2,
        31..68 => 4,
        _ => 6,
    };
    sent.extend(bytes.iter().chain(&check[..kept]).copied().flat_map(bits));
    sent
}

/// The bits with a shift register's added, x^15 + x + 1.
fn scrambled(bits: &mut [bool]) {
    let mut register: u16 = 0x6959;
    for bit in bits {
        let next = (register ^ (register >> 14)) & 1;
        register = (register >> 1) | (next << 14);
        *bit ^= next == 1;
    }
}

/// The phases of a burst's symbols, in eighths of a turn.
fn phases(mut bits: Vec<bool>) -> Vec<u8> {
    scrambled(&mut bits);
    let mut phases = vec![0; RAMP];
    phases.extend(PREAMBLE);
    let mut phase = 0;
    for symbol in bits.chunks(3) {
        let value = (0..3).fold(0, |value, at| {
            (value << 1) | usize::from(symbol.get(at) == Some(&true))
        });
        phase = (phase + TURNS[value]) % 8;
        phases.push(phase);
    }
    phases.extend([phase; RAMP]);
    phases
}

/// A raised cosine pulse `at` symbols from its middle, its band 0.6 of the
/// symbol rate wider than the least: nothing at every other symbol.
fn pulse(at: f32) -> f32 {
    use std::f32::consts::PI;
    const WIDER: f32 = 0.6;
    if at == 0.0 {
        return 1.0;
    }
    let sinc = (PI * at).sin() / (PI * at);
    let edge = 1.0 - (2.0 * WIDER * at).powi(2);
    // Where both are nothing: what they come to there.
    if edge.abs() < 1e-3 {
        return PI / 4.0 * sinc;
    }
    sinc * (PI * WIDER * at).cos() / edge
}

/// An aircraft's ACARS message to a ground station as the baseband of its
/// burst, at `SAMPLE_RATE`, a symbol's level 1.
pub fn baseband(from: Station, to: Station, block: &acars::Block) -> Vec<Complex32> {
    const REACH: usize = 6;
    let symbols: Vec<Complex32> = (phases(burst(&stuffed(&frame(from, to, block)))).iter())
        .map(|&phase| Complex32::from_polar(1.0, f32::from(phase) * std::f32::consts::FRAC_PI_4))
        .collect();
    (0..symbols.len() * PER_SYMBOL)
        .map(|sample| {
            let middle = sample / PER_SYMBOL;
            let near = middle.saturating_sub(REACH)..(middle + REACH + 1).min(symbols.len());
            near.map(|symbol| {
                let at = sample as f32 / PER_SYMBOL as f32 - symbol as f32;
                symbols[symbol] * pulse(at)
            })
            .sum()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const AIRCRAFT: Station = Station::Aircraft(0x738DE0);
    const GROUND: Station = Station::Ground(0x10_4DE0);

    #[test]
    fn addresses_are_read_back_as_a_receiver_does() {
        for (station, kind, number) in [(AIRCRAFT, 1, 0x738DE0), (GROUND, 4, 0x10_4DE0)] {
            let sent = address(station, true, true).map(u32::from);
            assert_eq!(sent.map(|byte| byte & 1), [0, 0, 0, 1]);
            let word = (sent[0] >> 1) | (sent[1] << 6) | (sent[2] << 13) | ((sent[3] & 0xFE) << 20);
            let read = word.reverse_bits() >> 4;
            assert_eq!(read, (1 << 27) | (kind << 24) | number);
        }
    }

    #[test]
    fn a_frame_with_its_crc_leaves_hdlc_s_remainder() {
        let mut checked = b"123456789".to_vec();
        // The CRC's own test.
        assert_eq!(crc16(&checked), 0x906E);
        checked.extend(crc16(&checked).to_le_bytes());
        assert_eq!(!crc16(&checked), 0xF0B8);
    }

    #[test]
    fn five_ones_are_followed_by_a_zero_between_the_flags() {
        let sent: String = (stuffed(&[0xFF, 0x03]).iter())
            .map(|&bit| if bit { '1' } else { '0' })
            .collect();
        assert_eq!(sent, "0111111011111011111000000001111110");
    }

    #[test]
    fn a_header_tells_the_length_and_holds_its_checks() {
        let sent = burst(&[true; 100]);
        assert_eq!(sent.len(), 25 + 8 * (13 + 2));
        let word = |bits: &[bool]| {
            bits.iter()
                .fold(0, |word, &bit| (word << 1) | u32::from(bit))
        };
        assert_eq!(word(&sent[..3]), 0);
        assert_eq!(word(&sent[3..20]).reverse_bits() >> 15, 100);
        // Each check bit makes its parity even.
        for (at, of) in HEADER_CHECK.iter().enumerate() {
            let parity = (word(&sent[..20]) & of).count_ones() + u32::from(sent[20 + at]);
            assert_eq!(parity % 2, 0);
        }
    }

    #[test]
    fn a_symbol_s_middle_has_its_phase_and_its_neighbours_none_of_it() {
        for symbols in 1..6 {
            assert!(pulse(symbols as f32).abs() < 1e-6);
        }
        assert!((pulse(1.0 / 1.2) - (pulse(0.832) + pulse(0.835)) / 2.0).abs() < 1e-2);
        let block = acars::Block {
            tail: "N738DE",
            flight: "ZZ0001",
            label: "5Z",
            number: "M02A",
            text: "HELLO",
        };
        let sent = baseband(AIRCRAFT, GROUND, &block);
        for (at, &phase) in PREAMBLE.iter().enumerate() {
            let sample = sent[(RAMP + at) * PER_SYMBOL];
            let expected =
                Complex32::from_polar(1.0, f32::from(phase) * std::f32::consts::FRAC_PI_4);
            assert!((sample - expected).norm() < 1e-3, "{at}: {sample}");
        }
    }
}
