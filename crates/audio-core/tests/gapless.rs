//! Prueba de integración de reproducción **True Gapless** y precarga dual (`DualSourcePreloader`).

use std::f64::consts::TAU;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use audio_core::{DsdOutputMode, DualSourcePreloader, open_decoder};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn write_sine_segment_wav(
    sample_rate: u32,
    freq_hz: f64,
    start_frame: usize,
    num_frames: usize,
) -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "terminal_hifi_gapless_{}_{}.wav",
        std::process::id(),
        id
    ));

    let data_size = (num_frames * 4) as u32;
    let mut f = File::create(&path).unwrap();
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(36 + data_size).to_le_bytes()).unwrap();
    f.write_all(b"WAVE").unwrap();
    f.write_all(b"fmt ").unwrap();
    f.write_all(&16u32.to_le_bytes()).unwrap();
    f.write_all(&1u16.to_le_bytes()).unwrap();
    f.write_all(&2u16.to_le_bytes()).unwrap();
    f.write_all(&sample_rate.to_le_bytes()).unwrap();
    f.write_all(&(sample_rate * 4).to_le_bytes()).unwrap();
    f.write_all(&4u16.to_le_bytes()).unwrap();
    f.write_all(&16u16.to_le_bytes()).unwrap();
    f.write_all(b"data").unwrap();
    f.write_all(&data_size.to_le_bytes()).unwrap();

    let mut pcm = Vec::with_capacity(num_frames * 4);
    for i in 0..num_frames {
        let t = (start_frame + i) as f64 / f64::from(sample_rate);
        let s = 0.5 * (TAU * freq_hz * t).sin();
        let q = (s * 32_767.0).round() as i16;
        pcm.extend_from_slice(&q.to_le_bytes());
        pcm.extend_from_slice(&q.to_le_bytes());
    }
    f.write_all(&pcm).unwrap();
    path
}

#[test]
fn dual_source_preloader_preserves_exact_phase_across_track_boundary() {
    let sr = 48_000;
    let frames_a = 4800;
    let frames_b = 4800;
    let wav_a = write_sine_segment_wav(sr, 440.0, 0, frames_a);
    let wav_b = write_sine_segment_wav(sr, 440.0, frames_a, frames_b);

    let mut dec_a = open_decoder(&wav_a).expect("abrir pista A");
    let mut preloader = DualSourcePreloader::new();
    preloader.preload_async(wav_b.clone(), DsdOutputMode::DoP);
    thread::sleep(Duration::from_millis(50));

    let mut samples_a = Vec::new();
    let mut chunk = Vec::new();
    loop {
        let n = dec_a.read(&mut chunk).expect("leer A");
        if n == 0 {
            break;
        }
        samples_a.extend_from_slice(&chunk);
    }

    let mut next = preloader
        .take_ready_or_load(DsdOutputMode::DoP)
        .expect("tomar precargada B")
        .expect("pista B presente");

    let mut samples_b = next.initial_pcm;
    loop {
        let n = next.decoder.read(&mut chunk).expect("leer B");
        if n == 0 {
            break;
        }
        samples_b.extend_from_slice(&chunk);
    }

    let _ = fs::remove_file(&wav_a);
    let _ = fs::remove_file(&wav_b);

    assert_eq!(samples_a.len(), frames_a * 2);
    assert_eq!(samples_b.len(), frames_b * 2);

    // Continuidad de fase exacta en la frontera Track A -> Track B.
    let last_l = samples_a[samples_a.len() - 2] as f64 / 2_147_483_648.0;
    let first_l = samples_b[0] as f64 / 2_147_483_648.0;
    let max_step = TAU * 440.0 / f64::from(sr) * 0.5 + 0.002;
    assert!(
        (first_l - last_l).abs() <= max_step,
        "discontinuidad en frontera gapless: last={last_l}, first={first_l}, max_step={max_step}"
    );
}
