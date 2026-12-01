use std::path::Path;

use serde::Serialize;
use tauri::{AppHandle, State};
use tauri::ipc::Response;

use crate::engine::params::{stage_specs as params_stage_specs, Params, StageSpec};
use crate::engine::pipeline::{Engine, RenderOutput};
use crate::engine::planes::PlanarImage;
use crate::engine::raw::dng::{self, CfaSensor};
use crate::engine::sample;
use crate::state::AppState;

#[derive(Serialize)]
pub struct ImageInfo {
    pub width: usize,
    pub height: usize,
    pub kind: &'static str,
    pub bits: u32,
    pub cfa: String,
    pub orientation: u32,
    pub name: String,
    pub path: Option<String>,
}

enum Decoded {
    Raw(CfaSensor),
    Rgb(PlanarImage),
}

fn cfa_name(pattern: [u32; 4]) -> String {
    pattern
        .iter()
        .map(|c| match c {
            0 => 'R',
            1 => 'G',
            2 => 'B',
            _ => '?',
        })
        .collect()
}

fn decode_path(path: &str) -> Result<Decoded, String> {
    let p = Path::new(path);
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let bytes = std::fs::read(p).map_err(|e| format!("Could not read file: {e}"))?;

    if matches!(ext.as_str(), "dng" | "tif" | "tiff") {
        if let Ok(sensor) = dng::parse(&bytes) {
            return Ok(Decoded::Raw(sensor));
        }
    }

    let img = image::load_from_memory(&bytes)
        .map_err(|e| format!("Could not decode image: {e}"))?;
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    let mut out = PlanarImage::new(w as usize, h as usize);
    for (i, px) in rgb.pixels().enumerate() {
        out.r[i] = px[0];
        out.g[i] = px[1];
        out.b[i] = px[2];
    }
    Ok(Decoded::Rgb(out))
}

fn info_from_engine(engine: &Engine, path: Option<String>) -> Result<ImageInfo, String> {
    let (width, height) = engine.info().ok_or("No image is loaded.")?;
    match engine.sensor_meta() {
        Some((bits, pattern)) => Ok(ImageInfo {
            width,
            height,
            kind: "raw",
            bits,
            cfa: cfa_name(pattern),
            orientation: 1,
            name: engine.name.clone(),
            path,
        }),
        None => Ok(ImageInfo {
            width,
            height,
            kind: "rgb",
            bits: 8,
            cfa: String::new(),
            orientation: 1,
            name: engine.name.clone(),
            path,
        }),
    }
}

fn file_stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("image")
        .to_string()
}

#[tauri::command]
pub fn stage_specs() -> Vec<StageSpec> {
    params_stage_specs()
}

/// File passed on the command line, so the frontend can open it on startup.
#[tauri::command]
pub fn startup_path(state: State<'_, AppState>) -> Option<String> {
    (*state.startup_path).clone()
}

#[tauri::command]
pub async fn pick_image() -> Option<String> {
    tauri::async_runtime::spawn_blocking(|| {
        rfd::FileDialog::new()
            .set_title("Open RAW or photo")
            .add_filter(
                "RAW / Photo",
                &["dng", "tif", "tiff", "png", "jpg", "jpeg", "webp"],
            )
            .pick_file()
            .map(|p| p.to_string_lossy().to_string())
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
pub async fn load_image(state: State<'_, AppState>, path: String) -> Result<ImageInfo, String> {
    let engine = state.engine.clone();
    let path_for_engine = path.clone();
    let name = file_stem(&path);

    tauri::async_runtime::spawn_blocking(move || {
        let decoded = decode_path(&path)?;
        let mut guard = engine
            .lock()
            .map_err(|_| "Engine state is unavailable.".to_string())?;
        match decoded {
            Decoded::Raw(sensor) => guard.set_raw(sensor, name, Some(path_for_engine)),
            Decoded::Rgb(img) => guard.set_rgb(img, name, Some(path_for_engine)),
        }
        info_from_engine(&guard, Some(path))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn load_sample(state: State<'_, AppState>) -> Result<ImageInfo, String> {
    let engine = state.engine.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let img = sample::high_iso_sample();
        let mut guard = engine
            .lock()
            .map_err(|_| "Engine state is unavailable.".to_string())?;
        guard.set_rgb(img, "high_iso_test_sample".to_string(), None);
        info_from_engine(&guard, None)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn render(
    state: State<'_, AppState>,
    params: Params,
) -> Result<Response, String> {
    let engine = state.engine.clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let mut guard = engine
            .lock()
            .map_err(|_| "Engine state is unavailable.".to_string())?;
        let out = guard.render(&params)?;
        Ok::<Vec<u8>, String>(pack_frame(out))
    })
    .await
    .map_err(|e| e.to_string())??;

    Ok(Response::new(bytes))
}

#[tauri::command]
pub async fn export_png(
    _app: AppHandle,
    state: State<'_, AppState>,
    params: Params,
) -> Result<Option<String>, String> {
    let engine = state.engine.clone();
    let suggested = {
        let guard = engine
            .lock()
            .map_err(|_| "Engine state is unavailable.".to_string())?;
        format!("{}_raw_denoise.png", guard.name)
    };

    let target = tauri::async_runtime::spawn_blocking(move || {
        rfd::FileDialog::new()
            .set_title("Export denoised PNG")
            .set_file_name(suggested)
            .add_filter("PNG image", &["png"])
            .save_file()
    })
    .await
    .map_err(|e| e.to_string())?;

    let Some(target) = target else {
        return Ok(None);
    };

    let out_path = target.to_string_lossy().to_string();
    let save_path = target.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let mut guard = engine
            .lock()
            .map_err(|_| "Engine state is unavailable.".to_string())?;
        let out = guard.render(&params)?;
        let img = &out.denoised;
        let mut rgb = image::RgbImage::new(img.width as u32, img.height as u32);
        for y in 0..img.height {
            for x in 0..img.width {
                let i = y * img.width + x;
                rgb.put_pixel(
                    x as u32,
                    y as u32,
                    image::Rgb([img.r[i], img.g[i], img.b[i]]),
                );
            }
        }
        rgb.save_with_format(&save_path, image::ImageFormat::Png)
            .map_err(|e| format!("Could not write PNG: {e}"))?;
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| e.to_string())??;

    Ok(Some(out_path))
}

fn pack_frame(out: RenderOutput) -> Vec<u8> {
    let denoised = out.denoised.to_rgba();
    let original = out.original.map(|o| o.to_rgba());

    let header = serde_json::json!({
        "width": out.denoised.width,
        "height": out.denoised.height,
        "ms": out.total_ms.round(),
        "repaired": out.repaired,
        "stages": {
            "develop": out.timings.develop.round(),
            "hot": out.timings.hot.round(),
            "chroma": out.timings.chroma.round(),
            "luma": out.timings.luma.round(),
        },
        "hasOriginal": original.is_some(),
        "origOffset": denoised.len(),
    });

    let header_bytes = serde_json::to_vec(&header).unwrap_or_default();
    let mut buf = Vec::with_capacity(4 + header_bytes.len() + denoised.len() + original.as_ref().map(|o| o.len()).unwrap_or(0));
    buf.extend_from_slice(&(header_bytes.len() as u32).to_le_bytes());
    buf.extend_from_slice(&header_bytes);
    buf.extend_from_slice(&denoised);
    if let Some(o) = original {
        buf.extend_from_slice(&o);
    }
    buf
}
