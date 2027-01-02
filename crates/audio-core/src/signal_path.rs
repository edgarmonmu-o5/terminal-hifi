//! Auditoría transparente de la ruta de señal (**Signal Path**) etapa por etapa.

use crate::dsp::CPP_DSP_ACTIVE;
use crate::format::ContainerFormat;

/// Nivel de soporte gapless del contenedor/códec decodificado.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GaplessSupport {
    /// Recorte exacto por muestra (FLAC, WAV, AIFF, MP3/LAME, Vorbis, ALAC, DSF).
    TrueGapless,
    /// Contenedor sin metadatos gapless fiables (ej. AAC en MP4/MKV); permite micro-crossfade en modo DSP.
    SoftCrossfadeFallback,
}

/// Modo de control de volumen activo respetando la integridad Bit-Perfect.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum VolumeControlMode {
    /// Modo Bit-Perfect sin atenuador físico en el DAC: ganancia digital bloqueada al 100%.
    #[default]
    LockedBitPerfect,
    /// Delegado al control de volumen por hardware del DAC (`IAudioEndpointVolume`).
    HardwareEndpoint,
    /// Atenuación digital en 64 bits con dithering TPDF (modo DSP).
    SoftwareDsp,
}

impl VolumeControlMode {
    /// Etiqueta descriptiva en español para la interfaz.
    pub const fn label(self) -> &'static str {
        match self {
            Self::LockedBitPerfect => "Bloqueado 100% (Bit-Perfect)",
            Self::HardwareEndpoint => "Hardware DAC",
            Self::SoftwareDsp => "DSP 64-bit + TPDF",
        }
    }
}

/// Modo de temporización para WASAPI Exclusivo en Windows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WasapiTimingMode {
    /// Controlado por eventos del hardware (`EventsExclusive`, mínima latencia).
    #[default]
    Events,
    /// Por sondeo (`PollingExclusive`, máxima compatibilidad con DACs USB).
    Polling,
}

impl WasapiTimingMode {
    /// Alterna entre `Events` y `Polling`.
    pub const fn toggle(self) -> Self {
        match self {
            Self::Events => Self::Polling,
            Self::Polling => Self::Events,
        }
    }

    /// Etiqueta corta legible.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Events => "Events",
            Self::Polling => "Polling",
        }
    }
}

/// Una etapa individual dentro de la auditoría de la ruta de señal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SignalPathStage {
    /// Nombre de la etapa (`Origen`, `Decodificador`, `Ruta DSP`, `Salida`).
    pub stage: String,
    /// Descripción detallada de los parámetros aplicados en esta etapa.
    pub detail: String,
    /// `true` si la etapa preserva bit a bit los datos sin pérdida ni conversión destructiva.
    pub lossless: bool,
}

/// Parámetros necesarios para construir un [`SignalPathInfo`] verificado.
#[derive(Clone, Debug)]
pub struct SignalPathParams {
    pub source_codec: String,
    pub source_container: String,
    pub source_sample_rate: u32,
    pub source_bits: u16,
    pub source_is_float: bool,
    pub source_channels: u16,
    pub gapless_support: GaplessSupport,
    pub is_dop: bool,
    pub dsd_native_rate: Option<u32>,
    pub dsd_to_pcm_active: bool,
    pub bit_perfect_requested: bool,
    pub resampler_active: bool,
    pub replay_gain_active: bool,
    pub applied_gain_db: f32,
    pub equalizer_active: bool,
    pub settings: crate::equalizer::Settings,
    pub fir: bool,
    pub software_volume_active: bool,
    pub tpdf_dither_active: bool,
    pub output_backend: String,
    pub output_device_name: String,
    pub output_sample_rate: u32,
    pub output_container: ContainerFormat,
    pub exclusive_mode: bool,
    pub timing_mode: WasapiTimingMode,
    pub volume_mode: VolumeControlMode,
}

