//! Pruebas de integración end-to-end para archivos Philips DSDIFF (`.dff`, DSD64)
//! en modo DoP v1.1 (MSB-first intercalado por byte) y en modo DSD → PCM (FIR C++17),
//! incluyendo `seek`, análisis EBU R128 y protección frente a chunks finales (`DIIN`).

use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use audio_core::{DsdOutputMode, StreamFormat, open_decoder_with_dsd_mode};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Escribe un archivo `.dff` estéreo DSD64 sintético con datos intercalados `[L0, R0, L1, R1...]`
/// más un chunk `'DIIN'` al final para verificar que jamás se lee como audio.
fn write_temp_dff(interleaved_dsd: &[u8]) -> PathBuf {
    assert_eq!(interleaved_dsd.len() % 2, 0);

    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "terminal_hifi_dff_test_{}_{}.dff",
        std::process::id(),
        id
    ));

    let mut prop = Vec::new();
    prop.extend_from_slice(b"SND ");
    // FS = 2_822_400 Hz (DSD64)
    prop.extend_from_slice(b"FS  ");
    prop.extend_from_slice(&4u64.to_be_bytes());
    prop.extend_from_slice(&2_822_400u32.to_be_bytes());
    // CHNL = 2 (SLFT, SRGT)
    prop.extend_from_slice(b"CHNL");
    prop.extend_from_slice(&10u64.to_be_bytes());
    prop.extend_from_slice(&2u16.to_be_bytes());
    prop.extend_from_slice(b"SLFT");
    prop.extend_from_slice(b"SRGT");
    // CMPR = "DSD "
    prop.extend_from_slice(b"CMPR");
    prop.extend_from_slice(&4u64.to_be_bytes());
    prop.extend_from_slice(b"DSD ");

    // Chunk DIIN final (debe ser ignorado por DffDecoder::read).
    let mut diin = Vec::new();
    diin.extend_from_slice(b"DITI");
    diin.extend_from_slice(&12u64.to_be_bytes());
    diin.extend_from_slice(&8u32.to_be_bytes());
    diin.extend_from_slice(b"Test DFF");
    diin.extend_from_slice(b"DIAR");
    diin.extend_from_slice(&12u64.to_be_bytes());
    diin.extend_from_slice(&8u32.to_be_bytes());
    diin.extend_from_slice(b"Victoria");

    let mut body = Vec::new();
    body.extend_from_slice(b"FVER");
    body.extend_from_slice(&4u64.to_be_bytes());
    body.extend_from_slice(&0x0105_0000u32.to_be_bytes());

    body.extend_from_slice(b"PROP");
    body.extend_from_slice(&(prop.len() as u64).to_be_bytes());
    body.extend_from_slice(&prop);

    body.extend_from_slice(b"DSD ");
    body.extend_from_slice(&(interleaved_dsd.len() as u64).to_be_bytes());
    body.extend_from_slice(interleaved_dsd);

    body.extend_from_slice(b"DIIN");
    body.extend_from_slice(&(diin.len() as u64).to_be_bytes());
    body.extend_from_slice(&diin);

    let mut f = File::create(&path).expect("crear dff temporal");
    f.write_all(b"FRM8").unwrap();
    f.write_all(&((4 + body.len()) as u64).to_be_bytes())
        .unwrap();
    f.write_all(b"DSD ").unwrap();
    f.write_all(&body).unwrap();
    f.flush().unwrap();
    path
}

#[test]
fn decode_dff_dop_preserves_msb_first_bytes_and_ignores_trailing_chunks() {
    let mut data = vec![0x69u8; 4096 * 2];
    // Cluster 0 (msb de frame 0): L=0x01, R=0x0F
    data[0] = 0x01;
    data[1] = 0x0F;
    // Cluster 1 (lsb de frame 0): L=0x02, R=0xF0
    data[2] = 0x02;
    data[3] = 0xF0;
    // Cluster 2 (msb de frame 1): L=0x04, R=0x55
    data[4] = 0x04;
    data[5] = 0x55;
    // Cluster 3 (lsb de frame 1): L=0x08, R=0xAA
    data[6] = 0x08;
    data[7] = 0xAA;

    let path = write_temp_dff(&data);
    let mut dec = open_decoder_with_dsd_mode(&path, DsdOutputMode::DoP).expect("abrir DFF DoP");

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
    assert_eq!(dec.codec_info().container_name, "DFF");

    let mut buf = Vec::new();
    let frames = dec.read(&mut buf).expect("leer bloque DoP DFF");
    assert_eq!(frames, 2048);

    // Frame 0: marcador 0x05, bytes MSB-first intactos (sin reverse_bits).
    assert_eq!(buf[0] as u32, 0x0501_0200);
    assert_eq!(buf[1] as u32, 0x050F_F000);
    // Frame 1: marcador 0xFA.
    assert_eq!(buf[2] as u32, 0xFA04_0800);
    assert_eq!(buf[3] as u32, 0xFA55_AA00);

    // Siguiente lectura debe dar EOS (0) sin leer el chunk DIIN final.
    assert_eq!(dec.read(&mut buf).expect("EOF DoP DFF"), 0);

    let _ = fs::remove_file(&path);
}

#[test]
fn decode_dff_pcm_fallback_cpp_fir_and_seek() {
    let data = vec![0x69u8; 4096 * 2 * 2];
    let path = write_temp_dff(&data);

    let mut dec = open_decoder_with_dsd_mode(
        &path,
        DsdOutputMode::Pcm {
            target_rate: 88_200,
        },
    )
    .expect("abrir DFF en modo PCM FIR");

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
        let f = dec.read(&mut buf).expect("leer bloque DFF→PCM");
        if f == 0 {
            break;
        }
        assert_eq!(buf.len(), f * 2);
        total_frames += f;
    }
    assert_eq!(total_frames, 2048);

    let actual = dec.seek(0.0).expect("seek a 0 s");
    assert!(actual.abs() < 1e-6);
    assert_eq!(dec.read(&mut buf).expect("re-leer tras seek"), 2048);

    let _ = fs::remove_file(&path);
}

#[test]
fn analyze_replaygain_on_silent_dff_decimates_pcm_instead_of_dop() {
    let data = vec![0x69u8; 4096 * 4 * 2];
    let path = write_temp_dff(&data);

    let rg = audio_core::analyze_track_replaygain(&path).expect("analizar DFF silencioso");
    let _ = fs::remove_file(&path);

    assert!(
        rg.track_peak < 0.01,
        "el análisis EBU R128 de un .dff silencioso debe usar PCM decimado (pico < 0.01), obtenido {}",
        rg.track_peak
    );
}

#[test]
fn reads_diin_artist_and_title() {
    let path = write_temp_dff(&[0x69u8; 8192]);
    let m = audio_core::read_metadata(&path);
    fs::remove_file(path).unwrap();
    assert_eq!(m.artist.as_deref(), Some("Victoria"));
    assert_eq!(m.title.as_deref(), Some("Test DFF"));
}
