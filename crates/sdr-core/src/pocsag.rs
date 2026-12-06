//! POCSAG as the generator's pager sends it: a preamble, then batches of
//! a sync word and sixteen codewords — eight frames of two — the address
//! in the frame its number names, the text after it in 7-bit
//! characters, each codeword its 21 bits, their BCH(31,21) check and a
//! parity bit.

/// The bit rate.
pub const BAUD: u32 = 1200;

/// The words that begin a batch and fill a frame with nothing.
const SYNC: u32 = 0x7CD2_15D8;
const IDLE: u32 = 0x7A89_C197;

/// The preamble: this many bits of 1010….
const PREAMBLE_BITS: usize = 576;

/// The check's generator: x^10 + x^9 + x^8 + x^6 + x^5 + x^3 + 1.
const POLY: u32 = 0b111_0110_1001;

/// The function an alphanumeric page is sent with.
const ALPHA: u32 = 3;

/// A codeword of `data`, its 21 bits: the check after them and the
/// parity of all 31 last.
pub fn codeword(data: u32) -> u32 {
    let data = data & 0x1F_FFFF;
    let mut rest = data << 10;
    for bit in (10..31).rev() {
        if rest & (1 << bit) != 0 {
            rest ^= POLY << (bit - 10);
        }
    }
    let word = (data << 10) | rest;
    (word << 1) | (word.count_ones() & 1)
}

/// The codewords of an alphanumeric page to `address`, sync words among
/// them: idle up to the address's frame, the address, the text, idle to
/// the end of its batch.
pub fn page(address: u32, text: &str) -> Vec<u32> {
    let mut bits: Vec<bool> = text
        .bytes()
        .flat_map(|byte| (0..7).map(move |bit| byte & (1 << bit) != 0))
        .collect();
    bits.resize(bits.len().div_ceil(20) * 20, false);
    let frame = (address & 7) as usize;
    let mut words = vec![IDLE; 2 * frame];
    words.push(codeword(((address >> 3) << 2) | ALPHA));
    words.extend(bits.chunks(20).map(|chunk| {
        let data = chunk
            .iter()
            .fold(0, |data, &bit| (data << 1) | u32::from(bit));
        codeword((1 << 20) | data)
    }));
    words.resize(words.len().div_ceil(16) * 16, IDLE);
    words
        .chunks(16)
        .flat_map(|batch| std::iter::once(SYNC).chain(batch.iter().copied()))
        .collect()
}

/// A page's bits as sent, the preamble first.
pub fn bits(address: u32, text: &str) -> Vec<bool> {
    let preamble = (0..PREAMBLE_BITS).map(|at| at % 2 == 0);
    let words = page(address, text)
        .into_iter()
        .flat_map(|word| (0..32).rev().map(move |bit| word & (1 << bit) != 0));
    preamble.chain(words).collect()
}

/// A page as the sound its FSK carrier follows, a sample a bit: a 1 the
/// lower frequency, as pagers send it.
pub fn sound(address: u32, text: &str) -> Vec<f32> {
    let bits = bits(address, text);
    bits.into_iter()
        .map(|bit| if bit { -1.0 } else { 1.0 })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_idle_and_sync_words_are_codewords() {
        assert_eq!(codeword(IDLE >> 11), IDLE);
        assert_eq!(codeword(SYNC >> 11), SYNC);
    }

    #[test]
    fn a_page_is_its_address_in_its_frame_then_its_text() {
        // Frame 7: fourteen idle words before the address, so the text
        // runs into a second batch.
        let words = page(1_234_567, "sdr-viewer demo page");
        assert_eq!(words.len(), 2 * 17);
        assert_eq!((words[0], words[17]), (SYNC, SYNC));
        assert!(words[1..15].iter().all(|&word| word == IDLE));
        assert_eq!(words[15], codeword(((1_234_567 >> 3) << 2) | 3));
        // 20 characters of 7 bits: seven message words, a flag first.
        let message: Vec<u32> = words[16..]
            .iter()
            .copied()
            .filter(|&w| w != SYNC && w != IDLE)
            .collect();
        assert_eq!(message.len(), 7);
        assert!(message.iter().all(|word| word >> 31 == 1));
        // "s" is 1110011: its bits from the lowest first.
        assert_eq!(message[0] >> 24 & 0x7F, 0b110_0111);
    }

    #[test]
    fn a_page_s_sound_begins_with_its_preamble() {
        let sound = sound(8, "x");
        assert_eq!(sound.len(), 576 + 17 * 32);
        assert_eq!(&sound[..4], [-1.0, 1.0, -1.0, 1.0]);
    }
}
