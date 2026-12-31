//! Decodificador basado en `symphonia` 0.6 con recorte gapless activado (`gapless = true`),
//! recuperación ante `ResetRequired` y búsqueda exacta mediante `TimeBase`.

use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;

use symphonia::core::audio::sample::SampleFormat;
use symphonia::core::codecs::audio::well_known::{
    CODEC_ID_AAC, CODEC_ID_ALAC, CODEC_ID_FLAC, CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3,
    CODEC_ID_OPUS, CODEC_ID_PCM_F32BE, CODEC_ID_PCM_F32LE, CODEC_ID_PCM_F64BE, CODEC_ID_PCM_F64LE,
    CODEC_ID_PCM_S16BE, CODEC_ID_PCM_S16LE, CODEC_ID_PCM_S24BE, CODEC_ID_PCM_S24LE,
    CODEC_ID_PCM_S32BE, CODEC_ID_PCM_S32LE, CODEC_ID_PCM_U8, CODEC_ID_VORBIS,
};
use symphonia::core::codecs::audio::{AudioCodecId, AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase};

use crate::decoder::{CodecInfo, Decoder};
use crate::error::{AudioError, Result};
use crate::format::StreamFormat;
use crate::signal_path::GaplessSupport;

/// Decodificador de flujos PCM/FLAC/WAV/MP3/Vorbis/ALAC/AAC respaldado por `symphonia`.
pub struct SymphoniaDecoder {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    format: StreamFormat,
    codec_info: CodecInfo,
    total_frames: Option<u64>,
}

impl SymphoniaDecoder {
    /// Abre un archivo de audio usando `symphonia` con recorte gapless habilitado.
    pub fn open(path: &Path, extension: &str) -> Result<Self> {
        let file = Box::new(File::open(path)?);
        let mss = MediaSourceStream::new(file, Default::default());

        let mut hint = Hint::new();
        if !extension.is_empty() {
            hint.with_extension(extension);
        }

        let reader = symphonia::default::get_probe().probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )?;

        let container_name = reader.format_info().short_name.to_string();

        let track = reader
            .default_track(TrackType::Audio)
            .ok_or(AudioError::NoAudioTrack)?;

        let track_id = track.id;
        let total_frames = track.num_frames;
        let time_base = track.time_base;

        let params = track
            .codec_params
            .as_ref()
            .and_then(|cp| cp.audio())
            .ok_or(AudioError::NoAudioTrack)?
            .clone();

        let sample_rate = params
            .sample_rate
            .ok_or_else(|| AudioError::Decode("frecuencia de muestreo ausente".into()))?;
        let channels = params
            .channels
            .as_ref()
            .map(|c| c.count())
            .ok_or_else(|| AudioError::Decode("configuración de canales ausente".into()))?;
        let channels_u16 = u16::try_from(channels)
            .map_err(|_| AudioError::Decode(format!("número de canales inválido: {channels}")))?;

        let bits = params.bits_per_sample;
        let is_float = matches!(
            params.sample_format,
            Some(SampleFormat::F32 | SampleFormat::F64)
        ) || bits.is_none();
        let bits_per_sample = if is_float {
            32
        } else {
            bits.unwrap_or(32) as u16
        };

        let mut dec_opts = AudioDecoderOptions::default();
        dec_opts.gapless = true;
        let decoder = symphonia::default::get_codecs().make_audio_decoder(&params, &dec_opts)?;

        let gapless_support = classify_gapless_support(&container_name, params.codec);
        let codec_info = CodecInfo {
            codec_name: codec_display_name(params.codec),
            container_name,
            gapless_support,
            is_dop: false,
            dsd_native_rate: None,
            dsd_to_pcm_active: false,
        };

        Ok(Self {
            reader,
            decoder,
            track_id,
            time_base,
            format: StreamFormat {
                sample_rate,
                channels: channels_u16,
                bits_per_sample,
                is_float,
                is_dop: false,
            },
            codec_info,
            total_frames,
        })
    }
}

impl Decoder for SymphoniaDecoder {
    fn format(&self) -> StreamFormat {
        self.format
    }

    fn codec_info(&self) -> CodecInfo {
        self.codec_info.clone()
    }

    fn total_frames(&self) -> Option<u64> {
        self.total_frames
    }

