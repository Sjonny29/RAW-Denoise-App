//! Headless parity renderer: runs the shipped Rust engine over a DNG or photo
//! and writes PNGs so they can be diffed against the reference HTML build.
//!
//! Usage:
//!   cargo run --release --example parity -- <input.dng> <out-dir>
//!   cargo run --release --example parity -- --photo <input.png> <out-dir>

#![allow(dead_code)]

#[path = "../src/engine/mod.rs"]
mod engine;

use engine::params::{ChromaParams, HotParams, LumaParams, Params, RawParams};
use engine::pipeline::Engine;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let photo = args.get(1).map(|s| s == "--photo").unwrap_or(false);
    let expected = if photo { 4 } else { 3 };
    if args.len() < expected {
        eprintln!("usage: parity [--photo] <input> <out-dir>");
        std::process::exit(2);
    }
    let input = if photo { &args[2] } else { &args[1] };
    let out_dir = Path::new(if photo { &args[3] } else { &args[2] });
    std::fs::create_dir_all(out_dir).expect("create out dir");

    let defaults = Params::default();
    let mut cases: Vec<(&str, Params)> = Vec::new();

    if photo {
        let img = image::open(input).expect("decode photo").to_rgba8();
        let (pw, ph) = img.dimensions();
        println!("photo {pw}x{ph}");
        let src = engine::planes::PlanarImage::from_rgba(
            pw as usize,
            ph as usize,
            img.as_raw(),
        );

        cases.push(("defaults", defaults.clone()));

        let mut maxed = defaults.clone();
        maxed.hot = HotParams {
            on: true,
            threshold: 100,
        };
        maxed.chroma = ChromaParams {
            on: true,
            strength: 100,
            detail: 100,
            neutral: 100,
            auto_noise: true,
        };
        maxed.luma = LumaParams {
            on: true,
            strength: 100,
        };
        cases.push(("max", maxed));

        let mut off = defaults.clone();
        off.hot = HotParams {
            on: false,
            threshold: 65,
        };
        off.chroma = ChromaParams {
            on: false,
            strength: 80,
            detail: 50,
            neutral: 50,
            auto_noise: true,
        };
        off.luma = LumaParams {
            on: false,
            strength: 35,
        };
        cases.push(("off", off));

        let mut luma_only = defaults.clone();
        luma_only.hot = HotParams {
            on: false,
            threshold: 65,
        };
        luma_only.chroma = ChromaParams {
            on: false,
            strength: 80,
            detail: 50,
            neutral: 50,
            auto_noise: true,
        };
        luma_only.luma = LumaParams {
            on: true,
            strength: 80,
        };
        cases.push(("luma", luma_only));

        for (name, params) in cases {
            let mut eng = Engine::default();
            eng.set_rgb(src.clone(), "photo".to_string(), None);
            let out = eng.render(&params).expect("render");
            let rgba = out.denoised.to_rgba();
            let path = out_dir.join(format!("rust_{name}.png"));
            image::save_buffer(
                &path,
                &rgba,
                out.denoised.width as u32,
                out.denoised.height as u32,
                image::ExtendedColorType::Rgba8,
            )
            .expect("save png");
            println!(
                "{name}: {}x{} repaired={} {:.1} ms -> {}",
                out.denoised.width,
                out.denoised.height,
                out.repaired,
                out.total_ms,
                path.display()
            );
        }
        return;
    }

    let data = std::fs::read(input).expect("read dng");
    let sensor = engine::raw::dng::parse(&data).expect("parse dng");
    println!(
        "sensor {}x{} bits={} pattern={:?} black={:?} white={} neutral={:?} cm1={}",
        sensor.width,
        sensor.height,
        sensor.bits_per_sample,
        sensor.cfa_pattern,
        sensor.black_level,
        sensor.white_level,
        sensor.as_shot_neutral,
        sensor.color_matrix1.is_some()
    );

    cases.push(("defaults", defaults.clone()));

    let mut maxed = defaults.clone();
    maxed.hot = HotParams {
        on: true,
        threshold: 100,
    };
    maxed.chroma = ChromaParams {
        on: true,
        strength: 100,
        detail: 100,
        neutral: 100,
        auto_noise: true,
    };
    maxed.luma = LumaParams {
        on: true,
        strength: 100,
    };
    cases.push(("max", maxed));

    let mut off = defaults.clone();
    off.hot = HotParams {
        on: false,
        threshold: 65,
    };
    off.chroma = ChromaParams {
        on: false,
        strength: 80,
        detail: 50,
        neutral: 50,
        auto_noise: true,
    };
    off.luma = LumaParams {
        on: false,
        strength: 35,
    };
    cases.push(("off", off));

    let mut develop = defaults.clone();
    develop.luma = LumaParams {
        on: true,
        strength: 35,
    };
    develop.raw = RawParams {
        exposure: 1.5,
        shadows: 60,
        temp: 30,
        tint: -20,
    };
    cases.push(("develop", develop));

    let mut luma_only = defaults.clone();
    luma_only.hot = HotParams {
        on: false,
        threshold: 65,
    };
    luma_only.chroma = ChromaParams {
        on: false,
        strength: 80,
        detail: 50,
        neutral: 50,
        auto_noise: true,
    };
    luma_only.luma = LumaParams {
        on: true,
        strength: 80,
    };
    cases.push(("luma", luma_only));

    let mut hot_only = defaults.clone();
    hot_only.chroma = ChromaParams {
        on: false,
        strength: 80,
        detail: 50,
        neutral: 50,
        auto_noise: true,
    };
    hot_only.luma = LumaParams {
        on: false,
        strength: 35,
    };
    cases.push(("hot", hot_only));

    for (name, params) in cases {
        let mut eng = Engine::default();
        eng.set_raw(sensor.clone(), "synthetic".to_string(), None);
        let out = eng.render(&params).expect("render");
        let rgba = out.denoised.to_rgba();
        let path = out_dir.join(format!("rust_{name}.png"));
        image::save_buffer(
            &path,
            &rgba,
            out.denoised.width as u32,
            out.denoised.height as u32,
            image::ExtendedColorType::Rgba8,
        )
        .expect("save png");
        println!(
            "{name}: {}x{} repaired={} {:.1} ms -> {}",
            out.denoised.width,
            out.denoised.height,
            out.repaired,
            out.total_ms,
            path.display()
        );
    }
}
