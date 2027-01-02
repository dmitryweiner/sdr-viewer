//! Screens, keys and widgets of the console interface.

pub mod alerts;
pub mod app;
pub mod axis;
mod axis_ui;
pub mod channels;
mod channels_ui;
pub mod decoders;
mod decoders_ui;
pub mod density;
mod density_ui;
pub mod fragment;
pub mod gps;
pub mod kind;
mod layout;
mod lines;
pub mod log;
mod log_ui;
pub mod map;
mod map_ui;
pub mod mesh;
mod mesh_ui;
pub mod panorama;
mod panorama_ui;
pub mod period;
mod period_ui;
pub mod spectrum;
mod spectrum_ui;
pub mod stops;
mod style;
mod ticks;
pub mod trail;
pub mod ui;

pub use app::{App, Command, Screen, SourceState, SourceStatus};