    fn read(&mut self, out: &mut Vec<i32>) -> Result<usize> {
        out.clear();

        loop {
            let packet = match self.reader.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(0),
                Err(SymphoniaError::IoError(err)) if err.kind() == ErrorKind::UnexpectedEof => {
                    return Ok(0);
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(err) => return Err(err.into()),
            };

            if packet.track_id != self.track_id {
                continue;
            }

            match self.decoder.decode(&packet) {
                Ok(audio_buf) => {
                    let frames = audio_buf.frames();
                    if frames == 0 {
                        continue;
                    }

                    let spec = audio_buf.spec();
                    if spec.rate() != self.format.sample_rate
                        || spec.channels().count() != self.format.channels as usize
                    {
                        return Err(AudioError::Decode(
                            "cambio de formato a mitad de stream".into(),
                        ));
                    }

                    out.resize(audio_buf.samples_interleaved(), 0);
                    audio_buf.copy_to_slice_interleaved::<i32, _>(&mut out[..]);
                    return Ok(frames);
                }
                Err(SymphoniaError::DecodeError(msg)) => {
                    log::warn!("paquete de audio dañado omitido: {msg}");
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                }
                Err(err) => return Err(err.into()),
            }
        }
    }

    fn seek(&mut self, seconds: f64) -> Result<f64> {
        let clamped = seconds.max(0.0);
        let time = Time::try_from_secs_f64(clamped).ok_or_else(|| {
            AudioError::Decode(format!("posición de búsqueda inválida: {clamped} s"))
        })?;

        let seeked = self.reader.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time,
                track_id: Some(self.track_id),
            },
        )?;
        self.decoder.reset();

        let actual_secs = self
            .time_base
            .and_then(|tb| tb.calc_time(seeked.actual_ts))
            .map(|t| t.as_secs_f64().max(0.0))
            .unwrap_or(clamped);

        Ok(actual_secs)
    }
}

/// Clasifica si la combinación contenedor/códec ofrece recorte gapless exacto en Symphonia.
pub fn classify_gapless_support(container: &str, codec: AudioCodecId) -> GaplessSupport {
    let lower = container.to_ascii_lowercase();
    if lower.contains("mp4")
        || lower.contains("isom")
        || lower.contains("caf")
        || lower.contains("mkv")
        || lower.contains("webm")
        || codec == CODEC_ID_AAC
    {
        return GaplessSupport::SoftCrossfadeFallback;
    }

    if is_true_gapless_codec(codec)
        || lower.contains("flac")
        || lower.contains("wav")
        || lower.contains("wave")
        || lower.contains("aiff")
        || lower.contains("ogg")
        || lower.contains("mp3")
        || lower.contains("mpa")
    {
        GaplessSupport::TrueGapless
    } else {
        GaplessSupport::SoftCrossfadeFallback
    }
}

fn is_true_gapless_codec(codec: AudioCodecId) -> bool {
    matches!(
        codec,
        CODEC_ID_FLAC
            | CODEC_ID_ALAC
            | CODEC_ID_MP1
            | CODEC_ID_MP2
            | CODEC_ID_MP3
            | CODEC_ID_VORBIS
            | CODEC_ID_PCM_U8
            | CODEC_ID_PCM_S16LE
            | CODEC_ID_PCM_S16BE
            | CODEC_ID_PCM_S24LE
            | CODEC_ID_PCM_S24BE
            | CODEC_ID_PCM_S32LE
            | CODEC_ID_PCM_S32BE
            | CODEC_ID_PCM_F32LE
            | CODEC_ID_PCM_F32BE
            | CODEC_ID_PCM_F64LE
            | CODEC_ID_PCM_F64BE
    )
}

fn codec_display_name(codec: AudioCodecId) -> String {
    match codec {
        CODEC_ID_FLAC => "FLAC".into(),
        CODEC_ID_ALAC => "ALAC".into(),
        CODEC_ID_MP3 => "MP3".into(),
        CODEC_ID_MP2 => "MP2".into(),
        CODEC_ID_MP1 => "MP1".into(),
        CODEC_ID_VORBIS => "Vorbis".into(),
        CODEC_ID_OPUS => "Opus".into(),
        CODEC_ID_AAC => "AAC".into(),
        c if is_true_gapless_codec(c) => "PCM".into(),
        other => format!("Codec({other})"),
    }
}
