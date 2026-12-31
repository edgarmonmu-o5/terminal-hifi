//! Interfaz segura sobre el módulo nativo **C++17 DSP** (`cpp/dsp.cpp`):
//! - Procesamiento de ganancia en coma flotante de 64 bits con protección anti-clipping
//!   y **dithering TPDF** a la profundidad exacta del contenedor (`16`, `24` o `32` bits).
//! - **Decimador FIR paso bajo de fase lineal (512 taps, ventana Kaiser)** para conversión
//!   **DSD64 / DSD128 → PCM de 24 bits** cuando el DAC no admite DoP.
//!
//! En compilación nativa (Windows MSVC / Linux GCC-Clang) se compila y enlaza `thfi_dsp`
//! en C++17 (`CPP_DSP_ACTIVE == true`). Si se realiza un `cargo check` cruzado sin
//! compilador C++ destino, se utiliza un respaldo equivalente en Rust para no romper el check.

use crate::error::{AudioError, Result};

/// Indica si el núcleo DSP nativo en C++17 (`thfi_dsp`) está enlazado en esta compilación.
pub const CPP_DSP_ACTIVE: bool = cfg!(thfi_cpp_dsp);

#[cfg(thfi_cpp_dsp)]
mod ffi {
    use std::ffi::c_int;

    #[repr(C)]
    pub struct ThfiDsdDecimator {
        _private: [u8; 0],
    }

    unsafe extern "C" {
        pub fn thfi_dsp_f64_to_i32_tpdf(
            in_f64: *const f64,
            out_i32: *mut i32,
            count: usize,
            linear_gain: f64,
            prevent_clipping: c_int,
            target_valid_bits: u16,
            rng_state: *mut u64,
        );

        pub fn thfi_dsp_i32_gain_tpdf(
            in_i32: *const i32,
            out_i32: *mut i32,
            count: usize,
            linear_gain: f64,
            prevent_clipping: c_int,
            target_valid_bits: u16,
            rng_state: *mut u64,
        );

        pub fn thfi_dsd_decimator_new(
            dsd_rate: u32,
            pcm_rate: u32,
            channels: u32,
            lsb_first: c_int,
        ) -> *mut ThfiDsdDecimator;

        pub fn thfi_dsd_decimator_reset(dec: *mut ThfiDsdDecimator);

        pub fn thfi_dsd_decimator_free(dec: *mut ThfiDsdDecimator);

        pub fn thfi_dsd_decimator_process(
            dec: *mut ThfiDsdDecimator,
            planar_bytes: *const u8,
            stride_bytes_per_ch: usize,
            valid_bytes_per_ch: usize,
            out_i32: *mut i32,
            max_out_frames: usize,
        ) -> usize;

        pub fn thfi_dsd_decimator_process_interleaved(
            dec: *mut ThfiDsdDecimator,
            interleaved_bytes: *const u8,
            valid_clusters: usize,
            out_i32: *mut i32,
            max_out_frames: usize,
        ) -> usize;
    }
}

/// Procesador de ganancia de 64 bits con dithering TPDF (estado PRNG propio por instancia).
pub struct DspGainProcessor {
    rng_state: u64,
}

impl Default for DspGainProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl DspGainProcessor {
    /// Crea un procesador con semilla PRNG determinista no nula.
    pub fn new() -> Self {
        Self {
            rng_state: 0x9E37_79B9_7F4A_7C15,
        }
    }

    /// Convierte muestras `f64` en `[-1.0, 1.0]` a muestras canónicas `i32` justificadas
    /// a la izquierda aplicando ganancia lineal en 64 bits, anti-clipping opcional y TPDF dither.
    pub fn process_f64_to_i32(
        &mut self,
        in_f64: &[f64],
        out_i32: &mut [i32],
        linear_gain: f64,
        prevent_clipping: bool,
        target_valid_bits: u16,
    ) {
        let count = in_f64.len().min(out_i32.len());
        if count == 0 {
            return;
        }
        #[cfg(thfi_cpp_dsp)]
        unsafe {
            ffi::thfi_dsp_f64_to_i32_tpdf(
                in_f64.as_ptr(),
                out_i32.as_mut_ptr(),
                count,
                linear_gain,
                i32::from(prevent_clipping),
                target_valid_bits,
                &mut self.rng_state,
            );
        }
        #[cfg(not(thfi_cpp_dsp))]
        {
            rust_fallback::f64_to_i32_tpdf(
                &in_f64[..count],
                &mut out_i32[..count],
                linear_gain,
                prevent_clipping,
                target_valid_bits,
                &mut self.rng_state,
            );
        }
    }

