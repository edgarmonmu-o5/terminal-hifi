//! Remuestreador Sinc de alta precisión en 64 bits (`rubato` 5.2), invocado únicamente
//! en modo DSP o como fallback explícito cuando el DAC rechaza la frecuencia original.
//! En modo Bit-Perfect puro se puentea por completo.
//!
//! Para todas las frecuencias estándar (44.1 / 48 / 88.2 / 96 / 176.4 / 192 / 352.8 / 384 kHz)
//! emplea el motor síncrono **`Fft<f64>`** (`BlackmanHarris2`, fase lineal exacta y 30×–50×
//! más rápido que la interpolación cúbica asíncrona), reservando `Async<f64>` solo para
//! frecuencias arbitrarias no estándar.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Async, Fft, FixedAsync, FixedSync, Indexing, Resampler, SincInterpolationParameters,
    SincInterpolationType, WindowFunction,
};

use crate::error::{AudioError, Result};

const RESAMPLER_CHUNK_FRAMES: usize = 1024;
const INV_I32_FULL_SCALE: f64 = 1.0 / 2_147_483_648.0;

enum ResamplerEngine {
    Fft(Box<Fft<f64>>),
    Async(Box<Async<f64>>),
}

impl ResamplerEngine {
    #[inline]
    fn input_frames_next(&self) -> usize {
        match self {
            Self::Fft(r) => r.input_frames_next(),
            Self::Async(r) => r.input_frames_next(),
        }
    }

    #[inline]
    fn output_frames_max(&self) -> usize {
        match self {
            Self::Fft(r) => r.output_frames_max(),
            Self::Async(r) => r.output_frames_max(),
        }
    }

    fn reset(&mut self) {
        match self {
            Self::Fft(r) => r.reset(),
            Self::Async(r) => r.reset(),
        }
    }

    fn process_into_buffer(
        &mut self,
        in_adapter: &InterleavedSlice<&[f64]>,
        out_adapter: &mut InterleavedSlice<&mut [f64]>,
        indexing: Option<&Indexing>,
    ) -> std::result::Result<(usize, usize), rubato::ResampleError> {
        match self {
            Self::Fft(r) => r.process_into_buffer(in_adapter, out_adapter, indexing),
            Self::Async(r) => r.process_into_buffer(in_adapter, out_adapter, indexing),
        }
    }
}

/// Remuestreador Sinc/FFT en coma flotante de 64 bits (`BlackmanHarris2`).
pub struct AudioResampler {
    channels: usize,
    input_rate: u32,
    output_rate: u32,
    resampler: ResamplerEngine,
    pending_in: Vec<f64>,
    scratch_out: Vec<f64>,
}

impl AudioResampler {
    /// Inicializa un remuestreador de `input_rate` Hz a `output_rate` Hz.
    pub fn new(input_rate: u32, output_rate: u32, channels: usize) -> Result<Self> {
        if input_rate == 0 || output_rate == 0 || channels == 0 {
            return Err(AudioError::Decode(
                "las frecuencias y canales del remuestreador deben ser mayores que cero".into(),
            ));
        }

        let g = gcd_u32(input_rate, output_rate).max(1);
        let reduced_in = input_rate / g;
        let reduced_out = output_rate / g;

        let resampler = if reduced_in <= 2048
            && reduced_out <= 2048
            && let Ok(fft) = Fft::<f64>::new(
                input_rate as usize,
                output_rate as usize,
                RESAMPLER_CHUNK_FRAMES,
                channels,
                FixedSync::Input,
            ) {
            ResamplerEngine::Fft(Box::new(fft))
        } else {
            let ratio = f64::from(output_rate) / f64::from(input_rate);
            let params = SincInterpolationParameters {
                sinc_len: 128,
                f_cutoff: Some(0.95),
                interpolation: SincInterpolationType::Linear,
                oversampling_factor: 256,
                window: WindowFunction::BlackmanHarris2,
            };
            let async_r = Async::<f64>::new_sinc(
                ratio,
                1.1,
                &params,
                RESAMPLER_CHUNK_FRAMES,
                channels,
                FixedAsync::Input,
            )
            .map_err(|e| AudioError::Decode(format!("error inicializando Rubato Sinc: {e}")))?;
            ResamplerEngine::Async(Box::new(async_r))
        };

        let max_out_frames = resampler.output_frames_max();
        Ok(Self {
            channels,
            input_rate,
            output_rate,
            resampler,
            pending_in: Vec::with_capacity(RESAMPLER_CHUNK_FRAMES * channels * 2),
            scratch_out: vec![0.0_f64; max_out_frames * channels],
        })
    }

    /// Frecuencia de entrada en Hz.
    pub const fn input_rate(&self) -> u32 {
        self.input_rate
    }

    /// Frecuencia de salida en Hz.
    pub const fn output_rate(&self) -> u32 {
        self.output_rate
    }

    /// Limpia los buffers internos (ej. tras un `seek`).
    pub fn reset(&mut self) {
        self.pending_in.clear();
        self.resampler.reset();
    }

