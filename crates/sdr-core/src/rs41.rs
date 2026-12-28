//! A radiosonde, as the generator's sends: Vaisala's RS41, a frame of
//! 320 bytes a second at 4800 baud — a header, the check of the rest (two
//! interleaved Reed-Solomon (255, 231) words), then blocks, each its type,
//! its length, its bytes and their CRC — every byte whitened by a mask and
//! sent its lowest bit first. The layout is as rs41mod of
//! github.com/rs1729/RS reads it.

/// The bit rate.
pub const BAUD: u32 = 4_800;

/// The bytes of a frame, and of one sent in a second.
const FRAME: usize = 320;

const HEADER: [u8; 8] = [0x86, 0x35, 0xF4, 0x40, 0x93, 0xDF, 0x1A, 0x60];

/// Where the check is, and what it is of: from the frame's kind on.
const CHECK: usize = 8;
const CHECK_LEN: usize = 24;
const CHECKED: usize = 56;

/// The kind of a frame without additional instruments.
const PLAIN: u8 = 0x0F;

/// What every byte is mixed with, by its place in the frame.
const MASK: [u8; 64] = [
    0x96, 0x83, 0x3E, 0x51, 0xB1, 0x49, 0x08, 0x98, 0x32, 0x05, 0x59, 0x0E, 0xF9, 0x44, 0xC6, 0x26,
    0x21, 0x60, 0xC2, 0xEA, 0x79, 0x5D, 0x6D, 0xA1, 0x54, 0x69, 0x47, 0x0C, 0xDC, 0xE8, 0x5C, 0xF1,
    0xF7, 0x76, 0x82, 0x7F, 0x07, 0x99, 0xA2, 0x2C, 0x93, 0x7C, 0x30, 0x63, 0xF5, 0x10, 0x2E, 0x61,
    0xD0, 0xBC, 0xB4, 0xB6, 0x06, 0xAA, 0xF4, 0x23, 0x78, 0x6E, 0x3B, 0xAE, 0xBF, 0x7B, 0x4C, 0xC1,
];

/// A sonde at a moment of its flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sonde {
    /// Its serial number, eight characters.
    pub serial: &'static str,
    pub number: u16,
    pub latitude: f64,
    pub longitude: f64,
    pub altitude_m: f64,
    /// Metres a second to the north, to the east and up.
    pub velocity: (f64, f64, f64),
    /// The GPS week, and the milliseconds into it.
    pub gps: (u16, u32),
}

/// CRC-16, from 0xFFFF by 0x1021.
fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0xFFFF, |crc, &byte| {
        (0..8).fold(crc ^ (u16::from(byte) << 8), |crc, _| {
            let shifted = crc << 1;
            if crc & 0x8000 != 0 {
                shifted ^ 0x1021
            } else {
                shifted
            }
        })
    })
}

/// A product in GF(256) by x^8 + x^4 + x^3 + x^2 + 1.
fn product(a: u8, b: u8) -> u8 {
    let (mut a, mut product) = (a, 0);
    for bit in 0..8 {
        if b & (1 << bit) != 0 {
            product ^= a;
        }
        a = (a << 1) ^ if a & 0x80 != 0 { 0x1D } else { 0 };
    }
    product
}

/// The Reed-Solomon check of `data`, the lowest power first: what is left
/// of it, `CHECK_LEN` powers up, by the product of (x - 2^i).
fn check(data: &[u8]) -> [u8; CHECK_LEN] {
    let mut generator = [0; CHECK_LEN + 1];
    generator[0] = 1;
    let mut root = 1;
    for _ in 0..CHECK_LEN {
        for power in (0..=CHECK_LEN).rev() {
            let lower = if power > 0 { generator[power - 1] } else { 0 };
            generator[power] = lower ^ product(generator[power], root);
        }
        root = product(root, 2);
    }
    let mut rest = [0; CHECK_LEN];
    for &byte in data.iter().rev() {
        let lead = byte ^ rest[CHECK_LEN - 1];
        rest.rotate_right(1);
        rest[0] = 0;
        for (rest, &factor) in rest.iter_mut().zip(&generator) {
            *rest ^= product(lead, factor);
        }
    }
    rest
}

