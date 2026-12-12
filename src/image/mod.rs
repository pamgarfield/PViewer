//! Image pipeline: format registry, decoders, cache, metadata.

pub mod acrylic;
pub mod batch;
pub mod cache;
pub mod decoder;
pub mod isobmff_crop;
pub mod jpeg_info;
pub mod lossless_jpeg;
pub mod metadata;
pub mod processor;
pub mod registry;

mod codecs;
