//! Analizador de espectro FFT logarítmico de 64 bandas (20 Hz – 20 kHz) desacoplado
//! mediante un tap SPSC lock-free desde el hilo de tiempo real `thfi-render`.

use std::f32::consts::PI;
use std::sync::Arc;

use rtrb::{Consumer, Producer, RingBuffer};
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

/// Tamaño de ventana FFT (2048 muestras).
pub const FFT_SIZE: usize = 2048;

/// Número de bandas logarítmicas de salida (20 Hz – 20 kHz).
pub const SPECTRUM_BANDS: usize = 64;

/// Capacidad del canal SPSC lock-free del tap mono de FFT.
pub const FFT_TAP_CAPACITY: usize = 32_768;

const I32_FULL_SCALE: f32 = 2_147_483_648.0;

/// Crea el par lock-free productor/consumidor para alimentar el analizador de espectro.
pub fn spectrum_channel() -> (Producer<f32>, Consumer<f32>) {
    RingBuffer::new(FFT_TAP_CAPACITY)
}

/// Envía una mezcla mono normalizada `[-1.0, 1.0]` desde el hilo RT hacia el canal FFT
/// sin asignar memoria, sin locks y sin bloquear si el consumidor va atrasado.
#[inline]
pub fn push_fft_tap_rt(interleaved: &[i32], channels: usize, tap: &mut Producer<f32>) {
    let ch = channels.max(1);
    let frames = interleaved.len() / ch;
    let tap_frames = frames.min(tap.slots());
    if tap_frames == 0 {
        return;
    }

    if let Ok(chunk) = tap.write_chunk_uninit(tap_frames) {
        let inv = 1.0 / (I32_FULL_SCALE * (ch as f32));
        chunk.fill_from_iter((0..tap_frames).map(|frame| {
            let base = frame * ch;
            let mut sum = 0.0_f32;
            for c in 0..ch {
                sum += interleaved[base + c] as f32;
            }
            sum * inv
        }));
    }
}

/// Analizador de espectro FFT de 2048 puntos con ventana de Hann y suavizado balístico.
pub struct SpectrumAnalyzer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    ring: Vec<f32>,
    ring_pos: usize,
    scratch: Vec<Complex<f32>>,
    smoothed: [f32; SPECTRUM_BANDS],
    band_edges: Vec<(usize, usize)>,
}

