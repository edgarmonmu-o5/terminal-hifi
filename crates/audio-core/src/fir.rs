//! FFT overlap-add on the decode thread. One response per channel or shared mono IR.
use crate::{AudioError, Result, open_decoder};
use rustfft::{Fft, FftPlanner, num_complex::Complex64};
use std::{path::Path, sync::Arc};
pub(crate) struct Fir {
    fft: Arc<dyn Fft<f64>>,
    inverse: Arc<dyn Fft<f64>>,
    ir: Vec<Vec<Complex64>>,
    tails: Vec<Vec<f64>>,
    buf: Vec<Complex64>,
    scratch: Vec<Complex64>,
}
impl Fir {
    pub fn load(path: &Path, rate: u32, channels: usize) -> Result<Self> {
        if !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("wav"))
        {
            return Err(AudioError::Unsupported("FIR requiere un archivo WAV"));
        }
        let mut d = open_decoder(path)?;
        let fmt = d.format();
        let n = fmt.channels as usize;
        if fmt.sample_rate != rate || !(n == 1 || n == channels) {
            return Err(AudioError::Unsupported(
                "FIR requiere la frecuencia de salida y canales compatibles",
            ));
        }
        let mut ir = vec![Vec::new(); n];
        let mut packet = vec![];
        while d.read(&mut packet)? > 0 {
            if ir[0].len() + packet.len() / n > 65536 {
                return Err(AudioError::Unsupported(
                    "FIR admite hasta 65536 muestras por canal",
                ));
            }
            for frame in packet.chunks_exact(n) {
                for (ch, v) in frame.iter().enumerate() {
                    ir[ch].push(*v as f64 / 2147483648.);
                }
            }
        }
        if ir[0].is_empty() {
            return Err(AudioError::Unsupported("FIR vacío"));
        }
        Ok(Self::new(ir, channels))
    }
    fn new(ir: Vec<Vec<f64>>, channels: usize) -> Self {
        let overlap = ir[0].len() - 1;
        let size = (overlap + 4096).next_power_of_two();
        let mut p = FftPlanner::new();
        let fft = p.plan_fft_forward(size);
        let inverse = p.plan_fft_inverse(size);
        let scratch = vec![
            Complex64::default();
            fft.get_inplace_scratch_len()
                .max(inverse.get_inplace_scratch_len())
        ];
        let ir = ir
            .into_iter()
            .map(|v| {
                let mut b = vec![Complex64::default(); size];
                for (x, y) in b.iter_mut().zip(v) {
                    x.re = y;
                }
                fft.process(&mut b);
                b
            })
            .collect();
        Self {
            fft,
            inverse,
            ir,
            tails: vec![vec![0.; overlap]; channels],
            buf: vec![Complex64::default(); size],
            scratch,
        }
    }
    pub fn reset(&mut self) {
        for t in &mut self.tails {
            t.fill(0.);
        }
    }
    pub fn process(&mut self, out: &mut [f64]) {
        let ch = self.tails.len();
        let scale = 1. / self.buf.len() as f64;
        for frames in out.chunks_mut(ch * 4096) {
            let len = frames.len() / ch;
            for (k, tail) in self.tails.iter_mut().enumerate() {
                self.buf.fill(Complex64::default());
                for (sample, x) in frames.iter().skip(k).step_by(ch).zip(&mut self.buf) {
                    x.re = *sample;
                }
                self.fft
                    .process_with_scratch(&mut self.buf, &mut self.scratch);
                for (x, h) in self.buf.iter_mut().zip(&self.ir[k % self.ir.len()]) {
                    *x *= h;
                }
                self.inverse
                    .process_with_scratch(&mut self.buf, &mut self.scratch);
                for (x, t) in self.buf.iter_mut().zip(tail.iter()) {
                    x.re += t / scale;
                }
                for (sample, x) in frames.iter_mut().skip(k).step_by(ch).zip(&self.buf) {
                    *sample = x.re * scale;
                }
                for (t, x) in tail.iter_mut().zip(&self.buf[len..]) {
                    *t = x.re * scale;
                }
            }
        }
    }
}
#[test]
fn overlap() {
    let mut f = Fir::new(vec![vec![0.5, -0.25, 0.125]], 2);
    let mut a = [1., 0., 0., 0., 0., 0.];
    for s in a.chunks_mut(2) {
        f.process(s);
    }
    for (x, y) in a.into_iter().zip([0.5, 0., -0.25, 0., 0.125, 0.]) {
        assert!((x - y).abs() < 1e-12);
    }
}
