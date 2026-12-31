//! Salida Linux por ALSA. El modo directo exige hw: sin conversiones de ALSA.
//! "null" solo se selecciona explícitamente para pruebas sin tarjeta de sonido.
use super::{AudioBackend, DeviceInfo, OutputStream, RenderSource, SharedState, StreamRequest};
use crate::{
    AudioError, ContainerFormat, MeterAccumulator, NegotiatedFormat, Result,
    candidate_containers_for_format, pack_into, push_fft_tap_rt,
};
use alsa::{
    Direction, PCM, ValueOr,
    device_name::HintIter,
    pcm::{Access, Format, HwParams},
};
use std::sync::{Arc, atomic::Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub struct AlsaBackend {
    pub device: String,
}

impl AlsaBackend {
    pub fn new(device: impl Into<String>) -> Self {
        Self {
            device: device.into(),
        }
    }

    fn select(&self, req: &StreamRequest) -> Result<String> {
        let Some(name) = req.device.as_deref() else {
            return Ok(self.device.clone());
        };
        if name.starts_with("hw:") || matches!(name, "null" | "pipewire" | "pulse" | "default") {
            return Ok(name.into());
        }
        let query = name.to_lowercase();
        self.list_devices()?
            .into_iter()
            .find(|d| {
                d.name.to_lowercase().contains(&query) || d.id.to_lowercase().contains(&query)
            })
            .map(|d| d.id)
            .ok_or_else(|| AudioError::DeviceNotFound(name.into()))
    }
}

fn error(e: alsa::Error) -> AudioError {
    if std::io::Error::from_raw_os_error(e.errno()).kind() == std::io::ErrorKind::ResourceBusy {
        AudioError::DeviceInUse
    } else {
        AudioError::Backend(e.to_string())
    }
}

fn configure(
    pcm: &PCM,
    req: &StreamRequest,
    rate: u32,
    container: ContainerFormat,
) -> alsa::Result<()> {
    let h = HwParams::any(pcm)?;
    h.set_rate_resample(false)?;
    h.set_access(Access::RWInterleaved)?;
    h.set_channels(req.format.channels.into())?;
    h.set_rate(rate, ValueOr::Nearest)?;
    // S24_LE de ALSA alinea a la derecha. Para 24 en 32 se usa S32_LE.
    h.set_format(match container {
        ContainerFormat::S16 => Format::S16LE,
        ContainerFormat::S24Packed => Format::S243LE,
        _ => Format::S32LE,
    })?;
    let buffer_us = req.buffer_ms.clamp(4, 500) * 1000;
    h.set_period_time_near(buffer_us / 4, ValueOr::Nearest)?;
    h.set_buffer_time_near(buffer_us, ValueOr::Nearest)?;
    pcm.hw_params(&h)?;
    Ok(())
}

impl AudioBackend for AlsaBackend {
    fn name(&self) -> &'static str {
        "ALSA"
    }
    fn list_devices(&self) -> Result<Vec<DeviceInfo>> {
        let mut devices = Vec::new();
        for hint in HintIter::new(None, c"pcm").map_err(error)? {
            if hint.direction == Some(Direction::Capture) {
                continue;
            }
            let Some(id) = hint.name.filter(|s| s.starts_with("hw:")) else {
                continue;
            };
            let name = hint.desc.unwrap_or_else(|| id.clone()).replace('\n', " · ");
            devices.push(DeviceInfo {
                is_default: id == self.device,
                name,
                id,
            });
        }
        Ok(devices)
    }
    fn open(&mut self, req: &StreamRequest, src: RenderSource) -> Result<Box<dyn OutputStream>> {
        let device = self.select(req)?;
        if req.format.is_dop && !device.starts_with("hw:") {
            return Err(AudioError::Unsupported(
                "DoP requiere salida directa. Usa --dsd-pcm",
            ));
        }
        let pcm = PCM::new(&device, Direction::Playback, true).map_err(error)?;
        let fmt = req.format;
        let mut rates = vec![fmt.sample_rate];
        if req.allow_rate_fallback && !fmt.is_dop {
            rates.extend([96_000, 48_000, 44_100, 88_200, 176_400, 192_000]);
        }
        let candidates = candidate_containers_for_format(fmt);
        for rate in rates {
            for &(container, exact) in &candidates {
                if container == ContainerFormat::S24In32
                    || configure(&pcm, req, rate, container).is_err()
                {
                    continue;
                }
                let (buffer, period) = pcm.get_params().map_err(error)?;
                let direct = device.starts_with("hw:")
                    && pcm.get_type().map_err(error)? == alsa::pcm::Type::Hw;
                let negotiated = NegotiatedFormat {
                    sample_rate: rate,
                    channels: fmt.channels,
                    container,
                    bit_perfect: direct && exact && rate == fmt.sample_rate,
                    exclusive: direct,
                    timing_mode: req.timing_mode,
                    hardware_volume_supported: false,
                    buffer_frames: buffer as u32,
                    device_name: device,
                };
                let shared = src.shared.clone();
                let worker = shared.clone();
                let cfg = negotiated.clone();
                let join = thread::Builder::new()
                    .name("thfi-render".into())
                    .spawn(move || {
                        let result = render(pcm, src, &cfg, period.max(1) as usize);
                        if result.is_err() {
                            worker.device_lost.store(true, Ordering::Release);
                        }
                        worker.finished.store(true, Ordering::Release);
                        result
                    })?;
                return Ok(Box::new(AlsaStream {
                    negotiated,
                    shared,
                    join: Some(join),
                }));
            }
        }
        Err(AudioError::UnsupportedFormat {
            sample_rate: fmt.sample_rate,
            channels: fmt.channels,
            bits: fmt.bits_per_sample,
            reason: format!("sin formato ALSA compatible en {device}"),
        })
    }
}

