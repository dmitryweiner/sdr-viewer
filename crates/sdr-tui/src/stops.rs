//! The decoders' bands, which `[` and `]` on screen 8 step through: one
//! stop a decoder, in order of frequency and round. The decoder follows
//! the band (`bridge::decoder_of`), so a stop is only where to tune — and,
//! for `rtl_433`, where its window is.

use sdr_decode::bridge::{Decoder, Frequencies};
use sdr_decode::{acars, adsb, ais, vdl2};

/// How far above its channel a stop of a channel's decoder is tuned: the
/// receiver's spike, at the band's centre, stays out of the channel and
/// out of `rtl_433`'s window (±125 kHz).
pub const BESIDE_HZ: f64 = 300e3;

/// Where RDS is heard: a centre in the broadcast band, whose stations
/// the bridge then hears in turn.
pub const RDS_HZ: f64 = 100e6;

/// Two centres closer than this are the same stop.
const SAME_HZ: f64 = 1e3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stop {
    pub decoder: Decoder,
    pub center_hz: f64,
    /// `rtl_433`'s window, put on its frequency at its stop.
    pub window_hz: Option<f64>,
}

/// Every stop, lowest first.
pub fn stops(frequencies: &Frequencies) -> Vec<Stop> {
    let stop = |decoder, center_hz| Stop {
        decoder,
        center_hz,
        window_hz: None,
    };
    let mut stops = vec![
        stop(Decoder::Rds, RDS_HZ),
        stop(Decoder::Aprs, frequencies.aprs_hz + BESIDE_HZ),
        stop(Decoder::Ais, ais::CENTER_HZ),
        stop(Decoder::Acars, acars::CENTER_HZ),
        stop(Decoder::Vdl2, vdl2::CENTER_HZ + BESIDE_HZ),
        stop(Decoder::Pocsag, frequencies.pager_hz + BESIDE_HZ),
        stop(Decoder::Sonde, frequencies.sonde_hz + BESIDE_HZ),
        Stop {
            window_hz: Some(frequencies.window_hz),
            ..stop(Decoder::Rtl433, frequencies.window_hz + BESIDE_HZ)
        },
        stop(Decoder::Adsb, adsb::FREQ_HZ),
    ];
    stops.sort_by(|a, b| a.center_hz.total_cmp(&b.center_hz));
    stops
}

/// The stop after `center_hz` upwards (`up`) or downwards, round: the
/// nearest whatever the band is now, a stop's neighbour on a stop.
pub fn next(frequencies: &Frequencies, center_hz: f64, up: bool) -> Stop {
    let stops = stops(frequencies);
    let found = if up {
        stops
            .iter()
            .find(|stop| stop.center_hz > center_hz + SAME_HZ)
    } else {
        stops
            .iter()
            .rev()
            .find(|stop| stop.center_hz < center_hz - SAME_HZ)
    };
    let round = if up { stops.first() } else { stops.last() };
    *found.or(round).expect("there are stops")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdr_decode::bridge::decoder_of;

    const RATE: u32 = 2_400_000;

    fn centres(stops: &[Stop]) -> Vec<f64> {
        stops.iter().map(|stop| stop.center_hz).collect()
    }

    #[test]
    fn a_stop_a_decoder_lowest_first_channels_beside_the_spike() {
        let stops = stops(&Frequencies::default());
        assert_eq!(
            centres(&stops),
            [
                100e6, 130.94e6, 137.1125e6, 145.1e6, 162e6, 166.65e6, 405.6e6, 434.22e6, 1090e6
            ]
        );
        let window: Vec<_> = stops.iter().map(|stop| stop.window_hz).collect();
        assert_eq!(
            window,
            [
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(433.92e6),
                None
            ]
        );
    }

    #[test]
    fn each_stop_s_band_is_heard_by_its_decoder() {
        for frequencies in [
            Frequencies::default(),
            Frequencies {
                aprs_hz: 144.39e6,
                pager_hz: 152.48e6,
                sonde_hz: 402.7e6,
                window_hz: 315e6,
            },
        ] {
            for stop in stops(&frequencies) {
                assert_eq!(
                    decoder_of(stop.center_hz, RATE, &frequencies),
                    stop.decoder,
                    "{stop:?}"
                );
            }
        }
    }

    #[test]
    fn another_region_s_frequencies_keep_the_order_of_frequency() {
        let frequencies = Frequencies {
            window_hz: 315e6,
            ..Frequencies::default()
        };
        let stops = stops(&frequencies);
        let sensors = stops.iter().find(|stop| stop.decoder == Decoder::Rtl433);
        assert_eq!(sensors.map(|stop| stop.center_hz), Some(315.3e6));
        assert!(centres(&stops).is_sorted());
    }

    #[test]
    fn brackets_go_to_the_nearest_stop_either_way_and_round() {
        let frequencies = Frequencies::default();
        let at = |hz, up| next(&frequencies, hz, up).center_hz;
        // Off every stop: the nearest above or below.
        assert_eq!(at(433.92e6, true), 434.22e6);
        assert_eq!(at(433.92e6, false), 405.6e6);
        // On a stop: its neighbours.
        assert_eq!(at(162e6, true), 166.65e6);
        assert_eq!(at(162e6, false), 145.1e6);
        assert_eq!(at(162.0005e6, false), 145.1e6);
        // Round at either end.
        assert_eq!(at(1090e6, true), 100e6);
        assert_eq!(at(100e6, false), 1090e6);
        assert_eq!(at(1500e6, true), 100e6);
        assert_eq!(at(50e6, false), 1090e6);
    }
}
