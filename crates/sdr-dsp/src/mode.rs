//! The modes a channel can be listened to in.

use crate::modulation::Modulation;

/// How a channel is demodulated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Narrow FM: radios, PMR, LPD, the amateurs' channels.
    Nfm,
    /// AM: the airband.
    Am,
    /// Broadcast FM.
    Wfm,
    /// The upper sideband: the amateurs above 10 MHz.
    Usb,
    /// The lower sideband.
    Lsb,
    /// Morse: a carrier keyed, heard as a tone.
    Cw,
}

impl Mode {
    /// The band's: broadcast FM in 87.5–108 MHz, AM in the airband
    /// (118–137 MHz), narrow FM elsewhere.
    pub fn of(hz: f64) -> Mode {
        if (87.5e6..108e6).contains(&hz) {
            Mode::Wfm
        } else if (118e6..137e6).contains(&hz) {
            Mode::Am
        } else {
            Mode::Nfm
        }
    }

    /// The one that makes a signal so modulated heard; none for data, a
    /// rattle in any, nor for a carrier, which may be a radio before its
    /// first word.
    pub fn for_modulation(modulation: Modulation) -> Option<Mode> {
        match modulation {
            Modulation::Am => Some(Mode::Am),
            Modulation::Fm => Some(Mode::Nfm),
            Modulation::Usb => Some(Mode::Usb),
            Modulation::Lsb => Some(Mode::Lsb),
            Modulation::Morse => Some(Mode::Cw),
            Modulation::Carrier | Modulation::Fsk | Modulation::Ook => None,
        }
    }

    /// NFM → AM → WFM → USB → LSB → CW → NFM.
    pub fn next(self) -> Mode {
        match self {
            Mode::Nfm => Mode::Am,
            Mode::Am => Mode::Wfm,
            Mode::Wfm => Mode::Usb,
            Mode::Usb => Mode::Lsb,
            Mode::Lsb => Mode::Cw,
            Mode::Cw => Mode::Nfm,
        }
    }

    /// The mode of this name, as the channels file has it.
    pub fn named(name: &str) -> Option<Mode> {
        let mut mode = Mode::Nfm;
        for _ in 0..6 {
            if mode.name().eq_ignore_ascii_case(name) {
                return Some(mode);
            }
            mode = mode.next();
        }
        None
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Nfm => "NFM",
            Mode::Am => "AM",
            Mode::Wfm => "WFM",
            Mode::Usb => "USB",
            Mode::Lsb => "LSB",
            Mode::Cw => "CW",
        }
    }

    /// The channel's width: what the squelch looks at, and the spectrum
    /// marks.
    pub fn width_hz(self) -> f64 {
        match self {
            Mode::Nfm => 12_500.0,
            Mode::Am => 10_000.0,
            Mode::Wfm => 200_000.0,
            Mode::Usb | Mode::Lsb => 3_000.0,
            Mode::Cw => 1_000.0,
        }
    }

    /// Where the channel's middle is from the frequency tuned to: a
    /// sideband is all on one side of it.
    pub fn middle_hz(self) -> f64 {
        match self {
            Mode::Usb => self.width_hz() / 2.0,
            Mode::Lsb => -self.width_hz() / 2.0,
            _ => 0.0,
        }
    }

    /// Whether a squelch holds the sound. Broadcast FM has none: a station
    /// is on all the time. Nor have a sideband and Morse: they are weak and
    /// full of pauses, and the squelch leaves out the receiver's spike on
    /// the band's centre, which is most of so narrow a channel there.
    pub fn squelched(self) -> bool {
        matches!(self, Mode::Nfm | Mode::Am)
    }

    /// Whether tens of hertz are heard: a sideband off its frequency is
    /// another voice.
    pub fn finely_tuned(self) -> bool {
        matches!(self, Mode::Usb | Mode::Lsb | Mode::Cw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_is_found_by_its_name() {
        for name in ["NFM", "AM", "WFM", "USB", "LSB", "CW"] {
            assert_eq!(Mode::named(name).map(Mode::name), Some(name));
        }
        assert_eq!(Mode::named("usb"), Some(Mode::Usb));
        assert_eq!(Mode::named("DMR"), None);
    }
}
