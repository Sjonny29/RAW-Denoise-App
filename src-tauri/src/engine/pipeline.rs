//! Stage registry and render orchestration.

use std::time::Instant;

use super::params::Params;
use super::planes::{LinearImage, PlanarImage, Ycbcr};
use super::raw::develop;
use super::raw::dng::CfaSensor;
use super::stages::chroma_denoise::ChromaNoise;
use super::stages::{chroma_denoise, hot_pixel, luma_denoise};
use super::stages::StageTimings;

pub enum Source {
    Raw(CfaSensor),
    Rgb(PlanarImage),
}

struct LinearCache {
    key: String,
    linear: LinearImage,
    repaired: usize,
    noise: ChromaNoise,
}

#[derive(Default)]
pub struct Engine {
    source: Option<Source>,
    pub name: String,
    pub path: Option<String>,
    plane_cache: Option<LinearCache>,
    original_key: Option<String>,
}

pub struct RenderOutput {
    pub denoised: PlanarImage,
    pub original: Option<PlanarImage>,
    pub repaired: usize,
    pub timings: StageTimings,
    pub total_ms: f64,
}

impl Engine {
    pub fn is_raw(&self) -> bool {
        matches!(self.source, Some(Source::Raw(_)))
    }

    pub fn info(&self) -> Option<(usize, usize)> {
        match &self.source {
            Some(Source::Raw(s)) => {
                let swap = (5..=8).contains(&s.orientation);
                Some(if swap {
                    (s.height, s.width)
                } else {
                    (s.width, s.height)
                })
            }
            Some(Source::Rgb(i)) => Some((i.width, i.height)),
            None => None,
        }
    }

    pub fn sensor_meta(&self) -> Option<(u32, [u32; 4])> {
        match &self.source {
            Some(Source::Raw(s)) => Some((s.bits_per_sample, s.cfa_pattern)),
            _ => None,
        }
    }

    pub fn set_raw(&mut self, sensor: CfaSensor, name: String, path: Option<String>) {
        self.source = Some(Source::Raw(sensor));
        self.name = name;
        self.path = path;
        self.plane_cache = None;
        self.original_key = None;
    }

    pub fn set_rgb(&mut self, img: PlanarImage, name: String, path: Option<String>) {
        self.source = Some(Source::Rgb(img));
        self.name = name;
        self.path = path;
        self.plane_cache = None;
        self.original_key = None;
    }

    pub fn render(&mut self, params: &Params) -> Result<RenderOutput, String> {
        let started = Instant::now();
        let mut timings = StageTimings::default();

        let (mut img, original, repaired) = if self.is_raw() {
            self.render_raw(params, &mut timings)?
        } else {
            match &self.source {
                Some(Source::Rgb(src)) => {
                    let source = src.clone();
                    let mut img = source.clone();
                    let t = Instant::now();
                    let repaired = if params.hot.on {
                        hot_pixel::clean_rgb(&mut img, params.hot.threshold)
                    } else {
                        0
                    };
                    timings.hot = t.elapsed().as_secs_f64() * 1000.0;

                    if params.chroma.on && params.chroma.strength > 0 {
                        let t = Instant::now();
                        let mut linear = LinearImage::from_srgb(&img);
                        let noise = ChromaNoise::from_image(&linear);
                        chroma_denoise::apply(&mut linear, &params.chroma, &noise);
                        img = linear.to_srgb();
                        timings.chroma = t.elapsed().as_secs_f64() * 1000.0;
                    }

                    (img, Some(source), repaired)
                }
                _ => return Err("No image is loaded.".into()),
            }
        };

        // Luminance works on the display-referred image so it can follow the
        // tone curve; the colour stage already ran in linear light above.
        if params.luma.on && params.luma.strength > 0 {
            let mut ycc = Ycbcr::from_image(&img);
            let t = Instant::now();
            luma_denoise::apply(&mut ycc, &params.luma);
            timings.luma = t.elapsed().as_secs_f64() * 1000.0;
            ycc.write_to(&mut img);
        }

        Ok(RenderOutput {
            denoised: img,
            original,
            repaired,
            timings,
            total_ms: started.elapsed().as_secs_f64() * 1000.0,
        })
    }

    fn render_raw(
        &mut self,
        params: &Params,
        timings: &mut StageTimings,
    ) -> Result<(PlanarImage, Option<PlanarImage>, usize), String> {
        let key = params.develop_key();
        let original_key = params.original_key();

        let cached = self
            .plane_cache
            .as_ref()
            .filter(|c| c.key == key)
            .map(|c| (c.linear.clone(), c.noise, c.repaired));

        let (mut linear, noise, repaired) = match cached {
            Some(v) => v,
            None => {
                let sensor = match &self.source {
                    Some(Source::Raw(s)) => s,
                    _ => return Err("No RAW image is loaded.".into()),
                };
                let t = Instant::now();
                let mut work = develop::normalize(sensor, &params.raw);
                let t_hot = Instant::now();
                let repaired = if params.hot.on && params.hot.threshold > 0 {
                    hot_pixel::clean_cfa(
                        &mut work.cfa,
                        sensor.width,
                        sensor.height,
                        sensor.cfa_pattern,
                        work.eq_by_sub,
                        params.hot.threshold as f32 / 100.0,
                    )
                } else {
                    0
                };
                timings.hot = t_hot.elapsed().as_secs_f64() * 1000.0;
                let dev = develop::develop_linear(sensor, work);
                let noise = ChromaNoise::from_sensor(sensor, dev.wb_gains, &dev.matrix)
                    .unwrap_or_else(|| ChromaNoise::from_image(&dev.linear));
                timings.develop = t.elapsed().as_secs_f64() * 1000.0;

                let linear = dev.linear;
                self.plane_cache = Some(LinearCache {
                    key,
                    linear: linear.clone(),
                    repaired,
                    noise,
                });
                (linear, noise, repaired)
            }
        };

        let orientation = match &self.source {
            Some(Source::Raw(s)) => s.orientation,
            _ => 1,
        };

        if params.chroma.on && params.chroma.strength > 0 {
            let t = Instant::now();
            chroma_denoise::apply(&mut linear, &params.chroma, &noise);
            timings.chroma = t.elapsed().as_secs_f64() * 1000.0;
        }

        let img = develop::encode(
            &linear,
            params.raw.shadows as f32 / 100.0,
            orientation,
        );

        // The un-denoised view only depends on the RAW develop controls. It is
        // only shipped when those controls changed, so the viewer keeps its
        // existing "before" frame.
        let original = if self.original_key.as_deref() == Some(original_key.as_str()) {
            None
        } else {
            let sensor = match &self.source {
                Some(Source::Raw(s)) => s,
                _ => return Err("No RAW image is loaded.".into()),
            };
            let work = develop::normalize(sensor, &params.raw);
            let dev = develop::develop_linear(sensor, work);
            let img = develop::encode(&dev.linear, params.raw.shadows as f32 / 100.0, orientation);
            self.original_key = Some(original_key);
            Some(img)
        };

        Ok((img, original, repaired))
    }
}
