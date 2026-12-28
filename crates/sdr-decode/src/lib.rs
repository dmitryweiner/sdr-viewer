//! Decoders: what is sent, read from the samples. For now the bridge to
//! `rtl_433`, which hears a window of the band the app receives — only
//! one process can open the RTL-SDR, so the app hands it the samples —
//! and tells what it decoded as plain types for the interface.

pub mod acars;
pub mod adsb;
pub mod ais;
pub mod aprs;
pub mod auto;
pub mod bridge;
pub mod fm;
pub mod listen;
pub mod pocsag;
pub mod rds;
pub mod repeats;
pub mod rtl433;
pub mod sonde;
pub mod timeline;
pub mod vdl2;
pub mod window;

use std::time::Duration;

use bridge::Decoder;

/// A transmission a decoder read.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    /// When it began, in the stream's time.
    pub start: Duration,
    /// Whether `start` is its place in the samples the decoder was given;
    /// when not, it is when the decoder told it, a fraction of a second
    /// late: AIS-catcher tells no place.
    pub placed: bool,
    /// Which decoder read it: `rtl_433`'s models are the devices' names.
    pub decoder: Decoder,
    pub device: Device,
    /// What it said besides who it is, in the order told, as text:
    /// ("temperature_C", "23.4").
    pub fields: Vec<(String, String)>,
    /// Where it was heard, hertz.
    pub freq_hz: Option<f64>,
    /// Its level and its height above the noise, dB.
    pub rssi_db: Option<f32>,
    pub snr_db: Option<f32>,
    /// The line the decoder wrote, as it wrote it.
    pub json: String,
}

/// Who sent a message: its model, and the channel and id it told, if any.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Device {
    pub model: String,
    pub channel: Option<String>,
    pub id: Option<String>,
}
