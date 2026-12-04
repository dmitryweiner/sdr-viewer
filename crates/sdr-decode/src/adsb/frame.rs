//! A Mode S frame: 112 bits (an extended squitter) or 56, the last 24 of
//! them its parity. An extended squitter's parity is its CRC alone, so a
//! frame received whole leaves no remainder.

/// Mode S's generator polynomial, without its top bit.
const POLY: u32 = 0xFF_F409;

/// The remainder of `bytes` divided by the generator: 0 for an extended
/// squitter received whole.
pub fn crc24(bytes: &[u8]) -> u32 {
    let mut remainder: u32 = 0;
    for &byte in bytes {
        remainder ^= u32::from(byte) << 16;
        for _ in 0..8 {
            remainder <<= 1;
            if remainder & 0x100_0000 != 0 {
                remainder ^= POLY;
            }
        }
    }
    remainder & 0xFF_FFFF
}

/// A long frame whose parity holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame(pub [u8; 14]);

impl Frame {
    /// The frame of these bytes when they are an extended squitter
    /// (downlink format 17 or 18) received whole.
    pub fn squitter(bytes: [u8; 14]) -> Option<Frame> {
        let df = bytes[0] >> 3;
        ((df == 17 || df == 18) && crc24(&bytes) == 0).then_some(Frame(bytes))
    }

    /// From hex, as frames are written down: "8D4840D6202CC371C32CE0576098".
    pub fn from_hex(hex: &str) -> Option<Frame> {
        if hex.len() != 28 {
            return None;
        }
        let mut bytes = [0u8; 14];
        for (at, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(hex.get(2 * at..2 * at + 2)?, 16).ok()?;
        }
        Frame::squitter(bytes)
    }

    pub fn df(&self) -> u8 {
        self.0[0] >> 3
    }

    /// The aircraft's address: "4840D6".
    pub fn icao(&self) -> u32 {
        u32::from_be_bytes([0, self.0[1], self.0[2], self.0[3]])
    }

    /// The message proper, 56 bits, in the low bits.
    pub fn me(&self) -> u64 {
        let mut me = [0u8; 8];
        me[1..].copy_from_slice(&self.0[4..11]);
        u64::from_be_bytes(me)
    }

    pub fn hex(&self) -> String {
        self.0.iter().map(|byte| format!("{byte:02X}")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_squitter_received_whole_has_no_remainder() {
        let frame = Frame::from_hex("8D4840D6202CC371C32CE0576098").unwrap();
        assert_eq!(frame.df(), 17);
        assert_eq!(frame.icao(), 0x48_40D6);
        assert_eq!(frame.me(), 0x20_2CC3_71C3_2CE0);
        assert_eq!(frame.hex(), "8D4840D6202CC371C32CE0576098");
    }

    #[test]
    fn the_demo_s_frames_hold() {
        for hex in [
            "8D738DE02010534FC60820DB7F95",
            "8D738DE0584181DDDFB8E48527D5",
            "8D738DE09900FB00200400F1C52D",
            "8D738DE05841858093871CBFE48C",
        ] {
            assert!(Frame::from_hex(hex).is_some(), "{hex}");
        }
    }

    #[test]
    fn a_bit_wrong_or_another_format_is_no_squitter() {
        assert_eq!(Frame::from_hex("8D4840D6202CC371C32CE0576099"), None);
        assert_eq!(Frame::from_hex("8D4840D6202CC371C32CE057609"), None);
        // DF 11, an all-call reply: not an extended squitter.
        let mut bytes = Frame::from_hex("8D4840D6202CC371C32CE0576098").unwrap().0;
        bytes[0] = 11 << 3;
        assert_eq!(Frame::squitter(bytes), None);
    }
}
