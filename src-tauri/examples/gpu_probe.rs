//! Which GPU (if any) Voxelle would use on this machine, and which backend a model load with
//! "Use GPU" on actually ends up on.
//!
//!   cargo run --example gpu_probe --features gpu-vulkan -- [--model <file.bin>]
//!
//! To simulate a PC without a usable GPU, hide every Vulkan device from ggml:
//!   set GGML_VK_VISIBLE_DEVICES=" "   (cmd; a lone space lists no devices)

use std::time::Instant;

use voxelle_core::asr::{gpu_devices, CancelToken, LoadOptions, SpeechBackend, WhisperBackend, GPU_COMPILED};
use voxelle_core::hardware::current_profile;

fn main() {
    let model = std::env::args().skip_while(|a| a != "--model").nth(1);

    let t = Instant::now();
    let gpus = gpu_devices();
    println!("gpu build: {GPU_COMPILED}; enumeration took {} ms", t.elapsed().as_millis());
    if gpus.is_empty() {
        println!("usable GPUs: none");
    }
    for (i, g) in gpus.iter().enumerate() {
        println!("usable GPU {i}: {} ({} MB, integrated: {})", g.name, g.memory_mb, g.integrated);
    }
    println!("hardware profile: {}", serde_json::to_string(&current_profile()).unwrap());

    let Some(model) = model else { return };
    let mut asr = WhisperBackend::new();
    let t = Instant::now();
    asr.load(model.as_ref(), &LoadOptions { use_gpu: true, threads: voxelle_core::asr::default_threads() })
        .expect("model load");
    let caps = asr.capabilities();
    println!(
        "loaded with Use GPU on in {} ms -> gpu_active: {}, gpu_device: {:?}",
        t.elapsed().as_millis(),
        caps.gpu_active,
        caps.gpu_device
    );
    let pcm: Vec<f32> = (0..32_000).map(|i| 0.04 * (i as f32 * 0.0864).sin()).collect();
    for run in 1..=2 {
        let t = Instant::now();
        let _ = asr.transcribe(&pcm, Some("en"), &CancelToken::default());
        println!("2 s clip, run {run}: {} ms", t.elapsed().as_millis());
    }
}