    /// Aplica ganancia en 64 bits y dithering TPDF directamente sobre muestras canónicas `i32`.
    pub fn process_i32_in_place(
        &mut self,
        samples: &mut [i32],
        linear_gain: f64,
        prevent_clipping: bool,
        target_valid_bits: u16,
    ) {
        if samples.is_empty() {
            return;
        }
        #[cfg(thfi_cpp_dsp)]
        unsafe {
            ffi::thfi_dsp_i32_gain_tpdf(
                samples.as_ptr(),
                samples.as_mut_ptr(),
                samples.len(),
                linear_gain,
                i32::from(prevent_clipping),
                target_valid_bits,
                &mut self.rng_state,
            );
        }
        #[cfg(not(thfi_cpp_dsp))]
        {
            rust_fallback::i32_gain_tpdf(
                samples,
                linear_gain,
                prevent_clipping,
                target_valid_bits,
                &mut self.rng_state,
            );
        }
    }
}

/// Decimador FIR paso bajo de fase lineal (512 taps, ventana Kaiser) para DSD → PCM.
pub struct DsdFirDecimator {
    #[cfg(thfi_cpp_dsp)]
    raw: *mut ffi::ThfiDsdDecimator,
    #[cfg(not(thfi_cpp_dsp))]
    inner: rust_fallback::RustDsdDecimator,
    channels: usize,
    bytes_per_out: usize,
}

// SAFETY: El puntero opaco `ThfiDsdDecimator` no comparte estado global y es de propiedad exclusiva.
unsafe impl Send for DsdFirDecimator {}

impl DsdFirDecimator {
    /// Crea un decimador FIR MSB-first para convertir `dsd_rate` (DSD64..DSD512) a `pcm_rate`
    /// (factor `16x`, `32x`, `64x`, `128x`, `256x` o `512x`).
    pub fn new(dsd_rate: u32, pcm_rate: u32, channels: u16) -> Result<Self> {
        Self::new_with_bit_order(dsd_rate, pcm_rate, channels, false)
    }

    /// Crea un decimador FIR especificando si los bytes de entrada vienen en orden `lsb_first`
    /// (`true` para `.dsf` estándar `bits_per_sample == 1`, eliminando la inversión de bits por byte).
    pub fn new_with_bit_order(
        dsd_rate: u32,
        pcm_rate: u32,
        channels: u16,
        lsb_first: bool,
    ) -> Result<Self> {
        if dsd_rate == 0 || pcm_rate == 0 || channels == 0 || channels > 8 {
            return Err(AudioError::Decode(
                "parámetros inválidos para el decimador FIR DSD→PCM".into(),
            ));
        }
        if !dsd_rate.is_multiple_of(pcm_rate) {
            return Err(AudioError::Decode(format!(
                "la relación DSD ({dsd_rate} Hz) / PCM ({pcm_rate} Hz) debe ser entera"
            )));
        }
        let decim_bits = dsd_rate / pcm_rate;
        if !matches!(decim_bits, 16 | 32 | 64 | 128 | 256 | 512) {
            return Err(AudioError::Decode(format!(
                "factor de decimación DSD no soportado: {decim_bits}x (soportados: 16x..512x)"
            )));
        }

        #[cfg(thfi_cpp_dsp)]
        {
            let raw = unsafe {
                ffi::thfi_dsd_decimator_new(
                    dsd_rate,
                    pcm_rate,
                    u32::from(channels),
                    std::ffi::c_int::from(lsb_first),
                )
            };
            if raw.is_null() {
                return Err(AudioError::Decode(
                    "no se pudo inicializar el decimador FIR C++ DSD→PCM".into(),
                ));
            }
            Ok(Self {
                raw,
                channels: usize::from(channels),
                bytes_per_out: (decim_bits / 8) as usize,
            })
        }

        #[cfg(not(thfi_cpp_dsp))]
        {
            Ok(Self {
                inner: rust_fallback::RustDsdDecimator::new(
                    dsd_rate, pcm_rate, channels, lsb_first,
                ),
                channels: usize::from(channels),
                bytes_per_out: (decim_bits / 8) as usize,
            })
        }
    }

