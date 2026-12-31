//! Pruebas de integración de decodificación bit-exacta de archivos WAV PCM 16 y 24 bits.

use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use audio_core::{StreamFormat, open_decoder};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Crea un archivo WAV PCM temporal con cabecera RIFF/fmt/data escrita manualmente.
fn write_temp_wav(
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
    pcm_bytes: &[u8],
) -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "terminal_hifi_test_{}_{}.wav",
        std::process::id(),
        id
    ));

    let block_align = channels * (bits_per_sample / 8);
    let byte_rate = sample_rate * u32::from(block_align);
    let data_size = pcm_bytes.len() as u32;
    let riff_size = 36 + data_size;

    let mut file = File::create(&path).expect("no se pudo crear WAV temporal");
    file.write_all(b"RIFF").unwrap();
    file.write_all(&riff_size.to_le_bytes()).unwrap();
    file.write_all(b"WAVE").unwrap();

    // Chunk "fmt "
    file.write_all(b"fmt ").unwrap();
    file.write_all(&16u32.to_le_bytes()).unwrap(); // tamaño PCM
    file.write_all(&1u16.to_le_bytes()).unwrap(); // audio_format = 1 (PCM)
    file.write_all(&channels.to_le_bytes()).unwrap();
    file.write_all(&sample_rate.to_le_bytes()).unwrap();
    file.write_all(&byte_rate.to_le_bytes()).unwrap();
    file.write_all(&block_align.to_le_bytes()).unwrap();
    file.write_all(&bits_per_sample.to_le_bytes()).unwrap();

    // Chunk "data"
    file.write_all(b"data").unwrap();
    file.write_all(&data_size.to_le_bytes()).unwrap();
    file.write_all(pcm_bytes).unwrap();
    file.flush().unwrap();

    path
}

#[test]
fn decode_wav_16bit_stereo_44100_bit_exact() {
    let input_samples: [i16; 8] = [0, 1, -1, 32_767, -32_768, 1234, -4321, 16_384];
    let mut raw = Vec::with_capacity(input_samples.len() * 2);
    for s in input_samples {
        raw.extend_from_slice(&s.to_le_bytes());
    }

    let path = write_temp_wav(44_100, 2, 16, &raw);
    let mut dec = open_decoder(&path).expect("debe abrir WAV de 16 bits");

    assert_eq!(
        dec.format(),
        StreamFormat {
            sample_rate: 44_100,
            channels: 2,
            bits_per_sample: 16,
            is_float: false,
            is_dop: false,
        }
    );

    let mut decoded = Vec::new();
    let mut chunk = Vec::new();
    loop {
        let frames = dec.read(&mut chunk).expect("error leyendo WAV 16 bits");
        if frames == 0 {
            break;
        }
        assert_eq!(chunk.len(), frames * 2);
        decoded.extend_from_slice(&chunk);
    }

    let _ = fs::remove_file(&path);

    let expected: Vec<i32> = input_samples.iter().map(|&s| (s as i32) << 16).collect();
    assert_eq!(decoded, expected);
}

#[test]
fn decode_wav_24bit_stereo_96000_bit_exact() {
    // Valores firmados de 24 bits dentro de [-0x80_0000, 0x7F_FFFF].
    let input_samples: [i32; 8] = [
        0, 1, -1, 0x7F_FFFF, -0x80_0000, 0x12_3456, -0x12_3456, 0x00_00FF,
    ];
    let mut raw = Vec::with_capacity(input_samples.len() * 3);
    for v in input_samples {
        let le = v.to_le_bytes();
        raw.extend_from_slice(&le[0..3]);
    }

    let path = write_temp_wav(96_000, 2, 24, &raw);
    let mut dec = open_decoder(&path).expect("debe abrir WAV de 24 bits");

    assert_eq!(
        dec.format(),
        StreamFormat {
            sample_rate: 96_000,
            channels: 2,
            bits_per_sample: 24,
            is_float: false,
            is_dop: false,
        }
    );

    let mut decoded = Vec::new();
    let mut chunk = Vec::new();
    loop {
        let frames = dec.read(&mut chunk).expect("error leyendo WAV 24 bits");
        if frames == 0 {
            break;
        }
        assert_eq!(chunk.len(), frames * 2);
        decoded.extend_from_slice(&chunk);
    }

    let _ = fs::remove_file(&path);

    let expected: Vec<i32> = input_samples.iter().map(|&v| v << 8).collect();
    assert_eq!(decoded, expected);
}

#[cfg(target_os = "linux")]
#[test]
fn alsa_null_plays_and_drains_without_claiming_hardware() {
    use audio_core::{PlaybackOptions, Player};
    use std::time::{Duration, Instant};
    let path = write_temp_wav(48_000, 2, 16, &[1; 4800 * 4]);
    let mut player = Player::with_default_backend().unwrap();
    let opts = PlaybackOptions {
        device: Some("null".into()),
        ..Default::default()
    };
    let pb = player.play_file(&path, &opts).unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    while !pb.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(pb.is_finished() && !pb.device_lost());
    assert_eq!(pb.position_secs(), 0.1);
    assert!(!pb.signal_path().bit_perfect_verified);
    pb.stop().unwrap();
    fs::remove_file(path).unwrap();
}
