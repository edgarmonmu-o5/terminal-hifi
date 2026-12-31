//! An audio source with absolute CD-frame offsets. Positions exposed to the UI
//! are relative to the segment, including after seeks and session restore.
use crate::{
    CodecInfo, Decoder, DsdOutputMode, Result, StreamFormat, TrackMetadata,
    open_decoder_with_dsd_mode,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Source {
    pub path: PathBuf,
    pub start75: u64,
    pub end75: Option<u64>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub number: Option<u32>,
    pub entry: u64,
}
impl From<PathBuf> for Source {
    fn from(path: PathBuf) -> Self {
        Self {
            path,
            ..Default::default()
        }
    }
}
impl Source {
    pub fn metadata(&self) -> TrackMetadata {
        let mut m = crate::read_metadata(&self.path);
        if self.title.is_some() {
            m.title = self.title.clone();
        }
        if self.artist.is_some() {
            m.artist = self.artist.clone();
        }
        if self.album.is_some() {
            m.album = self.album.clone();
        }
        m.track_number = self.number.or(m.track_number);
        m
    }
    pub fn open(&self, mode: DsdOutputMode) -> Result<Box<dyn Decoder>> {
        let inner = open_decoder_with_dsd_mode(&self.path, mode)?;
        let rate = inner.format().sample_rate as u64;
        let frame = |t: u64| t.saturating_mul(rate) / 75;
        let start = frame(self.start75);
        let end = match (self.end75.map(frame), inner.total_frames()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if end.is_some_and(|v| v < start) {
            return Err(crate::AudioError::Decode("Intervalo CUE inválido".into()));
        }
        let mut d = Segment {
            inner,
            start,
            length: end.map(|x| x - start),
            at: 0,
            skip: 0,
        };
        if start > 0 {
            d.seek(0.)?;
        }
        Ok(Box::new(d))
    }
}
struct Segment {
    inner: Box<dyn Decoder>,
    start: u64,
    length: Option<u64>,
    at: u64,
    skip: u64,
}
impl Decoder for Segment {
    fn format(&self) -> StreamFormat {
        self.inner.format()
    }
    fn codec_info(&self) -> CodecInfo {
        self.inner.codec_info()
    }
    fn total_frames(&self) -> Option<u64> {
        self.length
    }
    fn seek(&mut self, seconds: f64) -> Result<f64> {
        let rate = self.format().sample_rate as f64;
        self.at = ((seconds.max(0.) * rate).round() as u64).min(self.length.unwrap_or(u64::MAX));
        let target = self.start.saturating_add(self.at);
        // Pre-roll warms up FIR state and compensates for packet-aligned seeks.
        let before = target.saturating_sub((rate / 20.) as u64);
        let actual = (self.inner.seek(before as f64 / rate)? * rate).round() as u64;
        self.skip = target.saturating_sub(actual);
        self.at = self.at.saturating_add(actual.saturating_sub(target));
        Ok(self.at as f64 / rate)
    }
    fn read(&mut self, out: &mut Vec<i32>) -> Result<usize> {
        let ch = self.format().channels as usize;
        loop {
            out.clear();
            if self.length == Some(self.at) {
                return Ok(0);
            }
            let n = self.inner.read(out)? as u64;
            if n == 0 {
                return Ok(0);
            }
            let skip = n.min(self.skip);
            self.skip -= skip;
            if n == skip {
                continue;
            }
            let take = (n - skip).min(self.length.unwrap_or(u64::MAX).saturating_sub(self.at));
            if skip != 0 {
                out.copy_within(skip as usize * ch..(skip + take) as usize * ch, 0);
            }
            out.truncate(take as usize * ch);
            self.at += take;
            return Ok(take as usize);
        }
    }
}

pub(crate) struct Finished(pub StreamFormat, pub CodecInfo);
impl Decoder for Finished {
    fn format(&self) -> StreamFormat {
        self.0
    }
    fn codec_info(&self) -> CodecInfo {
        self.1.clone()
    }
    fn total_frames(&self) -> Option<u64> {
        Some(0)
    }
    fn read(&mut self, v: &mut Vec<i32>) -> Result<usize> {
        v.clear();
        Ok(0)
    }
    fn seek(&mut self, _: f64) -> Result<f64> {
        Ok(0.)
    }
}
