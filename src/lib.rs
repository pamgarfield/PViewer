//! PViewer core library: everything that can be tested without a window.
//!
//! Inside this crate the `image` module is ours; the external decoder crate is always
//! written with a leading `::` (`::image::RgbaImage`).

pub mod app;
pub mod cli;
pub mod config;
pub mod fileops;
pub mod image;
pub mod logging;
pub mod navigation;
pub mod platform;
pub mod text;
