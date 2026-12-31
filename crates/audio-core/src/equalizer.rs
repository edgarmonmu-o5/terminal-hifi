//! Ecualizador gráfico de 2/3 de octava. Se ejecuta en el hilo de decodificación.
pub const HZ: [u32; 15] = [
    25, 40, 63, 100, 160, 250, 400, 630, 1000, 1600, 2500, 4000, 6300, 10000, 16000,
];
pub const LABELS: [&str; 15] = [
    "25", "40", "63", "100", "160", "250", "400", "630", "1k", "1.6k", "2.5k", "4k", "6.3k", "10k",
    "16k",
];

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
    pub db: [i8; 15],
}
impl Settings {
    pub fn active(self, rate: u32) -> bool {
        self.enabled
            && self
                .db
                .iter()
                .zip(HZ)
                .any(|(&db, hz)| db != 0 && hz * 2 < rate)
    }
}

// Biquad de pico normalizado (Audio EQ Cookbook, forma directa II transpuesta).
struct Peak {
    b0: f64,
    b1: f64,
    b2: f64,
    a2: f64,
    z: Vec<[f64; 2]>,
}
impl Peak {
    fn new(rate: u32, channels: usize, hz: u32, db: i8) -> Self {
        let w = std::f64::consts::TAU * hz as f64 / rate as f64;
        let a = 10f64.powf(f64::from(db.clamp(-12, 12)) / 40.);
        let alpha = w.sin() / (2. * 2.145);
        let norm = 1. / (1. + alpha / a);
        Self {
            b0: (1. + alpha * a) * norm,
            b1: -2. * w.cos() * norm,
            b2: (1. - alpha * a) * norm,
            a2: (1. - alpha / a) * norm,
            z: vec![[0.; 2]; channels],
        }
    }
    #[inline]
    fn sample(&mut self, ch: usize, x: f64) -> f64 {
        let z = &mut self.z[ch];
        let y = self.b0 * x + z[0];
        z[0] = self.b1 * (x - y) + z[1];
        z[1] = self.b2 * x - self.a2 * y;
        y
    }
}

struct Bank {
    settings: Settings,
    peaks: Vec<Peak>,
}
impl Bank {
    fn new(rate: u32, channels: usize, settings: Settings) -> Self {
        let peaks = HZ
            .into_iter()
            .zip(settings.db)
            .filter(|&(hz, db)| settings.enabled && hz * 2 < rate && db != 0)
            .map(|(hz, db)| Peak::new(rate, channels, hz, db))
            .collect();
        Self { settings, peaks }
    }
    fn sample(&mut self, ch: usize, x: f64) -> f64 {
        self.peaks.iter_mut().fold(x, |s, p| p.sample(ch, s))
    }
}

pub(crate) struct Equalizer {
    rate: u32,
    channels: usize,
    current: Bank,
    previous: Option<Bank>,
    fade: usize,
    remaining: usize,
    attenuation: f64,
    release: f64,
}
impl Equalizer {
    pub fn new(rate: u32, channels: usize, settings: Settings) -> Self {
        Self {
            rate,
            channels,
            current: Bank::new(rate, channels, settings),
            previous: None,
            fade: (rate as usize / 100).max(1),
            remaining: 0,
            attenuation: 1.,
            release: 1. - (-1. / (0.08 * rate as f64)).exp(),
        }
    }
    pub fn active(&self) -> bool {
        !self.current.peaks.is_empty() || self.previous.is_some()
    }
    pub fn update(&mut self, s: Settings) {
        if self.current.settings == s {
            return;
        }
        let next = Bank::new(self.rate, self.channels, s);
        if self.current.peaks.is_empty() && next.peaks.is_empty() && self.previous.is_none() {
            self.current = next;
            return;
        }
        // Varios mensajes del control en el mismo bloque se combinan en un cambio.
        if self.remaining != self.fade {
            self.previous = Some(std::mem::replace(&mut self.current, next));
            self.remaining = self.fade;
        } else {
            self.current = next;
        }
    }
    pub fn process(&mut self, buf: &mut [f64], gain: f64, protect: bool) {
        if !self.active() {
            return;
        }
        for frame in buf.chunks_exact_mut(self.channels) {
            let mix = self.remaining as f64 / self.fade as f64;
            let mut peak = 0f64;
            for (ch, x) in frame.iter_mut().enumerate() {
                let y = self.current.sample(ch, *x);
                *x = if let Some(prev) = self.previous.as_mut() {
                    y + mix * (prev.sample(ch, *x) - y)
                } else {
                    y
                };
                peak = peak.max(x.abs());
            }
            // Limitador de picos de muestra enlazado para mantener la imagen estéreo.
            if protect {
                self.attenuation += (1. - self.attenuation) * self.release;
                if peak * gain * self.attenuation > 0.999 {
                    self.attenuation = 0.999 / (peak * gain);
                }
                for x in frame {
                    *x *= self.attenuation;
                }
            }
            if self.remaining > 0 {
                self.remaining -= 1;
                if self.remaining == 0 {
                    self.previous = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn band(i: usize, g: i8) -> Settings {
        let mut s = Settings {
            enabled: true,
            ..Default::default()
        };
        s.db[i] = g;
        s
    }
    #[test]
    fn all_centers_match_gain_within_point_one_db() {
        for (i, hz) in HZ.iter().enumerate() {
            for gain in [-12, 6, 12] {
                let mut eq = Equalizer::new(48000, 1, band(i, gain));
                let mut x: Vec<_> = (0..48000)
                    .map(|n| 0.1 * (std::f64::consts::TAU * (*hz as f64) * n as f64 / 48000.).sin())
                    .collect();
                let power = |x: &[f64]| x[24000..].iter().map(|v| v * v).sum::<f64>();
                let before = power(&x);
                eq.process(&mut x, 1., true);
                let db = 10. * (power(&x) / before).log10();
                assert!((db - f64::from(gain)).abs() < 0.1, "{hz} Hz {db} dB");
            }
        }
    }
    #[test]
    fn bypass_flat_and_above_nyquist_are_bit_exact() {
        let mut off = band(1, 6);
        off.enabled = false;
        for s in [off, band(2, 0), band(14, 12)] {
            let mut eq = Equalizer::new(32000, 2, s);
            let mut x = [0.1, -0.3, 1., -1.];
            let y = x;
            eq.process(&mut x, 1., true);
            assert_eq!(x, y);
            assert!(!eq.active());
        }
    }
    #[test]
    fn limiter_preserves_balance_and_channels_have_independent_state() {
        let mut eq = Equalizer::new(
            44100,
            3,
            Settings {
                enabled: true,
                db: [12; 15],
            },
        );
        let mut data = [1., -0.5, 0.].repeat(2048);
        eq.process(&mut data, 1.5, true);
        for frame in data.as_chunks::<3>().0 {
            assert!((frame[0] * 1.5).abs() <= 1.);
            assert_eq!(frame[1], -0.5 * frame[0]);
            assert_eq!(frame[2], 0.);
        }
    }
    #[test]
    fn transitions_and_filter_history_survive_block_boundaries() {
        let render = |block| {
            let mut eq = Equalizer::new(48000, 2, Settings::default());
            eq.update(band(0, 8));
            eq.update(band(8, 6));
            let mut x = [0.25, -0.1].repeat(1200);
            for chunk in x.chunks_mut(block) {
                eq.process(chunk, 1., true);
            }
            assert_eq!(x[0], 0.25);
            eq.update(Settings::default());
            eq.process(&mut x, 1., true);
            assert!(!eq.active());
            x
        };
        assert_eq!(render(8), render(2400));
    }
}