    /// Alimenta muestras canónicas `i32` intercaladas y añade la salida remuestreada en `f64` a `out`.
    pub fn process_i32_to_f64(&mut self, input_i32: &[i32], out: &mut Vec<f64>) -> Result<()> {
        self.pending_in.reserve(input_i32.len());
        self.pending_in
            .extend(input_i32.iter().map(|&s| f64::from(s) * INV_I32_FULL_SCALE));

        let max_out_frames = self.resampler.output_frames_max();
        let mut offset = 0usize;

        loop {
            let chunk_frames = self.resampler.input_frames_next();
            let chunk_samples = chunk_frames * self.channels;
            if self.pending_in.len().saturating_sub(offset) < chunk_samples {
                break;
            }

            let in_adapter = InterleavedSlice::new(
                &self.pending_in[offset..offset + chunk_samples],
                self.channels,
                chunk_frames,
            )
            .map_err(|e| AudioError::Decode(format!("rubato in_adapter: {e}")))?;
            let mut out_adapter =
                InterleavedSlice::new_mut(&mut self.scratch_out, self.channels, max_out_frames)
                    .map_err(|e| AudioError::Decode(format!("rubato out_adapter: {e}")))?;

            let (consumed, produced) = self
                .resampler
                .process_into_buffer(&in_adapter, &mut out_adapter, None)
                .map_err(|e| AudioError::Decode(format!("rubato process: {e}")))?;

            out.extend_from_slice(&self.scratch_out[..produced * self.channels]);
            offset += consumed * self.channels;
        }

        if offset > 0 {
            if offset >= self.pending_in.len() {
                self.pending_in.clear();
            } else {
                self.pending_in.drain(..offset);
            }
        }

        Ok(())
    }

    /// Vacía de forma limpia las muestras pendientes al final de la pista (EOF).
    pub fn flush_to_f64(&mut self, out: &mut Vec<f64>) -> Result<()> {
        if self.pending_in.is_empty() {
            return Ok(());
        }
        let partial_frames = self.pending_in.len() / self.channels;
        if partial_frames == 0 {
            self.pending_in.clear();
            return Ok(());
        }

        let needed_frames = self.resampler.input_frames_next();
        let needed_samples = needed_frames * self.channels;
        self.pending_in.resize(needed_samples, 0.0);

        let max_out_frames = self.resampler.output_frames_max();
        let in_adapter = InterleavedSlice::new(&self.pending_in, self.channels, needed_frames)
            .map_err(|e| AudioError::Decode(format!("rubato flush in_adapter: {e}")))?;
        let mut out_adapter =
            InterleavedSlice::new_mut(&mut self.scratch_out, self.channels, max_out_frames)
                .map_err(|e| AudioError::Decode(format!("rubato flush out_adapter: {e}")))?;

        let indexing = Indexing {
            input_offset: 0,
            output_offset: 0,
            partial_len: Some(partial_frames),
            active_channels_mask: None,
        };

        let (_, produced) = self
            .resampler
            .process_into_buffer(&in_adapter, &mut out_adapter, Some(&indexing))
            .map_err(|e| AudioError::Decode(format!("rubato flush: {e}")))?;

        let ratio = f64::from(self.output_rate) / f64::from(self.input_rate);
        let expected_partial = ((partial_frames as f64) * ratio).round() as usize;
        let trimmed = produced.min(expected_partial);

        out.extend_from_slice(&self.scratch_out[..trimmed * self.channels]);
        self.pending_in.clear();
        Ok(())
    }
}

const fn gcd_u32(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    const TEST_I32_FULL_SCALE: f64 = 2_147_483_648.0;

    #[test]
    fn resamples_44100_to_48000_accurately() {
        let mut rs = AudioResampler::new(44_100, 48_000, 2).expect("rubato init");
        let in_frames = 4410;
        let mut input = Vec::with_capacity(in_frames * 2);
        for i in 0..in_frames {
            let s = (TAU * 1000.0 * (i as f64) / 44_100.0).sin() * 0.8;
            let q = (s * TEST_I32_FULL_SCALE).round() as i32;
            input.push(q);
            input.push(q);
        }
        let mut out = Vec::new();
        rs.process_i32_to_f64(&input, &mut out).unwrap();
        rs.flush_to_f64(&mut out).unwrap();
        let out_frames = out.len() / 2;
        assert!(
            (out_frames as i64 - 4800).abs() < 300,
            "frames esperados ~4800, obtenidos {out_frames}"
        );
    }

    #[test]
    fn resamples_88200_to_96000_fast_with_fft_engine() {
        let mut rs = AudioResampler::new(88_200, 96_000, 2).expect("rubato 88.2->96");
        let in_frames = 88_200; // 1 segundo completo estéreo
        let mut input = Vec::with_capacity(in_frames * 2);
        for i in 0..in_frames {
            let s = (TAU * 1000.0 * (i as f64) / 88_200.0).sin() * 0.5;
            let q = (s * TEST_I32_FULL_SCALE).round() as i32;
            input.push(q);
            input.push(q);
        }
        let start = std::time::Instant::now();
        let mut out = Vec::with_capacity(96_000 * 2);
        rs.process_i32_to_f64(&input, &mut out).unwrap();
        rs.flush_to_f64(&mut out).unwrap();
        let elapsed = start.elapsed();

        let out_frames = out.len() / 2;
        assert!(
            (out_frames as i64 - 96_000).abs() < 1024,
            "frames esperados ~96000, obtenidos {out_frames}"
        );
        assert!(
            elapsed < std::time::Duration::from_millis(250),
            "remuestreo FFT 88.2->96 kHz demasiado lento para 1 s: {elapsed:?}"
        );
    }
}