    /// Reinicia el estado interno del filtro a silencio DSD (`0x69`, media DC cero).
    pub fn reset(&mut self) {
        #[cfg(thfi_cpp_dsp)]
        unsafe {
            ffi::thfi_dsd_decimator_reset(self.raw);
        }
        #[cfg(not(thfi_cpp_dsp))]
        {
            self.inner.reset();
        }
    }

    /// Número de bytes DSD por canal consumidos por cada frame PCM generado.
    pub const fn bytes_per_out_frame(&self) -> usize {
        self.bytes_per_out
    }

    /// Procesa bloques planares MSB-first por canal y escribe muestras PCM intercaladas `i32`
    /// justificadas a la izquierda en `out`, devolviendo el número de frames generados.
    pub fn process_planar_blocks(
        &mut self,
        planar_bytes: &[u8],
        stride_bytes_per_ch: usize,
        valid_bytes_per_ch: usize,
        out: &mut Vec<i32>,
    ) -> usize {
        let required_len = stride_bytes_per_ch.saturating_mul(self.channels);
        if planar_bytes.len() < required_len || valid_bytes_per_ch < self.bytes_per_out {
            out.clear();
            return 0;
        }

        let max_frames = valid_bytes_per_ch / self.bytes_per_out;
        out.resize(max_frames * self.channels, 0);

        #[cfg(thfi_cpp_dsp)]
        let frames = unsafe {
            ffi::thfi_dsd_decimator_process(
                self.raw,
                planar_bytes.as_ptr(),
                stride_bytes_per_ch,
                valid_bytes_per_ch,
                out.as_mut_ptr(),
                max_frames,
            )
        };

        #[cfg(not(thfi_cpp_dsp))]
        let frames = self.inner.process(
            planar_bytes,
            stride_bytes_per_ch,
            valid_bytes_per_ch,
            out,
            max_frames,
        );

        out.truncate(frames * self.channels);
        frames
    }

    /// Procesa directamente byte-clusters intercalados (`[L0, R0, L1, R1, ...]`, formato `.dff`)
    /// sin copia planar intermedia en Rust, escribiendo muestras PCM intercaladas `i32` en `out`.
    pub fn process_interleaved_clusters(
        &mut self,
        interleaved_bytes: &[u8],
        valid_clusters: usize,
        out: &mut Vec<i32>,
    ) -> usize {
        let required_len = valid_clusters.saturating_mul(self.channels);
        if interleaved_bytes.len() < required_len || valid_clusters < self.bytes_per_out {
            out.clear();
            return 0;
        }

        let max_frames = valid_clusters / self.bytes_per_out;
        out.resize(max_frames * self.channels, 0);

        #[cfg(thfi_cpp_dsp)]
        let frames = unsafe {
            ffi::thfi_dsd_decimator_process_interleaved(
                self.raw,
                interleaved_bytes.as_ptr(),
                valid_clusters,
                out.as_mut_ptr(),
                max_frames,
            )
        };

        #[cfg(not(thfi_cpp_dsp))]
        let frames = self.inner.process_interleaved(
            interleaved_bytes,
            valid_clusters,
            out,
            max_frames,
        );

        out.truncate(frames * self.channels);
        frames
    }
}

#[cfg(thfi_cpp_dsp)]
impl Drop for DsdFirDecimator {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                ffi::thfi_dsd_decimator_free(self.raw);
            }
            self.raw = std::ptr::null_mut();
        }
    }
}

#[cfg(not(thfi_cpp_dsp))]
mod rust_fallback {
    use std::f64::consts::PI;

