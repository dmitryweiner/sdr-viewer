//! FM demodulation of a narrowed channel into the sound a decoder takes:
//! direwolf's APRS, redsea's MPX.

use sdr_core::Iq;

/// The channel's frequency, as 16-bit sound: the receiver's offset let
/// go first (a band centred on the channel has its spike there), then
/// the phase's step a sample.
#[derive(Debug, Clone)]
pub struct Fm {
    /// From the phase's step to full scale.
    scale: f32,
    /// How fast the offset is followed: over a second.
    follows: f32,
    offset: Iq,
    last: Iq,
}

impl Fm {
    /// For a channel at `rate`, `deviation_hz` full scale.
    pub fn new(rate: f64, deviation_hz: f32) -> Self {
        Fm {
            scale: rate as f32 / (std::f32::consts::TAU * deviation_hz),
            follows: 1.0 / rate as f32,
            offset: Iq::new(0.0, 0.0),
            last: Iq::new(0.0, 0.0),
        }
    }

    /// Appends the sound of `samples` to `out`, 16-bit little-endian.
    pub fn push(&mut self, samples: &[Iq], out: &mut Vec<u8>) {
        for &sample in samples {
            let value = self.frequency(sample).clamp(-1.0, 1.0) * 32767.0;
            out.extend_from_slice(&(value.round() as i16).to_le_bytes());
        }
    }

    /// The channel's frequency at the next sample, of full scale.
    pub fn frequency(&mut self, sample: Iq) -> f32 {
        self.offset += (sample - self.offset) * self.follows;
        let sample = sample - self.offset;
        let step = (sample * self.last.conj()).arg();
        self.last = sample;
        step * self.scale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fm_is_the_frequency_of_the_channel_without_the_receivers_offset() {
        let rate = 24_000.0;
        let mut fm = Fm::new(rate, 6_000.0);
        // 1 kHz above the middle, with the receiver's offset beside it.
        let samples: Vec<Iq> = (0..10 * rate as usize)
            .map(|n| {
                let phase = std::f32::consts::TAU * 1000.0 * n as f32 / rate as f32;
                Iq::from_polar(0.5, phase) + Iq::new(0.2, -0.1)
            })
            .collect();
        let mut sound = Vec::new();
        fm.push(&samples, &mut sound);
        assert_eq!(sound.len(), samples.len() * 2);
        let last = i16::from_le_bytes([sound[sound.len() - 2], sound[sound.len() - 1]]);
        // 1 kHz of 6 kHz full scale.
        assert!((f32::from(last) - 32767.0 / 6.0).abs() < 30.0, "{last}");
    }
}