fn render(pcm: PCM, mut src: RenderSource, cfg: &NegotiatedFormat, period: usize) -> Result<()> {
    let channels = cfg.channels as usize;
    let stride = channels * cfg.container.bytes();
    let mut samples = vec![0; period * channels];
    let mut bytes = vec![0; period * stride];
    let mut meter = MeterAccumulator::new(cfg.sample_rate, cfg.channels);
    let io = pcm.io_bytes();
    while !src.shared.stop.load(Ordering::Acquire) {
        // Mantener el reloj incluso durante pausa y silencios DoP. Solo los frames
        // reales cuentan para el título y la posición. El último bloque puede ser corto.
        let real = crate::render_checked(|| src.fill(&mut samples, channels));
        let count = if src.shared.eos.load(Ordering::Acquire) && src.samples.is_empty() {
            if real == 0 {
                break;
            }
            real
        } else {
            period
        };
        crate::render_checked(|| {
            let input = &samples[..count * channels];
            meter.process(input, &mut src.meter);
            if let Some(tap) = &mut src.fft_tap {
                push_fft_tap_rt(input, channels, tap);
            }
            pack_into(input, &mut bytes[..count * stride], cfg.container);
        });
        let mut sent = 0;
        while sent < count && !src.shared.stop.load(Ordering::Acquire) {
            match io.writei(&bytes[sent * stride..count * stride]) {
                Ok(0) => {
                    pcm.wait(Some(20)).map_err(error)?;
                }
                Ok(n) => {
                    let delivered = n.min(real.saturating_sub(sent));
                    sent += n;
                    src.shared
                        .frames_played
                        .fetch_add(delivered as u64, Ordering::Release);
                }
                Err(e) if would_block(e) => {
                    pcm.wait(Some(20)).map_err(error)?;
                }
                Err(e) => {
                    pcm.recover(-e.errno(), true).map_err(error)?;
                    src.shared.underruns.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        if cfg.device_name == "null" {
            // El PCM virtual carece de reloj físico y aceptaría datos sin límite.
            thread::sleep(Duration::from_secs_f64(
                count as f64 / f64::from(cfg.sample_rate),
            ));
        }
    }
    drop(io);
    while !src.shared.stop.load(Ordering::Acquire) {
        match pcm.drain() {
            Ok(()) => return Ok(()),
            Err(e) if would_block(e) => thread::sleep(Duration::from_millis(2)),
            Err(e) => return Err(error(e)),
        }
    }
    let _ = pcm.drop();
    Ok(())
}

fn would_block(e: alsa::Error) -> bool {
    std::io::Error::from_raw_os_error(e.errno()).kind() == std::io::ErrorKind::WouldBlock
}

struct AlsaStream {
    negotiated: NegotiatedFormat,
    shared: Arc<SharedState>,
    join: Option<JoinHandle<Result<()>>>,
}
impl AlsaStream {
    fn finish(&mut self) -> Result<()> {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(handle) = self.join.take() {
            return handle
                .join()
                .map_err(|_| AudioError::StreamFailed("fallo del hilo ALSA".into()))?;
        }
        Ok(())
    }
}
impl OutputStream for AlsaStream {
    fn negotiated(&self) -> &NegotiatedFormat {
        &self.negotiated
    }
    fn is_finished(&self) -> bool {
        self.shared.finished.load(Ordering::Acquire)
    }
    fn stop(mut self: Box<Self>) -> Result<()> {
        self.finish()
    }
}
impl Drop for AlsaStream {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}
