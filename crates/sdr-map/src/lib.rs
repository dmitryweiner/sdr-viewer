//! The world map for the sources that tell where they are: Natural
//! Earth's land and cities compiled in (`data`), what part of it a view
//! shows and where a place is on it (`view`), and which of its pixels
//! are land (`land`).

pub mod data;
pub mod land;
pub mod view;

pub use data::{City, World, world};
pub use land::{LandCache, land};
pub use view::View;
