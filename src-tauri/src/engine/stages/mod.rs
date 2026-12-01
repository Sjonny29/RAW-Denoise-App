pub mod chroma_denoise;
pub mod hot_pixel;
pub mod luma_denoise;

use serde::Serialize;

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct StageTimings {
    pub develop: f64,
    pub hot: f64,
    pub chroma: f64,
    pub luma: f64,
}
