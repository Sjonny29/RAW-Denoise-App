use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct HotParams {
    pub on: bool,
    pub threshold: i32,
}

impl Default for HotParams {
    fn default() -> Self {
        Self {
            on: true,
            threshold: 65,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct ChromaParams {
    pub on: bool,
    /// Removal reach / overall strength.
    pub strength: i32,
    /// How much genuine chroma detail is restored on top of the smoothed base.
    pub detail: i32,
    /// Strength of the shadow chroma neutraliser.
    pub neutral: i32,
    /// Scale the reach by the sensor noise model when one is available.
    pub auto_noise: bool,
}

impl Default for ChromaParams {
    fn default() -> Self {
        Self {
            on: true,
            strength: 80,
            detail: 65,
            neutral: 50,
            auto_noise: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct LumaParams {
    pub on: bool,
    pub strength: i32,
}

impl Default for LumaParams {
    fn default() -> Self {
        Self {
            on: false,
            strength: 35,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct RawParams {
    pub exposure: f32,
    pub shadows: i32,
    pub temp: i32,
    pub tint: i32,
}

impl Default for RawParams {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            shadows: 15,
            temp: 0,
            tint: 0,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Params {
    pub hot: HotParams,
    pub chroma: ChromaParams,
    pub luma: LumaParams,
    pub raw: RawParams,
}

impl Params {
    /// Cache key for the developed RAW planes: only the develop controls and
    /// the pre-demosaic hot-pixel pass affect them.
    pub fn develop_key(&self) -> String {
        format!(
            "raw|{}|{}|{}|{}|{}|{}",
            self.raw.exposure,
            self.raw.shadows,
            self.raw.temp,
            self.raw.tint,
            if self.hot.on { 1 } else { 0 },
            if self.hot.on { self.hot.threshold } else { 0 }
        )
    }

    pub fn original_key(&self) -> String {
        format!(
            "orig|{}|{}|{}|{}",
            self.raw.exposure, self.raw.shadows, self.raw.temp, self.raw.tint
        )
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ControlSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub default: f64,
    pub format: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct StageSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub enabled: bool,
    pub controls: Vec<ControlSpec>,
}

fn ctl(
    key: &'static str,
    label: &'static str,
    min: f64,
    max: f64,
    step: f64,
    default: f64,
    format: &'static str,
) -> ControlSpec {
    ControlSpec {
        key,
        label,
        min,
        max,
        step,
        default,
        format,
    }
}

/// Control metadata owned by the stage modules so the UI never has to guess
/// or duplicate ranges and defaults.
pub fn stage_specs() -> Vec<StageSpec> {
    let p = Params::default();
    vec![
        StageSpec {
            id: "hot",
            label: "Hot & Stuck Pixel Removal",
            enabled: p.hot.on,
            controls: vec![ctl(
                "threshold",
                "Impulse Sensitivity",
                5.0,
                100.0,
                1.0,
                p.hot.threshold as f64,
                "percent",
            )],
        },
        StageSpec {
            id: "chroma",
            label: "Linear Chroma Denoise",
            enabled: p.chroma.on,
            controls: vec![
                ctl(
                    "strength",
                    "Color Noise Removal",
                    0.0,
                    100.0,
                    1.0,
                    p.chroma.strength as f64,
                    "percent",
                ),
                ctl(
                    "detail",
                    "Color Detail",
                    0.0,
                    100.0,
                    1.0,
                    p.chroma.detail as f64,
                    "percent",
                ),
                ctl(
                    "neutral",
                    "Shadow Neutralizer",
                    0.0,
                    100.0,
                    1.0,
                    p.chroma.neutral as f64,
                    "percent",
                ),
            ],
        },
        StageSpec {
            id: "luma",
            label: "Luminance Grain Removal",
            enabled: p.luma.on,
            controls: vec![ctl(
                "strength",
                "Luminance Smoothing",
                0.0,
                100.0,
                1.0,
                p.luma.strength as f64,
                "percent",
            )],
        },
        StageSpec {
            id: "raw",
            label: "DNG RAW Develop",
            enabled: true,
            controls: vec![
                ctl(
                    "exposure",
                    "Exposure Compensation",
                    -2.0,
                    3.0,
                    0.1,
                    p.raw.exposure as f64,
                    "ev",
                ),
                ctl(
                    "shadows",
                    "Shadow Recovery (Tone Curve)",
                    0.0,
                    100.0,
                    1.0,
                    p.raw.shadows as f64,
                    "percent",
                ),
                ctl(
                    "temp",
                    "White Balance Temp",
                    -50.0,
                    50.0,
                    1.0,
                    p.raw.temp as f64,
                    "temp",
                ),
                ctl(
                    "tint",
                    "White Balance Tint (G <-> M)",
                    -50.0,
                    50.0,
                    1.0,
                    p.raw.tint as f64,
                    "tint",
                ),
            ],
        },
    ]
}
