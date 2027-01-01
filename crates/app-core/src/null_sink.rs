// Clocked test output for the Windows runner with no sound card.
use audio_core::*;
use std::sync::{Arc, atomic::Ordering};
pub struct Sink;
struct Stream(NegotiatedFormat, Arc<SharedState>);
impl AudioBackend for Sink {
    fn name(&self) -> &'static str {"Salida de prueba"}
    fn list_devices(&self) -> Result<Vec<DeviceInfo>> {
        Ok(vec![DeviceInfo{id:"demo".into(), name:self.name().into(), is_default:true}])
    }
    fn open(&mut self, r:&StreamRequest, mut src:RenderSource) -> Result<Box<dyn OutputStream>> {
        let rate=r.format.sample_rate;
        let ch=r.format.channels;
        let format=NegotiatedFormat{sample_rate:rate,channels:ch,container:ContainerFormat::S32,
            bit_perfect:false,exclusive:false,timing_mode:r.timing_mode,hardware_volume_supported:false,
            buffer_frames:rate/100,device_name:self.name().into()};
        let shared=src.shared.clone();
        std::thread::spawn(move||{
            let mut meter=MeterAccumulator::new(rate,ch);
            let mut block=vec![0i32;(rate/100) as usize*ch as usize];
            while !src.shared.stop.load(Ordering::Acquire) {
                let n=src.fill(&mut block,ch as usize);
                meter.process(&block,&mut src.meter);
                if let Some(t)=&mut src.fft_tap {push_fft_tap_rt(&block,ch as usize,t);}
                src.shared.frames_played.fetch_add(n as u64,Ordering::Release);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        });
        Ok(Box::new(Stream(format,shared)))
    }
}
impl OutputStream for Stream {
    fn negotiated(&self)->&NegotiatedFormat{&self.0}
    fn is_finished(&self)->bool{false}
    fn stop(self:Box<Self>)->Result<()> {self.1.stop.store(true,Ordering::Release);Ok(())}
}