/// Diagnóstico completo y verificable de toda la cadena de audio activa.
#[derive(Clone, Debug, PartialEq)]
pub struct SignalPathInfo {
    pub source_codec: String,
    pub source_container: String,
    pub source_sample_rate: u32,
    pub source_bits: u16,
    pub source_channels: u16,
    pub gapless_support: GaplessSupport,
    pub is_dop: bool,
    pub dsd_to_pcm_active: bool,
    pub resampler_active: bool,
    pub replay_gain_active: bool,
    pub applied_gain_db: f32,
    pub tpdf_dither_active: bool,
    pub cpp_dsp_active: bool,
    pub dsp_bypassed: bool,
    pub bit_perfect_verified: bool,
    pub output_backend: String,
    pub output_device_name: String,
    pub output_sample_rate: u32,
    pub output_container: ContainerFormat,
    pub exclusive_mode: bool,
    pub timing_mode: WasapiTimingMode,
    pub volume_mode: VolumeControlMode,
    pub stages: Vec<SignalPathStage>,
}

impl SignalPathInfo {
    /// Construye la auditoría de ruta de señal verificando estrictamente la condición Bit-Perfect.
    pub fn build(p: SignalPathParams) -> Self {
        let dsp_bypassed = !p.resampler_active
            && !p.replay_gain_active
            && !p.equalizer_active
            && !p.software_volume_active
            && !p.dsd_to_pcm_active
            && !p.tpdf_dither_active;

        let container_lossless = if p.is_dop {
            p.output_container.valid_bits() >= 24
        } else {
            p.output_container.valid_bits() >= p.source_bits
        };

        let bit_perfect_verified = p.bit_perfect_requested
            && p.exclusive_mode
            && dsp_bypassed
            && !p.source_is_float
            && !p.dsd_to_pcm_active
            && p.source_sample_rate == p.output_sample_rate
            && container_lossless
            && p.applied_gain_db.abs() < 1e-4;

        let source_detail = if let Some(dsd_rate) = p.dsd_native_rate {
            format!(
                "{} ({}) · {:.4} MHz · 1-bit · {} ch",
                p.source_codec,
                p.source_container,
                f64::from(dsd_rate) / 1_000_000.0,
                p.source_channels
            )
        } else if p.source_is_float {
            format!(
                "{} ({}) · {} Hz · float · {} ch",
                p.source_codec, p.source_container, p.source_sample_rate, p.source_channels
            )
        } else {
            format!(
                "{} ({}) · {} Hz · {}-bit · {} ch",
                p.source_codec,
                p.source_container,
                p.source_sample_rate,
                p.source_bits,
                p.source_channels
            )
        };

        let native = p.is_dop && p.output_backend == "ASIO";
        let decoder_detail = if native {
            format!("DSD nativo · {} Hz · 1 bit", p.source_sample_rate * 16)
        } else if matches!(
            p.source_codec.as_str(),
            "Opus" | "WavPack" | "DST" | "WavPack DSD"
        ) {
            format!(
                "{} → PCM · {} Hz",
                if p.source_codec == "WavPack DSD" {
                    "wvunpack"
                } else {
                    "FFmpeg"
                },
                p.source_sample_rate
            )
        } else if p.is_dop {
            format!(
                "{} DoP v1.1 (0x05/0xFA) · portadora {} Hz / 24-bit",
                p.source_container, p.source_sample_rate
            )
        } else if p.dsd_to_pcm_active {
            let engine_tag = if CPP_DSP_ACTIVE { "C++17" } else { "Rust" };
            format!(
                "{} → PCM ({engine_tag} Kaiser FIR · {} Hz / 24-bit)",
                p.source_container, p.source_sample_rate
            )
        } else {
            let gap_label = match p.gapless_support {
                GaplessSupport::TrueGapless => "True Gapless",
                GaplessSupport::SoftCrossfadeFallback => "Fallback Crossfade",
            };
            format!("Symphonia 0.6 ({gap_label})")
        };

        let dsp_stage_name = if dsp_bypassed {
            "DSP Bypass".to_string()
        } else {
            "Pipeline DSP".to_string()
        };

        let dsp_detail = if dsp_bypassed {
            "Bit-Exact 100% (Bus canónico i32 sin alteración)".to_string()
        } else {
            let mut parts = Vec::new();
            if p.dsd_to_pcm_active {
                parts.push("DSD→PCM".to_string());
            }
            if p.resampler_active {
                parts.push(format!(
                    "Rubato Sinc f64 ({} Hz → {} Hz)",
                    p.source_sample_rate, p.output_sample_rate
                ));
            }
            if p.replay_gain_active {
                parts.push(format!("ReplayGain {:+.1} dB", p.applied_gain_db));
            }
            if p.equalizer_active {
                let s = p.settings;
                if p.fir {
                    parts.push("FIR WAV".into());
                }
                if s.enabled {
                    if s.preamp != 0. {
                        parts.push(format!("Preamp {:+.1} dB", s.preamp));
                    }
                    if s.db.iter().any(|x| *x != 0.) {
                        parts.push(format!("EQ 15 Q {:.2}", s.q));
                    }
                    if s.filters.iter().any(|f| f.db != 0.) {
                        parts.push("PEQ".into());
                    }
                    if s.crossfeed != 0. {
                        parts.push(format!("Crossfeed {:.0}%", s.crossfeed * 100.));
                    }
                    if s.balance != 0. {
                        parts.push(format!("Balance {:+.0}%", s.balance * 100.));
                    }
                }
            }
            if p.software_volume_active {
                parts.push("Volumen 64-bit".to_string());
            }
            if p.tpdf_dither_active {
                let tag = if CPP_DSP_ACTIVE { "C++17" } else { "Rust" };
                parts.push(format!(
                    "TPDF Dither {tag} ({}-bit)",
                    p.output_container.valid_bits()
                ));
            }
            parts.join(" · ")
        };

        let backend = if p.exclusive_mode && p.output_backend.starts_with("WASAPI") {
            format!("{} ({})", p.output_backend, p.timing_mode.label())
        } else {
            p.output_backend.clone()
        };
        let backend = if p.exclusive_mode {
            backend
        } else {
            format!("{backend} · Compartida / NO Bit-Perfect")
        };
        let output_detail = if native {
            format!(
                "{} · DSD nativo · {} Hz · 1 bit",
                p.output_device_name,
                p.output_sample_rate * 16
            )
        } else {
            format!(
                "{backend} · {} · {} Hz · {:?} ({}-bit) · Vol: {}",
                p.output_device_name,
                p.output_sample_rate,
                p.output_container,
                p.output_container.valid_bits(),
                if !p.exclusive_mode && p.output_backend == "WASAPI" {
                    "Windows"
                } else {
                    p.volume_mode.label()
                }
            )
        };

        let stages = vec![
            SignalPathStage {
                stage: "Origen".into(),
                detail: source_detail,
                lossless: !p.source_is_float,
            },
            SignalPathStage {
                stage: "Decodificador".into(),
                detail: decoder_detail,
                lossless: !p.dsd_to_pcm_active && !p.source_is_float,
            },
            SignalPathStage {
                stage: dsp_stage_name,
                detail: dsp_detail,
                lossless: dsp_bypassed,
            },
            SignalPathStage {
                stage: "Salida".into(),
                detail: output_detail,
                lossless: bit_perfect_verified || (p.exclusive_mode && container_lossless),
            },
        ];

        Self {
            source_codec: p.source_codec,
            source_container: p.source_container,
            source_sample_rate: p.source_sample_rate,
            source_bits: p.source_bits,
            source_channels: p.source_channels,
            gapless_support: p.gapless_support,
            is_dop: p.is_dop && !native,
            dsd_to_pcm_active: p.dsd_to_pcm_active,
            resampler_active: p.resampler_active,
            replay_gain_active: p.replay_gain_active,
            applied_gain_db: p.applied_gain_db,
            tpdf_dither_active: p.tpdf_dither_active,
            cpp_dsp_active: CPP_DSP_ACTIVE,
            dsp_bypassed,
            bit_perfect_verified,
            output_backend: p.output_backend,
            output_device_name: p.output_device_name,
            output_sample_rate: p.output_sample_rate,
            output_container: p.output_container,
            exclusive_mode: p.exclusive_mode,
            timing_mode: p.timing_mode,
            volume_mode: p.volume_mode,
            stages,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_bit_perfect_and_detects_dsp_modifications() {
        let mut params = SignalPathParams {
            source_codec: "FLAC".into(),
            source_container: "FLAC".into(),
            source_sample_rate: 96_000,
            source_bits: 24,
            source_is_float: false,
            source_channels: 2,
            gapless_support: GaplessSupport::TrueGapless,
            is_dop: false,
            dsd_native_rate: None,
            dsd_to_pcm_active: false,
            bit_perfect_requested: true,
            resampler_active: false,
            replay_gain_active: false,
            applied_gain_db: 0.0,
            equalizer_active: false,
            settings: Default::default(),
            fir: false,
            software_volume_active: false,
            tpdf_dither_active: false,
            output_backend: "WASAPI Exclusivo".into(),
            output_device_name: "USB DAC".into(),
            output_sample_rate: 96_000,
            output_container: ContainerFormat::S24Packed,
            exclusive_mode: true,
            timing_mode: WasapiTimingMode::Events,
            volume_mode: VolumeControlMode::HardwareEndpoint,
        };
        let bp = SignalPathInfo::build(params.clone());
        let mut dsd = params.clone();
        dsd.source_codec = "DSD64".into();
        dsd.source_container = "DSF".into();
        dsd.dsd_native_rate = Some(2_822_400);
        dsd.source_sample_rate = 176_400;
        dsd.output_sample_rate = 176_400;
        dsd.is_dop = true;
        let dop = SignalPathInfo::build(dsd.clone());
        assert!(dop.is_dop && dop.stages[1].detail.contains("DoP"));
        dsd.output_backend = "ASIO".into();
        dsd.output_device_name = "ASIO · Test".into();
        let native = SignalPathInfo::build(dsd);
        assert!(native.bit_perfect_verified && !native.is_dop);
        assert!(native.stages[3].detail.contains("DSD nativo · 2822400 Hz"));
        assert!(native.stages.iter().all(|s| !s.detail.contains("DoP")));

        params.exclusive_mode = false;
        params.output_backend = "ALSA".into();
        params.output_device_name = "pipewire".into();
        let shared = SignalPathInfo::build(params.clone());
        assert!(!shared.bit_perfect_verified);
        assert!(shared.stages[3].detail.contains("NO Bit-Perfect"));
        params.settings.enabled = true;
        params.settings.balance = 0.25;
        params.settings.crossfeed = 0.2;
        params.settings.preamp = -4.5;
        params.settings.filters[0].db = 3.;
        params.equalizer_active = true;
        params.fir = true;
        let active = SignalPathInfo::build(params);
        for label in ["Balance", "Crossfeed", "PEQ", "FIR WAV", "Preamp"] {
            assert!(active.stages[2].detail.contains(label));
        }
        assert!(bp.bit_perfect_verified);
        assert!(bp.dsp_bypassed);
        assert_eq!(bp.stages.len(), 4);

        let dsp = SignalPathInfo::build(SignalPathParams {
            source_codec: "FLAC".into(),
            source_container: "FLAC".into(),
            source_sample_rate: 192_000,
            source_bits: 24,
            source_is_float: false,
            source_channels: 2,
            gapless_support: GaplessSupport::TrueGapless,
            is_dop: false,
            dsd_native_rate: None,
            dsd_to_pcm_active: false,
            bit_perfect_requested: false,
            resampler_active: true,
            replay_gain_active: true,
            applied_gain_db: -4.5,
            equalizer_active: false,
            settings: Default::default(),
            fir: false,
            software_volume_active: false,
            tpdf_dither_active: true,
            output_backend: "WASAPI Exclusivo".into(),
            output_device_name: "USB DAC".into(),
            output_sample_rate: 96_000,
            output_container: ContainerFormat::S24In32,
            exclusive_mode: true,
            timing_mode: WasapiTimingMode::Polling,
            volume_mode: VolumeControlMode::SoftwareDsp,
        });
        assert!(!dsp.bit_perfect_verified);
        assert!(!dsp.dsp_bypassed);
    }
}
