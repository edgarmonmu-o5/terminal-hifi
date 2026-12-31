//! Motor de audio Hi-Fi desacoplado de la interfaz para **Terminal Hi-Fi** (Rust + C++17).
//!
//! Diseñado para reproducción bit-perfect con separación estricta entre:
//! - El hilo de decodificación (`thfi-decode`), que lee archivos (FLAC, WAV, AIFF, MP3,
//!   Vorbis, ALAC, AAC y `.dsf` en DoP o DSD→PCM C++), realiza precarga **True Gapless**,
//!   aplica el pipeline DSP opcional (ReplayGain 2.0, Rubato Sinc 64-bit, TPDF dither C++17)
//!   y entrega muestras PCM canónicas (`i32` intercaladas justificadas a la izquierda).
//! - El hilo de salida en tiempo real (`thfi-render`), que consume un ring buffer lock-free
//!   (`rtrb`), calcula los niveles RMS/Peak del vúmetro y alimenta el tap FFT de 64 bandas
//!   sin asignar memoria ni adquirir locks, y entrega los bytes al hardware.

pub mod backend;
pub mod decoder;
pub mod dsp;
pub mod equalizer;
pub mod error;
mod fir;
pub mod format;
pub mod metadata;
pub mod meter;
pub mod player;
pub mod replaygain;
pub mod resampler;
pub mod segment;
pub mod signal_path;
pub use segment::Source;
pub mod spectrum;

pub use backend::{
    AudioBackend, DeviceInfo, OutputStream, RenderSource, SharedState, StreamRequest,
    default_backend,
};
pub use decoder::dsd::DsdPreference;
pub use decoder::{
    CodecInfo, Decoder, DffDecoder, DffHeader, DsdOutputMode, DsfDecoder, DsfHeader,
    DualSourcePreloader, PreloadedTrack, can_decimate_dsd_to_pcm, dop_pack, dop_rate, is_dsd_path,
    is_supported_audio_path, open_decoder, open_decoder_with_dsd_mode, peek_dsd_rate,
};
pub use dsp::{CPP_DSP_ACTIVE, DsdFirDecimator, DspGainProcessor};
pub use error::{AudioError, Result};
pub use format::{
    ContainerFormat, NegotiatedFormat, StreamFormat, candidate_containers,
    candidate_containers_for_format, pack_into,
};
pub use metadata::{TrackMetadata, read_cover_art, read_metadata};
pub use meter::{METER_FLOOR_DB, MeterAccumulator, MeterFrame, meter_channel};
pub use player::{Playback, PlaybackOptions, Player};
pub use replaygain::{
    AlbumLoudness, REPLAYGAIN_REFERENCE_LUFS, ReplayGainMode, ReplayGainTags, TrackLoudness,
    analyze_album_replaygain, analyze_track_replaygain, analyze_track_replaygain_cancellable,
    compute_effective_gain, snap_preamp_db,
};
pub use resampler::AudioResampler;
pub use signal_path::{
    GaplessSupport, SignalPathInfo, SignalPathParams, SignalPathStage, VolumeControlMode,
    WasapiTimingMode,
};
pub use spectrum::{
    FFT_SIZE, FFT_TAP_CAPACITY, SPECTRUM_BANDS, SpectrumAnalyzer, push_fft_tap_rt, spectrum_channel,
};

#[cfg(feature = "rt-alloc-check")]
pub use assert_no_alloc::AllocDisabler;

#[cfg(feature = "rt-alloc-check")]
#[global_allocator]
static CHECK_RT: AllocDisabler = AllocDisabler;

#[inline]
pub fn render_checked<T>(f: impl FnOnce() -> T) -> T {
    #[cfg(feature = "rt-alloc-check")]
    {
        assert_no_alloc::assert_no_alloc(f)
    }
    #[cfg(not(feature = "rt-alloc-check"))]
    {
        f()
    }
}
