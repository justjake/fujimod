//! EXR II JPEG channels 8/9. Firmware owns file metadata; encoder DMA emits
//! a complete baseline JPEG from SOI through EOI.
pub mod decoder;
pub mod encoder;
pub mod exr_pro;
pub use decoder::Decoder;
pub use encoder::Encoder;
pub use exr_pro::ExrProJpeg;
#[cfg(test)]
mod tests;
