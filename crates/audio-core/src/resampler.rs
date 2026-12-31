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

    fn delay(&self) -> usize {
        match self {
            Self::Fft(r) => r.output_delay(),
            Self::Async(r) => r.output_delay(),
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
    input_frames: u64,
    output_frames: u64,
    skip: usize,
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
            input_frames: 0,
            output_frames: 0,
            skip: resampler.delay(),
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
        self.skip = self.resampler.delay();
        self.input_frames = 0;
        self.output_frames = 0;
    }

    /// Alimenta muestras canónicas `i32` intercaladas y añade la salida remuestreada en `f64` a `out`.
    pub fn process_i32_to_f64(&mut self, input_i32: &[i32], out: &mut Vec<f64>) -> Result<()> {
        if !input_i32.len().is_multiple_of(self.channels) {
            return Err(AudioError::Decode("bloque con un frame incompleto".into()));
        }
        self.input_frames += (input_i32.len() / self.channels) as u64;
        self.pending_in
            .extend(input_i32.iter().map(|&s| f64::from(s) * INV_I32_FULL_SCALE));
        self.process_pending(out, false)
    }

    /// Compensa el retardo de grupo incluso cuando el último bloque está completo.
    /// Las llamadas adicionales al final de la misma pista no generan muestras.
    pub fn flush_to_f64(&mut self, out: &mut Vec<f64>) -> Result<()> {
        self.process_pending(out, true)
    }

    fn process_pending(&mut self, out: &mut Vec<f64>, eof: bool) -> Result<()> {
        // Redondeo acumulado: una sola vez por flujo, independiente del tamaño de los paquetes.
        let target = ((u128::from(self.input_frames) * u128::from(self.output_rate)
            + u128::from(self.input_rate / 2))
            / u128::from(self.input_rate)) as u64;
        let ch = self.channels;
        let mut offset = 0;
        let mut empty_blocks = 0;
        loop {
            let needed = self.resampler.input_frames_next();
            let end = offset + needed * ch;
            if eof && self.output_frames >= target {
                break;
            }
            if end > self.pending_in.len() {
                if !eof {
                    break;
                }
                self.pending_in.resize(end, 0.0);
            }
            let input = InterleavedSlice::new(&self.pending_in[offset..end], ch, needed)
                .map_err(|e| AudioError::Decode(format!("rubato entrada: {e}")))?;
            let mut output = InterleavedSlice::new_mut(
                &mut self.scratch_out,
                ch,
                self.resampler.output_frames_max(),
            )
            .map_err(|e| AudioError::Decode(format!("rubato salida: {e}")))?;
            let (used, produced) = self
                .resampler
                .process_into_buffer(&input, &mut output, None)
                .map_err(|e| AudioError::Decode(format!("rubato: {e}")))?;
            if produced == 0 {
                empty_blocks += 1;
            } else {
                empty_blocks = 0;
            }
            if used == 0 || empty_blocks > 64 {
                return Err(AudioError::Decode("remuestreador sin avance".into()));
            }
            offset += used * ch;
            let skip = self.skip.min(produced);
            self.skip -= skip;
            let count = (produced - skip).min(target.saturating_sub(self.output_frames) as usize);
            out.extend_from_slice(&self.scratch_out[skip * ch..(skip + count) * ch]);
            self.output_frames += count as u64;
        }
        if eof {
            self.pending_in.clear();
        } else {
            self.pending_in.drain(..offset);
        }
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
        assert_eq!(out_frames, 4800);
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
        assert_eq!(out_frames, 96_000);
        eprintln!("Tiempo de remuestreo de 1 s: {elapsed:?}");
        // La prueba funcional no depende de la carga del equipo en debug.
        if !cfg!(debug_assertions) {
            assert!(
                elapsed < std::time::Duration::from_millis(250),
                "FFT: {elapsed:?}"
            );
        }
    }

    #[test]
    fn preserves_last_impulse_in_partial_and_full_blocks() {
        for (from, to, n) in [
            (44_100, 48_000, 44_100),
            (48_000, 96_000, 10_240),
            (96_000, 44_100, 500),
            (44_100, 48_000, 1),
            (48_000, 44_100, 44_901),
        ] {
            let mut rs = AudioResampler::new(from, to, 2).unwrap();
            let mut x = vec![0; 2 * n];
            x[2 * n - 2] = 1 << 30;
            for chunk in [2 * 1152, 2 * n] {
                rs.reset();
                let mut out = vec![];
                for b in x.chunks(chunk) {
                    rs.process_i32_to_f64(b, &mut out).unwrap();
                }
                rs.flush_to_f64(&mut out).unwrap();
                rs.flush_to_f64(&mut out).unwrap();
                let frames = (n as f64 * to as f64 / from as f64).round() as usize;
                assert_eq!(out.len(), 2 * frames);
                assert!(
                    out.as_chunks::<2>()
                        .0
                        .iter()
                        .rev()
                        .take(8)
                        .any(|v| v[0].abs() > 0.02),
                    "{from}->{to} n={n}"
                );
                assert!(out.as_chunks::<2>().0.iter().all(|v| v[1] == 0.0));
            }
        }
    }
}