    const I32_FULL_SCALE: f64 = 2_147_483_648.0;
    const SACD_GAIN: f64 = 1.414_213_562_373_095_1;
    const DSD_SILENCE_MSB: u8 = 0x69;
    const DSD_SILENCE_LSB: u8 = 0x96;
    const MIN_FIR_BYTES: usize = 64;

    fn next_u64(state: &mut u64) -> u64 {
        if *state == 0 {
            *state = 0x9E37_79B9_7F4A_7C15;
        }
        *state ^= *state >> 12;
        *state ^= *state << 25;
        *state ^= *state >> 27;
        state.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn next_uniform_centered(state: &mut u64) -> f64 {
        ((next_u64(state) >> 11) as f64) * (1.0 / 9_007_199_254_740_992.0) - 0.5
    }

    fn quantize(x: f64, prevent_clipping: bool, bits: u16, rng: &mut u64) -> i32 {
        let x = if prevent_clipping {
            x.clamp(-1.0, 1.0)
        } else {
            x
        };
        let (scale, min_q, max_q, shift) = if bits <= 16 {
            (32_768.0, -32_768i64, 32_767i64, 16u32)
        } else if bits >= 32 {
            (2_147_483_648.0, -2_147_483_648i64, 2_147_483_647i64, 0u32)
        } else {
            (8_388_608.0, -8_388_608i64, 8_388_607i64, 8u32)
        };
        let d = next_uniform_centered(rng) + next_uniform_centered(rng);
        let q = (x * scale + d).round() as i64;
        let clamped = q.clamp(min_q, max_q) as i32;
        (clamped as u32).wrapping_shl(shift) as i32
    }

    pub fn f64_to_i32_tpdf(
        in_f64: &[f64],
        out_i32: &mut [i32],
        linear_gain: f64,
        prevent_clipping: bool,
        target_valid_bits: u16,
        rng: &mut u64,
    ) {
        for (&s, dst) in in_f64.iter().zip(out_i32.iter_mut()) {
            *dst = quantize(s * linear_gain, prevent_clipping, target_valid_bits, rng);
        }
    }

    pub fn i32_gain_tpdf(
        samples: &mut [i32],
        linear_gain: f64,
        prevent_clipping: bool,
        target_valid_bits: u16,
        rng: &mut u64,
    ) {
        for s in samples.iter_mut() {
            let x = (*s as f64 / I32_FULL_SCALE) * linear_gain;
            *s = quantize(x, prevent_clipping, target_valid_bits, rng);
        }
    }

    fn bessel_i0(x: f64) -> f64 {
        let mut sum = 1.0;
        let mut term = 1.0;
        let half = 0.5 * x;
        for k in 1..=32 {
            term *= half / (k as f64);
            let t2 = term * term;
            sum += t2;
            if t2 < 1e-18 * sum {
                break;
            }
        }
        sum
    }

    pub struct RustDsdDecimator {
        channels: usize,
        bytes_per_out: usize,
        fir_bytes: usize,
        silence_byte: u8,
        rng: u64,
        lut: Vec<[f32; 256]>,
        history: Vec<Vec<u8>>,
        staging: Vec<u8>,
    }

    impl RustDsdDecimator {
        pub fn new(dsd_rate: u32, pcm_rate: u32, channels: u16, lsb_first: bool) -> Self {
            let step = ((dsd_rate / pcm_rate) / 8) as usize;
            let fir_bytes = MIN_FIR_BYTES.max(step * 4);
            let fir_taps = fir_bytes * 8;
            let cutoff_hz = 24_000.0_f64.min(0.42 * f64::from(pcm_rate));
            let fc = cutoff_hz / f64::from(dsd_rate);
            let beta = 8.6;
            let i0_beta = bessel_i0(beta);
            let m = (fir_taps - 1) as f64;
            let mut taps = vec![0.0_f64; fir_taps];
            let mut sum = 0.0;
            for (k, slot) in taps.iter_mut().enumerate() {
                let n = k as f64 - 0.5 * m;
                let sinc = if n.abs() < 1e-12 {
                    2.0 * fc
                } else {
                    (2.0 * PI * fc * n).sin() / (PI * n)
                };
                let r = (2.0 * (k as f64) / m) - 1.0;
                let w = bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0_beta;
                *slot = sinc * w;
                sum += *slot;
            }
            if sum > 0.0 {
                for t in &mut taps {
                    *t /= sum;
                }
            }
            let mut lut = vec![[0.0_f32; 256]; fir_bytes];
            for (b, row) in lut.iter_mut().enumerate() {
                let base = b * 8;
                for (val, entry) in row.iter_mut().enumerate() {
                    let mut acc = 0.0;
                    for bit in 0..8 {
                        let mask = if lsb_first {
                            1 << bit
                        } else {
                            1 << (7 - bit)
                        };
                        let s = if (val & mask) != 0 { 1.0 } else { -1.0 };
                        acc += s * taps[base + bit];
                    }
                    *entry = acc as f32;
                }
            }
            let silence_byte = if lsb_first {
                DSD_SILENCE_LSB
            } else {
                DSD_SILENCE_MSB
            };
            Self {
                channels: usize::from(channels),
                bytes_per_out: step,
                fir_bytes,
                silence_byte,
                rng: 0xD1B5_4A32_D192_ED03,
                lut,
                history: vec![vec![silence_byte; fir_bytes]; usize::from(channels)],
                staging: Vec::with_capacity(fir_bytes + 8192),
            }
        }

        pub fn reset(&mut self) {
            for h in &mut self.history {
                h.fill(self.silence_byte);
            }
        }

        pub fn process(
            &mut self,
            planar: &[u8],
            stride: usize,
            valid_bytes: usize,
            out: &mut [i32],
            max_frames: usize,
        ) -> usize {
            let step = self.bytes_per_out;
            let fir_bytes = self.fir_bytes;
            let hist_keep = fir_bytes - step;
            let frames = (valid_bytes / step).min(max_frames);
            if frames == 0 {
                return 0;
            }
            let consumed = frames * step;
            let total_staging = hist_keep + consumed;
            if self.staging.len() < total_staging {
                self.staging.resize(total_staging, 0);
            }
            for c in 0..self.channels {
                let hist = &mut self.history[c];
                self.staging[..hist_keep].copy_from_slice(&hist[step..fir_bytes]);
                let src = &planar[c * stride..c * stride + consumed];
                self.staging[hist_keep..total_staging].copy_from_slice(src);
                hist.copy_from_slice(&self.staging[total_staging - fir_bytes..total_staging]);

                for f in 0..frames {
                    let win = &self.staging[f * step..f * step + fir_bytes];
                    let mut acc = 0.0_f32;
                    for (b, &byte) in win.iter().enumerate() {
                        acc += self.lut[b][usize::from(byte)];
                    }
                    out[f * self.channels + c] =
                        quantize(f64::from(acc) * SACD_GAIN, true, 24, &mut self.rng);
                }
            }
            frames
        }

        pub fn process_interleaved(
            &mut self,
            interleaved: &[u8],
            valid_clusters: usize,
            out: &mut [i32],
            max_frames: usize,
        ) -> usize {
            let step = self.bytes_per_out;
            let fir_bytes = self.fir_bytes;
            let hist_keep = fir_bytes - step;
            let frames = (valid_clusters / step).min(max_frames);
            if frames == 0 {
                return 0;
            }
            let consumed = frames * step;
            let total_staging = hist_keep + consumed;
            if self.staging.len() < total_staging {
                self.staging.resize(total_staging, 0);
            }
            for c in 0..self.channels {
                let hist = &mut self.history[c];
                self.staging[..hist_keep].copy_from_slice(&hist[step..fir_bytes]);
                for i in 0..consumed {
                    self.staging[hist_keep + i] = interleaved[i * self.channels + c];
                }
                hist.copy_from_slice(&self.staging[total_staging - fir_bytes..total_staging]);

                for f in 0..frames {
                    let win = &self.staging[f * step..f * step + fir_bytes];
                    let mut acc = 0.0_f32;
                    for (b, &byte) in win.iter().enumerate() {
                        acc += self.lut[b][usize::from(byte)];
                    }
                    out[f * self.channels + c] =
                        quantize(f64::from(acc) * SACD_GAIN, true, 24, &mut self.rng);
                }
            }
            frames
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    #[test]
    fn native_build_uses_cpp17_dsp() {
        // En compilaciones nativas (Windows MSVC / Linux), el núcleo C++17 debe estar activo.
        const {
            assert!(
                CPP_DSP_ACTIVE,
                "se esperaba que el módulo C++17 thfi_dsp estuviera enlazado en compilación nativa"
            );
        }
    }

    #[test]
    fn gain_64bit_tpdf_attenuates_accurately_with_zero_dc() {
        let mut proc = DspGainProcessor::new();
        let n = 4800;
        let mut samples: Vec<i32> = (0..n)
            .map(|i| {
                let s = (TAU * 1000.0 * (i as f64) / 48_000.0).sin() * 0.8;
                (s * 2_147_483_648.0).round() as i32
            })
            .collect();

        // Atenuación de -6.02 dB (factor 0.5) cuantizada a 24 bits con TPDF dither.
        proc.process_i32_in_place(&mut samples, 0.5, true, 24);

        let mut sum = 0.0_f64;
        let mut sum_sq = 0.0_f64;
        for &s in &samples {
            // Los 8 bits inferiores deben quedar a cero al cuantizar a 24 bits.
            assert_eq!(s & 0xFF, 0);
            let f = s as f64 / 2_147_483_648.0;
            sum += f;
            sum_sq += f * f;
        }
        let mean = sum / n as f64;
        let rms = (sum_sq / n as f64).sqrt();
        let expected_rms = 0.4 / 2.0_f64.sqrt();
        assert!(mean.abs() < 1e-4, "offset DC inesperado: {mean}");
        assert!(
            (rms - expected_rms).abs() < 1e-3,
            "RMS esperado ~{expected_rms}, obtenido {rms}"
        );
    }

    #[test]
    fn dsd_fir_decimator_silence_and_sine_reconstruction() {
        let dsd_rate = 2_822_400u32;
        let pcm_rate = 88_200u32;
        let mut dec = DsdFirDecimator::new(dsd_rate, pcm_rate, 2).expect("decimador DSD64");

        // 1) Silencio DSD (0x69) debe producir salida prácticamente silenciosa (< -100 dBFS).
        let silence_block = vec![0x69u8; 4096 * 2];
        let mut out = Vec::new();
        let frames = dec.process_planar_blocks(&silence_block, 4096, 4096, &mut out);
        assert_eq!(frames, 1024);
        let max_silence = out
            .iter()
            .skip(128)
            .map(|&s| (s as f64 / 2_147_483_648.0).abs())
            .fold(0.0_f64, f64::max);
        assert!(
            max_silence < 1e-4,
            "silencio DSD demasiado alto: {max_silence}"
        );

        // 2) Modulador Sigma-Delta de 2.º orden con seno de 1 kHz a amplitud 0.4 (DSD64).
        dec.reset();
        let block_bytes = 4096usize;
        let mut planar = vec![0u8; block_bytes * 2];
        let mut i1 = 0.0_f64;
        let mut i2 = 0.0_f64;
        let mut y_prev = 0.0_f64;
        let mut bit_index = 0usize;

        for b in 0..block_bytes {
            let mut byte_msb = 0u8;
            for bit in 0..8 {
                let t = bit_index as f64 / dsd_rate as f64;
                let x = 0.4 * (TAU * 1000.0 * t).sin();
                i1 += x - y_prev;
                i2 += i1 - y_prev;
                let out_bit = i2 >= 0.0;
                y_prev = if out_bit { 1.0 } else { -1.0 };
                if out_bit {
                    byte_msb |= 1 << (7 - bit);
                }
                bit_index += 1;
            }
            planar[b] = byte_msb;
            planar[block_bytes + b] = byte_msb;
        }

        let frames = dec.process_planar_blocks(&planar, block_bytes, block_bytes, &mut out);
        assert_eq!(frames, 1024);

        // Saltar el transitorio inicial del filtro (~32 muestras PCM) y verificar RMS del seno.
        let steady = &out[64 * 2..];
        let mut sum_sq = 0.0_f64;
        let (pairs, _) = steady.as_chunks::<2>();
        for pair in pairs {
            let l = pair[0] as f64 / 2_147_483_648.0;
            sum_sq += l * l;
        }
        let rms = (sum_sq / (steady.len() / 2) as f64).sqrt();
        // Amplitud 0.4 * kSacdGain(1.4142) / sqrt(2) == 0.400 exacto.
        assert!(
            (rms - 0.4).abs() < 0.03,
            "RMS del seno reconstruido esperado ~0.40, obtenido {rms}"
        );
    }

    #[test]
    fn dsd_decimator_lsb_first_matches_reversed_msb_and_high_rates_are_fast() {
        // Verificar equivalencia exacta entre `lsb_first = true` sobre bytes crudos
        // y `lsb_first = false` sobre bytes invertidos con `reverse_bits()`.
        let raw_ch0: Vec<u8> = (0..4096).map(|i| ((i * 73 + 19) & 0xFF) as u8).collect();
        let raw_ch1: Vec<u8> = (0..4096).map(|i| ((i * 131 + 7) & 0xFF) as u8).collect();
        let mut raw_planar = Vec::with_capacity(8192);
        raw_planar.extend_from_slice(&raw_ch0);
        raw_planar.extend_from_slice(&raw_ch1);

        let rev_planar: Vec<u8> = raw_planar.iter().map(|&b| b.reverse_bits()).collect();

        let mut dec_lsb =
            DsdFirDecimator::new_with_bit_order(2_822_400, 44_100, 2, true).expect("DSD64 64x lsb");
        let mut dec_msb =
            DsdFirDecimator::new_with_bit_order(2_822_400, 44_100, 2, false).expect("DSD64 64x msb");

        let mut out_lsb = Vec::new();
        let mut out_msb = Vec::new();
        let f_lsb = dec_lsb.process_planar_blocks(&raw_planar, 4096, 4096, &mut out_lsb);
        let f_msb = dec_msb.process_planar_blocks(&rev_planar, 4096, 4096, &mut out_msb);
        assert_eq!(f_lsb, 512);
        assert_eq!(f_msb, 512);
        for (&a, &b) in out_lsb.iter().zip(out_msb.iter()) {
            assert!(
                (i64::from(a) - i64::from(b)).abs() <= 256,
                "divergencia lsb_first vs msb_first: {a} vs {b}"
            );
        }

        // Verificar soporte DSD128 -> 44.1 kHz (128x) y DSD256 -> 44.1 kHz (256x).
        let mut dec128 =
            DsdFirDecimator::new_with_bit_order(5_644_800, 44_100, 2, true).expect("DSD128 128x");
        assert_eq!(
            dec128.process_planar_blocks(&raw_planar, 4096, 4096, &mut out_lsb),
            256
        );

        let mut dec256 =
            DsdFirDecimator::new_with_bit_order(11_289_600, 44_100, 2, true).expect("DSD256 256x");
        assert_eq!(
            dec256.process_planar_blocks(&raw_planar, 4096, 4096, &mut out_lsb),
            128
        );

        // Verificar rendimiento: 3 segundos de DSD64 estéreo a 88.2 kHz deben decodificarse
        // en una fracción mínima del tiempo real (< 500 ms).
        let mut bench_dec =
            DsdFirDecimator::new_with_bit_order(2_822_400, 88_200, 2, true).expect("bench DSD64");
        let start = std::time::Instant::now();
        let mut total_frames = 0usize;
        for _ in 0..258 {
            total_frames += bench_dec.process_planar_blocks(&raw_planar, 4096, 4096, &mut out_lsb);
        }
        let elapsed = start.elapsed();
        assert_eq!(total_frames, 258 * 1024);
        assert!(
            elapsed < std::time::Duration::from_millis(500),
            "decimador DSD demasiado lento para 3 s de DSD64: {elapsed:?}"
        );
    }
}