impl SpectrumAnalyzer {
    /// Crea un analizador calibrado para `sample_rate` Hz.
    pub fn new(sample_rate: u32) -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);

        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| 0.5 * (1.0 - (2.0 * PI * (i as f32) / ((FFT_SIZE - 1) as f32)).cos()))
            .collect();

        let band_edges = compute_log_band_edges(sample_rate.max(8_000));

        Self {
            fft,
            window,
            ring: vec![0.0; FFT_SIZE],
            ring_pos: 0,
            scratch: vec![Complex::new(0.0, 0.0); FFT_SIZE],
            smoothed: [0.0; SPECTRUM_BANDS],
            band_edges,
        }
    }

    /// Incorpora nuevas muestras mono normalizadas al anillo deslizante interno.
    pub fn push_samples(&mut self, samples: &[f32]) {
        for &sample in samples {
            self.ring[self.ring_pos] = sample;
            self.ring_pos = (self.ring_pos + 1) % FFT_SIZE;
        }
    }

    /// Drena las muestras disponibles del canal lock-free y calcula las 64 bandas normalizadas.
    ///
    /// Diseñado para llamarse directamente desde el bucle de renderizado de la TUI (30–60 FPS)
    /// sin hilos adicionales ni `Mutex`.
    pub fn drain_and_compute(
        &mut self,
        consumer: &mut Consumer<f32>,
        paused_or_silent: bool,
    ) -> [f32; SPECTRUM_BANDS] {
        let mut drain_buf = [0.0_f32; 1024];
        let mut had_samples = false;

        loop {
            let avail = consumer.slots().min(drain_buf.len());
            if avail == 0 {
                break;
            }
            if let Ok(chunk) = consumer.read_chunk(avail) {
                let (a, b) = chunk.as_slices();
                let n1 = a.len();
                drain_buf[..n1].copy_from_slice(a);
                drain_buf[n1..avail].copy_from_slice(b);
                chunk.commit_all();
                self.push_samples(&drain_buf[..avail]);
                had_samples = true;
            } else {
                break;
            }
        }

        if paused_or_silent {
            if self.smoothed.iter().all(|&v| v < 1e-3) {
                self.smoothed.fill(0.0);
                self.ring.fill(0.0);
                return self.smoothed;
            }
            self.push_samples(&[0.0_f32; 256]);
            return self.compute_bands();
        }

        if !had_samples {
            // Sin nuevos frames desde el último tick de UI: evitar FFT redundante y ceros falsos.
            return self.smoothed;
        }

        self.compute_bands()
    }

    /// Calcula las 64 bandas logarítmicas normalizadas en `[0.0, 1.0]` (rango `-72..0 dBFS`).
    pub fn compute_bands(&mut self) -> [f32; SPECTRUM_BANDS] {
        for i in 0..FFT_SIZE {
            let idx = (self.ring_pos + i) % FFT_SIZE;
            self.scratch[i] = Complex::new(self.ring[idx] * self.window[i], 0.0);
        }

        self.fft.process(&mut self.scratch);

        let norm = 2.0 / (FFT_SIZE as f32);
        for (band_idx, &(bin_start, bin_end)) in self.band_edges.iter().enumerate() {
            let mut sum_sq = 0.0_f32;
            let count = (bin_end - bin_start).max(1);
            for c in &self.scratch[bin_start..bin_end] {
                let mag = c.norm() * norm;
                sum_sq += mag * mag;
            }
            let rms = (sum_sq / (count as f32)).sqrt();
            let db = 20.0 * rms.max(1e-6).log10();
            let normalized = ((db + 72.0) / 72.0).clamp(0.0, 1.0);

            // Balística visual: ataque rápido (0.65), caída suave (0.82).
            let prev = self.smoothed[band_idx];
            self.smoothed[band_idx] = if normalized > prev {
                prev * 0.35 + normalized * 0.65
            } else {
                prev * 0.82 + normalized * 0.18
            };
        }

        self.smoothed
    }
}

fn compute_log_band_edges(sample_rate: u32) -> Vec<(usize, usize)> {
    let nyquist = (sample_rate as f32) * 0.5;
    let min_hz = 20.0_f32;
    let max_hz = nyquist.min(20_000.0).max(min_hz * 2.0);
    let bin_hz = (sample_rate as f32) / (FFT_SIZE as f32);
    let max_bin = FFT_SIZE / 2;

    let log_min = min_hz.ln();
    let log_max = max_hz.ln();

    let mut edges = Vec::with_capacity(SPECTRUM_BANDS);
    for i in 0..SPECTRUM_BANDS {
        let f0 = (log_min + (log_max - log_min) * (i as f32) / (SPECTRUM_BANDS as f32)).exp();
        let f1 = (log_min + (log_max - log_min) * ((i + 1) as f32) / (SPECTRUM_BANDS as f32)).exp();
        let start = ((f0 / bin_hz).floor() as usize).clamp(1, max_bin - 1);
        let end = ((f1 / bin_hz).ceil() as usize).clamp(start + 1, max_bin);
        edges.push((start, end));
    }
    edges
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;

    #[test]
    fn fft_detects_1khz_peak_in_expected_logarithmic_band() {
        let mut analyzer = SpectrumAnalyzer::new(48_000);
        let samples: Vec<f32> = (0..FFT_SIZE)
            .map(|i| (TAU * 1000.0 * (i as f32) / 48_000.0).sin() * 0.8)
            .collect();
        analyzer.push_samples(&samples);
        let bands = analyzer.compute_bands();

        let (peak_idx, &peak_val) = bands
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap();
        assert!(peak_val > 0.5, "pico FFT demasiado bajo: {peak_val}");
        assert!(
            (32..=40).contains(&peak_idx),
            "pico de 1 kHz esperado cerca de banda 36, obtenido en banda {peak_idx}"
        );
    }
}
