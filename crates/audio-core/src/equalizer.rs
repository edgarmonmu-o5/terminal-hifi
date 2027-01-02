//! Ecualizador gráfico de 2/3 de octava. Se ejecuta en el hilo de decodificación.
pub const HZ: [u32; 15] = [
    25, 40, 63, 100, 160, 250, 400, 630, 1000, 1600, 2500, 4000, 6300, 10000, 16000,
];
pub const LABELS: [&str; 15] = [
    "25", "40", "63", "100", "160", "250", "400", "630", "1k", "1.6k", "2.5k", "4k", "6.3k", "10k",
    "16k",
];

use serde::{Deserialize, Serialize};
#[derive(Copy, Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Peak,
    LowShelf,
    HighShelf,
}
#[derive(Copy, Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Filter {
    pub kind: Kind,
    pub hz: f64,
    pub db: f64,
    pub q: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub db: [f64; 15],
    pub q: f64,
    pub preamp: f64,
    pub crossfeed: f64,
    pub balance: f64,
    pub filters: [Filter; 20],
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            db: [0.; 15],
            q: 2.145,
            preamp: 0.,
            crossfeed: 0.,
            balance: 0.,
            filters: [Filter::default(); 20],
        }
    }
}
impl Settings {
    pub fn active(self, rate: u32) -> bool {
        self.enabled
            && (self.preamp != 0.
                || self.crossfeed != 0.
                || self.balance != 0.
                || self.bands(rate).next().is_some())
    }
    fn bands(&self, rate: u32) -> impl Iterator<Item = Filter> + '_ {
        HZ.into_iter()
            .zip(self.db)
            .map(|(hz, db)| Filter {
                hz: hz as f64,
                db,
                q: self.q,
                kind: Kind::Peak,
            })
            .chain(self.filters)
            .filter(move |f| f.db != 0. && f.hz > 0. && f.hz * 2. < rate as f64 && f.valid())
    }
    pub fn valid(&self) -> bool {
        (-36.0..=18.).contains(&self.preamp)
            && (0.05..=50.).contains(&self.q)
            && (0.0..=1.).contains(&self.crossfeed)
            && (-1.0..=1.).contains(&self.balance)
            && self.db.iter().all(|x| (-12.0..=12.).contains(x))
            && self
                .filters
                .iter()
                .all(|f| *f == Filter::default() || f.valid())
    }
    pub fn parse_apo(text: &str) -> Result<Self, String> {
        let mut out = Self {
            enabled: true,
            ..Default::default()
        };
        let mut count = 0;
        for (i, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap().trim().to_ascii_lowercase();
            if line.is_empty() {
                continue;
            }
            let err = || format!("Perfil APO inválido en línea {}", i + 1);
            let fields: Vec<_> = line.split_whitespace().collect();
            let value = |k: &str| {
                fields
                    .iter()
                    .position(|s| *s == k)
                    .and_then(|j| fields.get(j + 1))
                    .and_then(|s| s.parse::<f64>().ok())
                    .ok_or_else(err)
            };
            if line.starts_with("preamp:") {
                out.preamp = value("preamp:")?;
                continue;
            }
            if !line.starts_with("filter") {
                return Err(err());
            }
            if fields.contains(&"off") {
                continue;
            }
            let on = fields.iter().position(|s| *s == "on").ok_or_else(err)?;
            let kind = match fields.get(on + 1).copied() {
                Some("pk" | "peaking" | "peq") => Kind::Peak,
                Some("ls" | "lsc" | "lsq") => Kind::LowShelf,
                Some("hs" | "hsc" | "hsq") => Kind::HighShelf,
                _ => return Err(err()),
            };
            let f = Filter {
                kind,
                hz: value("fc")?,
                db: value("gain")?,
                q: if fields.contains(&"q") {
                    value("q")?
                } else {
                    std::f64::consts::FRAC_1_SQRT_2
                },
            };
            if !f.valid() || count >= 20 {
                return Err(err());
            }
            out.filters[count] = f;
            count += 1;
        }
        if !out.valid() || count == 0 {
            return Err("Se requieren 1–20 filtros PEQ válidos".into());
        }
        Ok(out)
    }
    // Mean logarithmic gain on a log-frequency grid, excluding dynamics.
    pub fn level(&self, rate: u32) -> f64 {
        if !self.enabled {
            return 0.;
        }
        let filters: Vec<_> = self.bands(rate).map(|f| Biquad::new(rate, 1, f)).collect();
        let mut total = 0.;
        for i in 0..96 {
            let hz = 20. * ((rate as f64 * 0.49).min(20000.) / 20.).powf(i as f64 / 95.);
            let w = std::f64::consts::TAU * hz / rate as f64;
            let z = rustfft::num_complex::Complex::from_polar(1., -w);
            for f in &filters {
                total += 20.
                    * ((f.b0 + f.b1 * z + f.b2 * z * z) / (1. + f.a1 * z + f.a2 * z * z))
                        .norm()
                        .max(1e-9)
                        .log10();
            }
        }
        total / 96. + self.preamp
    }
}
impl Filter {
    pub fn valid(self) -> bool {
        (1.0..=192000.).contains(&self.hz)
            && (-36.0..=24.).contains(&self.db)
            && (0.05..=50.).contains(&self.q)
    }
}

struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z: Vec<[f64; 2]>,
}
impl Biquad {
    fn new(rate: u32, channels: usize, f: Filter) -> Self {
        let w = std::f64::consts::TAU * f.hz / rate as f64;
        let c = w.cos();
        let a = 10f64.powf(f.db / 40.);
        let alpha = w.sin() / (2. * f.q);
        let (u, v, r) = (a + 1., a - 1., 2. * a.sqrt() * alpha);
        let [b0, b1, b2, a0, a1, a2] = match f.kind {
            Kind::Peak => [
                1. + alpha * a,
                -2. * c,
                1. - alpha * a,
                1. + alpha / a,
                -2. * c,
                1. - alpha / a,
            ],
            Kind::LowShelf => [
                a * (u - v * c + r),
                2. * a * (v - u * c),
                a * (u - v * c - r),
                u + v * c + r,
                -2. * (v + u * c),
                u + v * c - r,
            ],
            Kind::HighShelf => [
                a * (u + v * c + r),
                -2. * a * (v + u * c),
                a * (u + v * c - r),
                u - v * c + r,
                2. * (v - u * c),
                u - v * c - r,
            ],
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            z: vec![[0.; 2]; channels],
        }
    }
    fn sample(&mut self, ch: usize, x: f64) -> f64 {
        let z = &mut self.z[ch];
        let y = self.b0 * x + z[0];
        z[0] = self.b1 * x - self.a1 * y + z[1];
        z[1] = self.b2 * x - self.a2 * y;
        y
    }
}

struct Bank {
    settings: Settings,
    peaks: Vec<Biquad>,
    pre: f64,
    low: [f64; 2],
    alpha: f64,
    active: bool,
}
impl Bank {
    fn new(rate: u32, channels: usize, settings: Settings) -> Self {
        let active = settings.active(rate) && settings.valid();
        let peaks = if active {
            settings
                .bands(rate)
                .map(|f| Biquad::new(rate, channels, f))
                .collect()
        } else {
            vec![]
        };
        Self {
            settings,
            peaks,
            pre: 10f64.powf(settings.preamp / 20.),
            low: [0.; 2],
            alpha: 1. - (-std::f64::consts::TAU * 700. / rate as f64).exp(),
            active,
        }
    }
    fn frame(&mut self, s: &mut [f64]) {
        if !self.active {
            return;
        }
        for (ch, x) in s.iter_mut().enumerate() {
            *x = self
                .peaks
                .iter_mut()
                .fold(*x * self.pre, |x, p| p.sample(ch, x));
        }
        if s.len() == 2 {
            let blend = self.settings.crossfeed * 0.45;
            for (lp, x) in self.low.iter_mut().zip(s.iter()) {
                *lp += self.alpha * (*x - *lp);
            }
            let delta = blend * (self.low[1] - self.low[0]);
            s[0] = (s[0] + delta) * (1. - self.settings.balance.max(0.));
            s[1] = (s[1] - delta) * (1. + self.settings.balance.min(0.));
        }
    }
}