/// Writes the check of a frame's bytes from `CHECKED` on: of the even
/// ones and of the odd ones, each a word of its own.
fn sign(frame: &mut [u8; FRAME]) {
    for half in 0..2 {
        let data: Vec<u8> = (frame[CHECKED + half..].iter().step_by(2).copied()).collect();
        let at = CHECK + half * CHECK_LEN;
        frame[at..at + CHECK_LEN].copy_from_slice(&check(&data));
    }
}

/// Where a place is, metres from the Earth's centre, and a velocity there:
/// what a sonde's GPS tells.
fn earth_centred(sonde: &Sonde) -> ([f64; 3], [f64; 3]) {
    const EQUATOR_M: f64 = 6_378_137.0;
    const ECCENTRICITY_2: f64 = 6.694_379_990_14e-3;
    let (sin_lat, cos_lat) = sonde.latitude.to_radians().sin_cos();
    let (sin_lon, cos_lon) = sonde.longitude.to_radians().sin_cos();
    let radius = EQUATOR_M / (1.0 - ECCENTRICITY_2 * sin_lat * sin_lat).sqrt();
    let flat = (radius + sonde.altitude_m) * cos_lat;
    let (north, east, up) = sonde.velocity;
    let outward = up * cos_lat - north * sin_lat;
    (
        [
            flat * cos_lon,
            flat * sin_lon,
            (radius * (1.0 - ECCENTRICITY_2) + sonde.altitude_m) * sin_lat,
        ],
        [
            outward * cos_lon - east * sin_lon,
            outward * sin_lon + east * cos_lon,
            north * cos_lat + up * sin_lat,
        ],
    )
}

/// A frame before it is whitened.
pub fn frame(sonde: &Sonde) -> [u8; FRAME] {
    let mut frame = [0; FRAME];
    frame[..HEADER.len()].copy_from_slice(&HEADER);
    frame[CHECKED] = PLAIN;
    let mut at = CHECKED + 1;
    let mut block = |kind: u8, bytes: &[u8]| {
        frame[at] = kind;
        frame[at + 1] = bytes.len() as u8;
        frame[at + 2..][..bytes.len()].copy_from_slice(bytes);
        at += 2 + bytes.len();
        frame[at..at + 2].copy_from_slice(&crc16(bytes).to_le_bytes());
        at += 2;
    };
    // The frame's number, whose it is, the battery's tenths of a volt; and
    // one of the 51 pieces of its settings, of which two tell its make.
    let mut status = [0; 40];
    status[..2].copy_from_slice(&sonde.number.to_le_bytes());
    let serial = sonde.serial.bytes().chain(std::iter::repeat(b' '));
    status[2..10]
        .iter_mut()
        .zip(serial)
        .for_each(|(to, from)| *to = from);
    status[10] = 29;
    status[22] = 0x32;
    status[23] = 0x21 + (sonde.number % 2) as u8;
    if sonde.number.is_multiple_of(2) {
        status[32..39].copy_from_slice(b"RS41-SG");
    }
    block(0x79, &status);
    // The sensors, uncalibrated: no temperature is read of them.
    block(0x7A, &[0; 42]);
    // The time, and the satellites heard.
    let mut heard = [0; 30];
    heard[..2].copy_from_slice(&sonde.gps.0.to_le_bytes());
    heard[2..6].copy_from_slice(&sonde.gps.1.to_le_bytes());
    let satellites = heard[6..].as_chunks_mut::<2>().0.iter_mut().enumerate();
    satellites.for_each(|(at, satellite)| {
        *satellite = if at < SATELLITES {
            [at as u8 + 1, 0xF7]
        } else {
            [0xFF, 0]
        };
    });
    block(0x7C, &heard);
    block(0x7D, &[0; 89]);
    let (place, velocity) = earth_centred(sonde);
    let mut fix = [0; 21];
    for axis in 0..3 {
        let centimetres = (place[axis] * 100.0).round() as i32;
        fix[4 * axis..][..4].copy_from_slice(&centimetres.to_le_bytes());
        let centimetres = (velocity[axis] * 100.0).round() as i16;
        fix[12 + 2 * axis..][..2].copy_from_slice(&centimetres.to_le_bytes());
    }
    fix[18..].copy_from_slice(&[SATELLITES as u8, 3, 15]);
    block(0x7B, &fix);
    block(0x76, &[0; 17]);
    sign(&mut frame);
    frame
}

/// The satellites the demo's sonde uses.
const SATELLITES: usize = 9;

