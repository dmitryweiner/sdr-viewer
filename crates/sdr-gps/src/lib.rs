//! A client of `gpsd` (its JSON over TCP, port 2947): where the receiver
//! is and the satellites' time, and the distances from it.

pub mod client;
pub mod clock;
pub mod place;
pub mod report;

pub use place::{Place, ahead, distance_m};
pub use report::{Fix, GpsUpdate, Mode, Sky};