pub(crate) struct Equalizer {
    pub fir: Option<crate::fir::Fir>,
    tmp: Vec<f64>,
    rate: u32,
    channels: usize,
    current: Bank,
    previous: Option<Bank>,
    fade: usize,
    remaining: usize,
    attenuation: f64,
    hold: usize,
    level: Option<f64>,
    rise: f64,
    release: f64,
}
impl Equalizer {
    pub fn new(rate: u32, channels: usize, settings: Settings) -> Self {
        Self {
            rate,
            channels,
            fir: None,
            tmp: vec![0.; channels],
            current: Bank::new(rate, channels, settings),
            previous: None,
            fade: (rate as usize / 100).max(1),
            remaining: 0,
            attenuation: 1.,
            hold: 0,
            level: None,
            rise: 1. - (-1. / (0.035 * rate as f64)).exp(),
            release: 1. - (-1. / (0.35 * rate as f64)).exp(),
        }
    }
    pub fn active(&self) -> bool {
        self.fir.is_some() || self.current.active || self.previous.is_some()
    }
    pub fn reset(&mut self, s: Settings) {
        let mut fir = self.fir.take();
        if let Some(f) = &mut fir {
            f.reset();
        }
        *self = Self::new(self.rate, self.channels, s);
        self.fir = fir;
    }
    pub fn update(&mut self, s: Settings) {
        if self.current.settings == s {
            return;
        }
        let next = Bank::new(self.rate, self.channels, s);
        if !self.current.active && !next.active && self.previous.is_none() {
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
    // Keep the envelope across blocks and gapless transitions. Even without
    // a filter, ReplayGain and the resampler can exceed the PCM range.
    pub fn needs_output(&mut self, gain: f64) -> bool {
        let level = *self.level.get_or_insert(gain);
        self.active() || gain != 1.0 || level != gain || self.attenuation < 1.0
    }
    pub fn process(&mut self, buf: &mut [f64], gain: f64, protect: bool) {
        let mut level = *self.level.get_or_insert(gain);
        if let Some(f) = &mut self.fir {
            f.process(buf);
        }
        for frame in buf.chunks_exact_mut(self.channels) {
            let mix = self.remaining as f64 / self.fade as f64;
            if let Some(prev) = self.previous.as_mut() {
                self.tmp.copy_from_slice(frame);
                prev.frame(&mut self.tmp);
                self.current.frame(frame);
                for (x, y) in frame.iter_mut().zip(&self.tmp) {
                    *x += mix * (*y - *x);
                }
            } else {
                self.current.frame(frame);
            }
            // Reductions take effect immediately. Recover gain gradually,
            // using one coefficient for every channel in a frame.
            if gain <= level + 1e-8 {
                level = gain;
            } else {
                level += (gain - level) * self.rise;
            }
            if protect {
                let peak = frame.iter().map(|x| x.abs()).fold(0f64, f64::max) * level;
                if self.hold > 0 {
                    self.hold -= 1;
                } else {
                    self.attenuation += (1. - self.attenuation) * self.release;
                    if self.attenuation > 1. - 1e-8 {
                        self.attenuation = 1.;
                    }
                }
                if peak * self.attenuation > 1. {
                    self.attenuation = 0.999 / peak;
                    self.hold = self.rate as usize / 20;
                }
            } else {
                self.attenuation = 1.;
                self.hold = 0;
            }
            for x in frame {
                *x *= level * self.attenuation;
            }
            if self.remaining > 0 {
                self.remaining -= 1;
                if self.remaining == 0 {
                    self.previous = None;
                }
            }
        }
        self.level = Some(level);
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
        s.db[i] = g.into();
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
                db: [12.; 15],
                ..Default::default()
            },
        );
        let mut data = [1., -0.5, 0.].repeat(2048);
        eq.process(&mut data, 1.5, true);
        for frame in data.as_chunks::<3>().0 {
            assert!(frame[0].abs() <= 1.);
            assert_eq!(frame[1], -0.5 * frame[0]);
            assert_eq!(frame[2], 0.);
        }
    }
    #[test]
    fn unfiltered_gain_and_resampler_peaks_are_linked_and_recover_gradually() {
        let mut eq = Equalizer::new(48000, 2, Settings::default());
        let mut first = [0.5, 0.25];
        eq.process(&mut first, 0.25, true);
        assert_eq!(first, [0.125, 0.0625]);
        assert!(eq.needs_output(1.));
        let mut step = [0.5, 0.25].repeat(12000);
        eq.process(&mut step, 1., true);
        assert!(step[0] < 0.126 && step[23998] > 0.49);
        let mut peak = [1.3, -0.65];
        eq.process(&mut peak, 1., true);
        assert!(peak[0] <= 1. && peak[1] == -0.5 * peak[0]);
        let mut after = [0.5, 0.25].repeat(2400);
        eq.process(&mut after, 1., true);
        assert!(after[4798] < 0.39);
        eq.process(&mut after, 0., true);
        assert!(after.iter().all(|v| *v == 0.));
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

#[test]
fn profile_and_preamp() {
    let s=Settings::parse_apo("Preamp: -6.0 dB\nFilter 1: ON PK Fc 1000 Hz Gain 3.5 dB Q 1.5\nFilter 2: ON LS Fc 80 Hz Gain 2.0 dB Q 0.7\nFilter 3: ON HS Fc 6000 Hz Gain -1.0 dB Q 0.8").unwrap();
    assert_eq!(s.filters[0].db, 3.5);
    assert!(s.level(48000).is_finite());
    assert!(Settings::parse_apo("Filter: ON PK Fc 80 Hz Gain 6 dB Q -1").is_err());
    let mut e = Equalizer::new(
        48000,
        2,
        Settings {
            enabled: true,
            preamp: -6.,
            ..Default::default()
        },
    );
    let mut x = [1., -1.];
    e.process(&mut x, 1., true);
    assert!((x[0] - 0.501187).abs() < 1e-6);
    assert_eq!(x[0], -x[1]);
}