/// The frames as sound, a sample a bit, a frame each second: a one the
/// higher frequency, and 1010… up to each frame.
pub fn sound(frames: &[[u8; FRAME]]) -> Vec<f32> {
    let second = BAUD as usize;
    (frames.iter())
        .flat_map(|frame| {
            let idle = (0..second - 8 * FRAME).map(|bit| bit % 2 == 0);
            let bits = (frame.iter().zip(MASK.iter().cycle()))
                .flat_map(|(byte, mask)| (0..8).map(move |bit| (byte ^ mask) & (1 << bit) != 0));
            idle.chain(bits)
        })
        .map(|one| if one { 1.0 } else { -1.0 })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame of a sonde heard on 2015-08-02 (rs41pre_20150802.wav of
    /// github.com/rs1729/RS), its errors corrected.
    const HEARD: &str = "8635f44093df1a60cd1f6b2246dc44e1f4b51b0f4b4bf4aa8081ee36fe5b43a0\
         7b9ca632732fe825e95ee7052bf00aec48d2e41c454515510f7928640c4c3138\
         33303037301b0000010000130000360007320942339abac28ed24e42c37b1b42\
         f86f517c777a2a3d4c02dffd010ce702f92d082c3a07f04108ce1102defd010e\
         e7020000000000000000000000000000004c817c1e400730a9920205f715f81f\
         f814f61df9029319f90c931af7ff00ff00ff000d3a7d59b3e33901ffa14e3012\
         9615004ffc7006b188ffd9278c07a686005a33630ea758ff34000000d57000e8\
         4a6e1da7fe00c277be0814db0038c73a1c8312017a46a007d050ffff00000000\
         00000000000000000000000000000000b1cf7b15099d6e19a7aa750765a7471b\
         27ff3e048303080315d6b676110000000000000000000000000000000000ecc7";

    fn heard() -> [u8; FRAME] {
        let byte = |at: usize| u8::from_str_radix(&HEARD[2 * at..2 * at + 2], 16).unwrap();
        std::array::from_fn(byte)
    }

    #[test]
    fn a_sonde_s_own_frame_has_the_check_worked_out_here() {
        let mut signed = heard();
        signed[CHECK..CHECKED].fill(0);
        sign(&mut signed);
        assert_eq!(signed, heard());
    }

    #[test]
    fn its_blocks_are_where_and_as_long_as_the_demo_s_and_so_are_their_crcs() {
        let demo = frame(&Sonde {
            serial: "L1830070",
            number: 3_172,
            latitude: 46.018_91,
            longitude: 16.347_25,
            altitude_m: 14_035.75,
            velocity: (0.0, 12.0, 7.0),
            gps: (1856, 43_166_000),
        });
        for frame in [heard(), demo] {
            let mut at = CHECKED + 1;
            let mut kinds = Vec::new();
            while at < FRAME {
                let len = usize::from(frame[at + 1]);
                let bytes = &frame[at + 2..][..len];
                assert_eq!(frame[at + 2 + len..][..2], crc16(bytes).to_le_bytes());
                kinds.push((frame[at], len));
                at += len + 4;
            }
            assert_eq!(at, FRAME);
            let expected = [
                (0x79, 40),
                (0x7A, 42),
                (0x7C, 30),
                (0x7D, 89),
                (0x7B, 21),
                (0x76, 17),
            ];
            assert_eq!(kinds, expected);
        }
        // Whose it is and where, the metre included.
        assert_eq!(demo[0x3D..0x45], *b"L1830070");
        for axis in 0..3 {
            let cm = |frame: &[u8; FRAME]| {
                let at = 0x114 + 4 * axis;
                i32::from_le_bytes(frame[at..at + 4].try_into().unwrap())
            };
            let apart = cm(&demo).abs_diff(cm(&heard()));
            assert!(apart < 5_000, "axis {axis}: {apart} cm");
        }
    }

    #[test]
    fn a_frame_a_second_begins_with_the_header_as_it_is_on_the_air() {
        let sound = sound(&[heard(), heard()]);
        assert_eq!(sound.len(), 2 * BAUD as usize);
        let bits: String = (sound[BAUD as usize - 8 * FRAME..][..64].iter())
            .map(|&bit| if bit > 0.0 { '1' } else { '0' })
            .collect();
        assert_eq!(
            bits,
            "0000100001101101010100111000100001000100011010010100100000011111"
        );
    }
}
