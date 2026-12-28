//! An ACARS block, as the generator's aircraft sends it: characters of
//! seven bits with an odd parity bit, the lowest bit first, a CRC over the
//! block; 2400 baud of MSK in the sound of an AM carrier — a cycle of
//! 2400 Hz for a bit like the one before, half a cycle of 1200 Hz for one
//! unlike it.

/// The bit rate.
const BAUD: usize = 2_400;

/// The sound's rate: twenty samples a bit.
pub const SOUND_RATE: u32 = 48_000;
const PER_BIT: usize = SOUND_RATE as usize / BAUD;

/// The bytes of ones before a block, for the receiver to follow.
const PREKEY: usize = 16;

/// And all the bytes before the block's own: those, two that find its bits,
/// two that find its bytes, the header's mark.
pub(crate) const BEFORE: usize = PREKEY + 5;

/// What an aircraft sends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    /// Its registration, up to seven characters.
    pub tail: &'static str,
    /// Airline and flight number, six characters.
    pub flight: &'static str,
    /// What kind of message it is, two characters.
    pub label: &'static str,
    /// Which of its messages, four characters.
    pub number: &'static str,
    pub text: &'static str,
}

/// `byte`, seven bits, with its parity bit: an odd number of ones.
fn odd(byte: u8) -> u8 {
    let byte = byte & 0x7F;
    match byte.count_ones() % 2 {
        0 => byte | 0x80,
        _ => byte,
    }
}

/// CRC-16 as ACARS has it: from 0, the lowest bit first, by 0x8408.
fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc, &byte| {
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

/// The bytes of a block, from its ones to its last.
pub fn bytes(block: &Block) -> Vec<u8> {
    const SYN: u8 = 0x16;
    const SOH: u8 = 0x01;
    const NAK: u8 = 0x15;
    const STX: u8 = 0x02;
    const ETX: u8 = 0x03;
    const DEL: u8 = 0x7F;
    // The mode, the registration behind dots, nothing acknowledged, the
    // label, the block's own digit, and the text.
    let said = format!(
        "2{:.>7}{}{}1{}{}{}{}{}",
        block.tail,
        char::from(NAK),
        block.label,
        char::from(STX),
        block.number,
        block.flight,
        block.text,
        char::from(ETX),
    );
    let checked: Vec<u8> = said.bytes().map(odd).collect();
    let mut bytes = vec![0xFF; PREKEY];
    bytes.extend([b'+', b'*', SYN, SYN, SOH].map(odd));
    bytes.extend(&checked);
    bytes.extend(crc16(&checked).to_le_bytes());
    bytes.push(DEL);
    bytes
}

/// The block as sound, ±1.
pub fn sound(block: &Block) -> Vec<f32> {
    use std::f32::consts::TAU;
    let bits = (bytes(block).into_iter())
        .flat_map(|byte| (0..8).map(move |bit| byte & (1 << bit) != 0))
        .collect::<Vec<bool>>();
    let mut phase = 0.0;
    let mut before = true;
    let mut sound = Vec::with_capacity(bits.len() * PER_BIT);
    for bit in bits {
        let cycles = if bit == before { 1.0 } else { 0.5 };
        before = bit;
        for _ in 0..PER_BIT {
            sound.push(f32::sin(phase));
            phase = (phase + TAU * cycles / PER_BIT as f32) % TAU;
        }
    }
    sound
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: Block = Block {
        tail: "N738DE",
        flight: "ZZ0001",
        label: "5Z",
        number: "M01A",
        text: "HELLO",
    };

    #[test]
    fn a_block_has_its_parts_in_order_with_odd_parity_and_a_whole_crc() {
        let bytes = bytes(&BLOCK);
        let (ones, rest) = bytes.split_at(PREKEY);
        assert!(ones.iter().all(|&byte| byte == 0xFF));
        assert_eq!(rest[..5], [0xAB, 0x2A, 0x16, 0x16, 0x01]);
        let (checked, end) = rest[5..].split_at(rest.len() - 5 - 3);
        assert!(checked.iter().all(|byte| byte.count_ones() % 2 == 1));
        let said: String = checked.iter().map(|&b| char::from(b & 0x7F)).collect();
        assert_eq!(said, "2.N738DE\u{15}5Z1\u{2}M01AZZ0001HELLO\u{3}");
        // The CRC of a block with its CRC is nothing.
        let whole = [checked, &end[..2]].concat();
        assert_eq!(crc16(&whole), 0);
        assert_eq!(end[2], 0x7F);
    }

    #[test]
    fn a_bit_like_the_one_before_is_a_cycle_and_another_half_of_one() {
        let sound = sound(&BLOCK);
        assert_eq!(sound.len(), bytes(&BLOCK).len() * 8 * PER_BIT);
        let crossings = |bits: std::ops::Range<usize>| {
            let part = &sound[bits.start * PER_BIT..bits.end * PER_BIT];
            part.windows(2)
                .filter(|pair| (pair[0] < 0.0) != (pair[1] < 0.0))
                .count()
        };
        // Two crossings a cycle: 100 bits of ones; then + is 1 1 0 1 0 1
        // 0 1, six of its bits unlike the one before.
        assert!(crossings(8..108).abs_diff(200) <= 1);
        assert!(crossings(8 * PREKEY..8 * PREKEY + 8).abs_diff(2 * 2 + 6) <= 1);
        assert!(sound.iter().all(|value| value.abs() <= 1.0));
    }
}
