//! Reed-Solomon checks over GF(256), as the generator's transmitters write
//! them: a word's bytes are a polynomial's coefficients, and the check is
//! what is left of the data by the product of (x - 2^k).

/// The code: the field's polynomial without x^8, the power of 2 that is
/// the first root, and how many roots — so many bytes of check.
#[derive(Debug, Clone, Copy)]
pub struct Code {
    pub field: u8,
    pub first_root: u8,
    pub roots: usize,
}

impl Code {
    fn product(self, mut a: u8, b: u8) -> u8 {
        let mut product = 0;
        for bit in 0..8 {
            if b & (1 << bit) != 0 {
                product ^= a;
            }
            a = (a << 1) ^ if a & 0x80 != 0 { self.field } else { 0 };
        }
        product
    }

    /// The check of `data`, both the highest power first.
    pub fn check(self, data: impl IntoIterator<Item = u8>) -> Vec<u8> {
        // The product of (x - root), its highest power, which is 1, first.
        let mut generator = vec![1];
        let mut root = (0..self.first_root).fold(1, |power, _| self.product(power, 2));
        for _ in 0..self.roots {
            generator.push(0);
            for at in (1..generator.len()).rev() {
                generator[at] ^= self.product(generator[at - 1], root);
            }
            root = self.product(root, 2);
        }
        let mut rest = vec![0; self.roots];
        for byte in data {
            let first = byte ^ rest[0];
            rest.rotate_left(1);
            rest[self.roots - 1] = 0;
            for (rest, &factor) in rest.iter_mut().zip(&generator[1..]) {
                *rest ^= self.product(first, factor);
            }
        }
        rest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_with_its_check_is_nothing_at_every_root() {
        let code = Code {
            field: 0x87,
            first_root: 120,
            roots: 6,
        };
        let data: Vec<u8> = (0..249u8).map(|at| at.wrapping_mul(37) ^ 0x5A).collect();
        let word = [data.clone(), code.check(data)].concat();
        let mut root = (0..120).fold(1, |power, _| code.product(power, 2));
        for _ in 0..6 {
            let value = word
                .iter()
                .fold(0, |value, &byte| code.product(value, root) ^ byte);
            assert_eq!(value, 0);
            root = code.product(root, 2);
        }
    }
}
