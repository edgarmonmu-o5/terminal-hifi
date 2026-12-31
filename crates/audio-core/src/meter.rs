//! Medición de niveles RMS y Peak en dBFS por canal mediante un canal lock-free.

use rtrb::{Consumer, Producer, RingBuffer};

/// Piso mínimo de medición en dBFS para silencio o niveles despreciables.
pub const METER_FLOOR_DB: f32 = -120.0;

/// Capacidad del canal lock-free de frames de vúmetro (~4 segundos a 30 Hz).
const METER_CHANNEL_CAPACITY: usize = 128;

/// Factor de normalización para muestras `i32` justificadas a la izquierda.
const I32_FULL_SCALE: f32 = 2_147_483_648.0;

/// Instantánea de niveles RMS y Peak en dBFS para los canales izquierdo (0) y derecho (1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeterFrame {
    /// Nivel eficaz (RMS) en dBFS: `[L, R]`.
    pub rms_db: [f32; 2],
    /// Nivel de pico absoluto en dBFS: `[L, R]`.
    pub peak_db: [f32; 2],
}

/// Acumulador en tiempo real para calcular ventanas de vúmetro sin asignaciones ni locks.
pub struct MeterAccumulator {
    channels: usize,
    window_frames: usize,
    count: usize,
    sum_sq: [f64; 2],
    peak: [f32; 2],
}

impl MeterAccumulator {
    /// Crea un acumulador con una ventana aproximada de 1/30 s (~33 ms).
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        let window_frames = (sample_rate / 30).max(1) as usize;
        Self {
            channels: (channels as usize).max(1),
            window_frames,
            count: 0,
            sum_sq: [0.0; 2],
            peak: [0.0; 2],
        }
    }

    /// Procesa un bloque de muestras `i32` intercaladas y publica un [`MeterFrame`] cada
    /// vez que se completa una ventana.
    ///
    /// Si el consumidor de la interfaz no drena a tiempo y el canal está lleno, el frame
    /// se descarta silenciosamente para no bloquear jamás el hilo de audio.
    ///
    /// # Seguridad en tiempo real
    /// No realiza asignaciones en el heap, no adquiere locks y no escribe logs.
    pub fn process(&mut self, interleaved: &[i32], out: &mut Producer<MeterFrame>) {
        let ch = self.channels;
        for frame in interleaved.chunks_exact(ch) {
            let l = frame[0] as f32 / I32_FULL_SCALE;
            let r = if ch >= 2 {
                frame[1] as f32 / I32_FULL_SCALE
            } else {
                l
            };

            let al = l.abs();
            let ar = r.abs();

            self.sum_sq[0] += (l as f64) * (l as f64);
            self.sum_sq[1] += (r as f64) * (r as f64);
            if al > self.peak[0] {
                self.peak[0] = al;
            }
            if ar > self.peak[1] {
                self.peak[1] = ar;
            }

            self.count += 1;
            if self.count >= self.window_frames {
                let n = self.window_frames as f64;
                let rms_db = [
                    mean_sq_to_db(self.sum_sq[0] / n),
                    mean_sq_to_db(self.sum_sq[1] / n),
                ];
                let peak_db = [amp_to_db(self.peak[0]), amp_to_db(self.peak[1])];

                let _ = out.push(MeterFrame { rms_db, peak_db });

                self.count = 0;
                self.sum_sq = [0.0; 2];
                self.peak = [0.0; 2];
            }
        }
    }
}

/// Crea el par lock-free productor/consumidor para las mediciones del vúmetro.
pub fn meter_channel() -> (Producer<MeterFrame>, Consumer<MeterFrame>) {
    RingBuffer::new(METER_CHANNEL_CAPACITY)
}

#[inline]
fn mean_sq_to_db(mean_sq: f64) -> f32 {
    if mean_sq <= 0.0 {
        METER_FLOOR_DB
    } else {
        let db = (10.0 * mean_sq.log10()) as f32;
        if db < METER_FLOOR_DB {
            METER_FLOOR_DB
        } else {
            db
        }
    }
}

#[inline]
fn amp_to_db(amp: f32) -> f32 {
    if amp <= 0.0 {
        METER_FLOOR_DB
    } else {
        let db = 20.0 * amp.log10();
        if db < METER_FLOOR_DB {
            METER_FLOOR_DB
        } else {
            db
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    #[test]
    fn full_scale_square_wave_reads_zero_db() {
        let sr = 48_000;
        let mut acc = MeterAccumulator::new(sr, 2);
        let (mut prod, mut cons) = meter_channel();

        let frames = (sr / 30) as usize;
        let mut buf = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = if i % 2 == 0 { i32::MAX } else { i32::MIN };
            buf.push(v);
            buf.push(v);
        }

        acc.process(&buf, &mut prod);
        let m = cons.pop().expect("debe emitir un frame al cerrar la ventana");

        for ch in 0..2 {
            assert!(
                m.rms_db[ch].abs() < 0.05,
                "RMS esperado ~0 dB, obtenido {}",
                m.rms_db[ch]
            );
            assert!(
                m.peak_db[ch].abs() < 0.05,
                "Peak esperado ~0 dB, obtenido {}",
                m.peak_db[ch]
            );
        }
    }

    #[test]
    fn half_scale_sine_reads_minus_6_peak_and_minus_9_rms() {
        let sr = 48_000;
        let mut acc = MeterAccumulator::new(sr, 2);
        let (mut prod, mut cons) = meter_channel();

        let frames = (sr / 30) as usize;
        let freq = 900.0; // múltiplo exacto de 30 Hz => ciclos enteros en la ventana
        let mut buf = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = 0.5 * (TAU * freq * (i as f64) / (sr as f64)).sin();
            let sample = (s * 2_147_483_648.0).round() as i32;
            buf.push(sample);
            buf.push(sample);
        }

        acc.process(&buf, &mut prod);
        let m = cons.pop().expect("debe emitir un frame");

        for ch in 0..2 {
            assert!(
                (m.peak_db[ch] - (-6.02)).abs() < 0.1,
                "Peak esperado ~-6.02 dB, obtenido {}",
                m.peak_db[ch]
            );
            assert!(
                (m.rms_db[ch] - (-9.03)).abs() < 0.1,
                "RMS esperado ~-9.03 dB, obtenido {}",
                m.rms_db[ch]
            );
        }
    }

    #[test]
    fn silence_reads_meter_floor() {
        let sr = 48_000;
        let mut acc = MeterAccumulator::new(sr, 2);
        let (mut prod, mut cons) = meter_channel();

        let buf = vec![0i32; (sr / 30) as usize * 2];
        acc.process(&buf, &mut prod);
        let m = cons.pop().expect("debe emitir un frame");

        assert_eq!(m.rms_db, [METER_FLOOR_DB, METER_FLOOR_DB]);
        assert_eq!(m.peak_db, [METER_FLOOR_DB, METER_FLOOR_DB]);
    }
}
