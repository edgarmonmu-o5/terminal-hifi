//! Pruebas de integración end-to-end para archivos `.dsf` (DSD64) en modo DoP v1.1
//! y en modo fallback DSD → PCM (decimador FIR en C++17), incluyendo `seek`.

use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use audio_core::{DsdOutputMode, StreamFormat, open_decoder_with_dsd_mode};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Escribe un archivo `.dsf` estéreo DSD64 sintético con `num_groups` grupos de bloques de 4096 B/ch.
fn write_temp_dsf(ch0_bytes: &[u8], ch1_bytes: &[u8]) -> PathBuf {
    assert_eq!(ch0_bytes.len(), ch1_bytes.len());
    assert_eq!(ch0_bytes.len() % 4096, 0);

    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "terminal_hifi_dsf_test_{}_{}.dsf",
        std::process::id(),
        id
    ));

    let block_size = 4096usize;
    let groups = ch0_bytes.len() / block_size;
    let data_len = (ch0_bytes.len() + ch1_bytes.len()) as u64;
    let sample_count = (ch0_bytes.len() as u64) * 8;

    let mut f = File::create(&path).expect("crear dsf temporal");
    // Chunk "DSD " (28 bytes)
    f.write_all(b"DSD ").unwrap();
    f.write_all(&28u64.to_le_bytes()).unwrap();
    f.write_all(&(92u64 + data_len).to_le_bytes()).unwrap();
    f.write_all(&0u64.to_le_bytes()).unwrap();

    // Chunk "fmt " (52 bytes)
    f.write_all(b"fmt ").unwrap();
    f.write_all(&52u64.to_le_bytes()).unwrap();
    f.write_all(&1u32.to_le_bytes()).unwrap(); // version
    f.write_all(&0u32.to_le_bytes()).unwrap(); // format_id = DSD raw
    f.write_all(&2u32.to_le_bytes()).unwrap(); // stereo
    f.write_all(&2u32.to_le_bytes()).unwrap(); // channels = 2
    f.write_all(&2_822_400u32.to_le_bytes()).unwrap(); // DSD64
    f.write_all(&1u32.to_le_bytes()).unwrap(); // bits_per_sample = 1 (LSB-first)
    f.write_all(&sample_count.to_le_bytes()).unwrap();
    f.write_all(&(block_size as u32).to_le_bytes()).unwrap();
    f.write_all(&0u32.to_le_bytes()).unwrap();

    // Chunk "data"
    f.write_all(b"data").unwrap();
    f.write_all(&(12u64 + data_len).to_le_bytes()).unwrap();
    for g in 0..groups {
        let s = g * block_size;
        let e = s + block_size;
        f.write_all(&ch0_bytes[s..e]).unwrap();
        f.write_all(&ch1_bytes[s..e]).unwrap();
    }
    f.flush().unwrap();
    path
}

#[test]
fn decode_dsf_dop_reverses_lsb_bits_and_alternates_markers() {
    let mut ch0 = vec![0x69u8; 4096];
    let mut ch1 = vec![0x69u8; 4096];
    // Primeros 4 bytes de prueba (LSB-first en archivo):
    ch0[0] = 0x80; // reverse_bits -> 0x01
    ch0[1] = 0x40; // reverse_bits -> 0x02
    ch0[2] = 0x20; // reverse_bits -> 0x04
    ch0[3] = 0x10; // reverse_bits -> 0x08

    ch1[0] = 0xF0; // reverse_bits -> 0x0F
    ch1[1] = 0x0F; // reverse_bits -> 0xF0
    ch1[2] = 0xAA; // reverse_bits -> 0x55
    ch1[3] = 0x55; // reverse_bits -> 0xAA

    let path = write_temp_dsf(&ch0, &ch1);
    let mut dec = open_decoder_with_dsd_mode(&path, DsdOutputMode::DoP).expect("abrir DSF DoP");

    assert_eq!(
        dec.format(),
        StreamFormat {
            sample_rate: 176_400,
            channels: 2,
            bits_per_sample: 24,
            is_float: false,
            is_dop: true,
        }
    );

    let mut buf = Vec::new();
    let frames = dec.read(&mut buf).expect("leer bloque DoP");
    assert_eq!(frames, 2048);

    // Frame 0: marcador 0x05 en ambos canales.
    assert_eq!(buf[0] as u32, 0x0501_0200);
    assert_eq!(buf[1] as u32, 0x050F_F000);
    // Frame 1: marcador 0xFA en ambos canales.
    assert_eq!(buf[2] as u32, 0xFA04_0800);
    assert_eq!(buf[3] as u32, 0xFA55_AA00);

    // Siguiente lectura debe dar EOS (0).
    assert_eq!(dec.read(&mut buf).expect("EOF DoP"), 0);

    let _ = fs::remove_file(&path);
}

#[test]
fn decode_dsf_pcm_fallback_cpp_fir_and_seek() {
    let ch0 = vec![0x69u8; 4096 * 2];
    let ch1 = vec![0x69u8; 4096 * 2];
    let path = write_temp_dsf(&ch0, &ch1);

    let mut dec = open_decoder_with_dsd_mode(
        &path,
        DsdOutputMode::Pcm {
            target_rate: 88_200,
        },
    )
    .expect("abrir DSF en modo PCM FIR");

    assert_eq!(
        dec.format(),
        StreamFormat {
            sample_rate: 88_200,
            channels: 2,
            bits_per_sample: 24,
            is_float: false,
            is_dop: false,
        }
    );

    let mut buf = Vec::new();
    let mut total_frames = 0usize;
    loop {
        let f = dec.read(&mut buf).expect("leer bloque DSD→PCM");
        if f == 0 {
            break;
        }
        assert_eq!(buf.len(), f * 2);
        total_frames += f;
    }
    assert_eq!(total_frames, 2048);

    // Probar `seek` al inicio y volver a leer el primer grupo.
    let actual = dec.seek(0.0).expect("seek a 0 s");
    assert!(actual.abs() < 1e-6);
    assert_eq!(dec.read(&mut buf).expect("re-leer tras seek"), 1024);

    let _ = fs::remove_file(&path);
}

#[test]
fn analyze_replaygain_on_silent_dsf_decimates_pcm_instead_of_dop() {
    // 0x69 es silencio DSD (50% unos/ceros alternados). Si se midiera DoP en bruto,
    // los marcadores 0x05/0xFA producirían un pico alto en lugar de silencio digital.
    let ch0 = vec![0x69u8; 4096 * 4];
    let ch1 = vec![0x69u8; 4096 * 4];
    let path = write_temp_dsf(&ch0, &ch1);

    let rg = audio_core::analyze_track_replaygain(&path).expect("analizar DSF silencioso");
    let _ = fs::remove_file(&path);

    assert!(
        rg.track_peak < 0.01,
        "el análisis EBU R128 de un .dsf silencioso debe usar PCM decimado (pico < 0.01), obtenido {}",
        rg.track_peak
    );
}
