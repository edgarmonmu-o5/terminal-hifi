//! Windows x64 driver apartment. All allocation and driver negotiation
//! happens before start. The ASIO callback only touches preallocated data.
use crate::{
    AudioError, ContainerFormat, MeterAccumulator, NegotiatedFormat, Result,
    backend::{DeviceInfo, OutputStream, RenderSource, SharedState, StreamRequest},
    push_fft_tap_rt,
};
use std::{
    ffi::c_void,
    sync::{Arc, atomic::Ordering, mpsc},
    thread,
    time::Duration,
};
unsafe extern "C" {
    fn th_asio_list(i: u32, out: *mut u16) -> i32;
    fn th_asio_open(
        name: *const u16,
        channels: i32,
        hz: i32,
        dsd: i32,
        frames: *mut i32,
        kind: *mut i32,
        stage: *mut i32,
    ) -> *mut c_void;
    fn th_asio_start(
        h: *mut c_void,
        ctx: *mut c_void,
        render: unsafe extern "C" fn(*mut c_void, *mut *mut u8),
    ) -> i32;
    fn th_asio_poll(h: *mut c_void) -> i32;
    fn th_asio_close(h: *mut c_void);
}
pub(crate) fn devices() -> Vec<DeviceInfo> {
    let mut list = vec![];
    for i in 0..1024 {
        let mut buf = [0u16; 256];
        // SAFETY: registry names are at most 255 UTF-16 units plus a NUL.
        match unsafe { th_asio_list(i, buf.as_mut_ptr()) } {
            0 => break,
            1 => {
                let name = String::from_utf16_lossy(
                    &buf[..buf.iter().position(|x| *x == 0).unwrap_or(256)],
                );
                list.push(DeviceInfo {
                    id: format!("asio:{name}"),
                    name: format!("ASIO · {name}"),
                    is_default: false,
                });
            }
            _ => continue,
        }
    }
    list
}
struct Context {
    source: RenderSource,
    pcm: Vec<i32>,
    channels: usize,
    kind: i32,
    meter: MeterAccumulator,
    drain: u8,
}
unsafe extern "C" fn render(ctx: *mut c_void, planes: *mut *mut u8) {
    // SAFETY: start registers a fixed address, C++ serializes callbacks and
    // close waits for outstanding calls. All channel pointers were validated.
    let c = unsafe { &mut *ctx.cast::<Context>() };
    let out = unsafe { std::slice::from_raw_parts(planes, c.channels) };
    crate::render_checked(|| {
        let n = c.source.fill(&mut c.pcm, c.channels);
        let shared = &c.source.shared;
        if c.kind < 32 {
            c.meter.process(&c.pcm, &mut c.source.meter);
            if let Some(t) = &mut c.source.fft_tap {
                push_fft_tap_rt(&c.pcm, c.channels, t);
            }
        }
        for (i, ptr) in out.iter().enumerate() {
            let width = match c.kind {
                16 | 32 | 33 => 2,
                17 => 3,
                _ => 4,
            };
            // SAFETY: the host checked the negotiated sample type and bank size.
            let bytes =
                unsafe { std::slice::from_raw_parts_mut(*ptr, c.pcm.len() / c.channels * width) };
            super::write_plane(&c.pcm, c.channels, i, c.kind, bytes);
        }
        shared.frames_played.fetch_add(n as u64, Ordering::Release);
        if shared.eos.load(Ordering::Acquire) && c.source.samples.is_empty() && n == 0 {
            c.drain = c.drain.saturating_add(1);
            if c.drain >= 2 {
                shared.finished.store(true, Ordering::Release);
            }
        } else {
            c.drain = 0;
        }
    });
}
struct Stream {
    format: NegotiatedFormat,
    shared: Arc<SharedState>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Stream {
    fn end(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        self.end()
    }
}
impl OutputStream for Stream {
    fn negotiated(&self) -> &NegotiatedFormat {
        &self.format
    }
    fn is_finished(&self) -> bool {
        self.shared.finished.load(Ordering::Acquire)
    }
    fn stop(mut self: Box<Self>) -> Result<()> {
        self.end();
        Ok(())
    }
}
pub(crate) fn open(
    req: &StreamRequest,
    source: RenderSource,
    id: &str,
) -> Result<Box<dyn OutputStream>> {
    if !devices()
        .iter()
        .any(|d| d.id.strip_prefix("asio:") == Some(id))
    {
        return Err(AudioError::DeviceNotFound(id.to_owned()));
    }
    let name: Vec<u16> = id.encode_utf16().chain([0]).collect();
    let label = format!("ASIO · {id}");
    let f = req.format;
    let timing = req.timing_mode;
    let shared = source.shared.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    let worker = thread::Builder::new()
        .name("thfi-asio".into())
        .spawn(move || {
            let rate = if f.is_dop {
                f.sample_rate * 16
            } else {
                f.sample_rate
            };
            let (mut frames, mut kind, mut stage) = (0, 0, 0);
            // SAFETY: driver is opened, pumped, and closed on this apartment only.
            unsafe {
                let h = th_asio_open(
                    name.as_ptr(),
                    i32::from(f.channels),
                    rate as i32,
                    f.is_dop as i32,
                    &mut frames,
                    &mut kind,
                    &mut stage,
                );
                if h.is_null() {
                    let _ = tx.send(Err(AudioError::UnsupportedFormat {
                        sample_rate: rate,
                        channels: f.channels,
                        bits: if f.is_dop { 1 } else { f.bits_per_sample },
                        reason: format!("ASIO · {label} · etapa {stage}"),
                    }));
                    return;
                }
                let channels = f.channels as usize;
                let mut ctx = Box::new(Context {
                    source,
                    pcm: vec![0; frames as usize * channels],
                    channels,
                    kind,
                    meter: MeterAccumulator::new(f.sample_rate, f.channels),
                    drain: 0,
                });
                let state = ctx.source.shared.clone();
                if th_asio_start(h, (&raw mut *ctx).cast(), render) == 0 {
                    th_asio_close(h);
                    let _ = tx.send(Err(AudioError::DeviceInUse));
                    return;
                }
                let container = match kind {
                    16 => ContainerFormat::S16,
                    17 => ContainerFormat::S24Packed,
                    27 => ContainerFormat::S24In32,
                    _ => ContainerFormat::S32,
                };
                let info = NegotiatedFormat {
                    sample_rate: f.sample_rate,
                    channels: f.channels,
                    container,
                    bit_perfect: !f.is_float && container.valid_bits() >= f.bits_per_sample,
                    exclusive: true,
                    timing_mode: timing,
                    hardware_volume_supported: false,
                    buffer_frames: frames as u32,
                    device_name: label,
                };
                if tx.send(Ok(info)).is_ok() {
                    while !state.stop.load(Ordering::Acquire)
                        && !state.finished.load(Ordering::Acquire)
                    {
                        if th_asio_poll(h) == 0 {
                            state.device_lost.store(true, Ordering::Release);
                            break;
                        }
                        thread::sleep(Duration::from_millis(4));
                    }
                }
                th_asio_close(h);
                state.finished.store(true, Ordering::Release);
            }
        })?;
    let format = rx
        .recv()
        .map_err(|_| AudioError::Backend("ASIO · no se pudo inicializar".into()))??;
    Ok(Box::new(Stream {
        format,
        shared,
        worker: Some(worker),
    }))
}
