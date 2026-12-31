//! Optional local decoders. Never invoke a command shell or allow network protocols.
use super::*;
use std::{
    io::Read,
    path::PathBuf,
    process::{Child, Command, Stdio},
};
fn tool(name: &str) -> Command {
    let mut cmd = Command::new(name);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    cmd
}
fn probe(name: &str, args: &[&str], path: &Path) -> Result<String> {
    let out = tool(name)
        .args(args)
        .arg(path)
        .output()
        .map_err(|e| AudioError::Decode(format!("{name}: {e}")))?;
    if !out.status.success() {
        return Err(AudioError::Decode(format!("{name}: formato no reconocido")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
pub struct External {
    path: PathBuf,
    child: Option<Child>,
    fmt: StreamFormat,
    codec: CodecInfo,
    total: Option<u64>,
    buf: Vec<u8>,
    packed24: bool,
}
impl External {
    pub fn open(path: &Path, ext: &str) -> Result<Self> {
        let path = path.canonicalize()?;
        let wv = if ext == "wv" {
            probe("wvunpack", &["-f"], &path).unwrap_or_default()
        } else {
            String::new()
        };
        let fields: Vec<_> = wv.trim().split(';').collect();
        let packed24 = fields.get(1) == Some(&"1");
        let (name, rate, channels, total, bits, dsd) = if packed24 {
            let rate = fields
                .first()
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or_default();
            (
                "WavPack DSD",
                rate / 8,
                fields
                    .get(3)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_default(),
                fields
                    .get(5)
                    .and_then(|s| s.parse::<u64>().ok())
                    .map(|n| n / 8),
                24,
                Some(rate),
            )
        } else {
            let info = probe(
                "ffprobe",
                &[
                    "-v",
                    "error",
                    "-protocol_whitelist",
                    "file",
                    "-select_streams",
                    "a:0",
                    "-show_entries",
                    "stream=codec_name,sample_rate,channels,duration,bits_per_raw_sample",
                    "-of",
                    "default=nw=1",
                ],
                &path,
            )?;
            let get = |key: &str| info.lines().find_map(|l| l.strip_prefix(key)).unwrap_or("");
            let rate = get("sample_rate=").parse::<u32>().unwrap_or(0);
            let channels = get("channels=").parse::<u16>().unwrap_or(0);
            let total = get("duration=")
                .parse::<f64>()
                .ok()
                .map(|d| (d * rate as f64).round() as u64);
            let (name, dsd) = match get("codec_name=") {
                "dst" => ("DST", Some(rate.saturating_mul(8))),
                "opus" => ("Opus", None),
                "wavpack" => ("WavPack", None),
                _ => return Err(AudioError::Unsupported("Códec externo no admitido")),
            };
            (
                name,
                rate,
                channels,
                total,
                get("bits_per_raw_sample=")
                    .parse::<u16>()
                    .unwrap_or(32)
                    .clamp(1, 32),
                dsd,
            )
        };
        if !(1..=8).contains(&channels) || !(8000..=1536000).contains(&rate) {
            return Err(AudioError::Unsupported("Frecuencia o canales inválidos"));
        }
        let fmt = StreamFormat {
            sample_rate: rate,
            channels,
            bits_per_sample: bits,
            is_float: name == "Opus" || dsd.is_some(),
            is_dop: false,
        };
        let codec = CodecInfo {
            codec_name: name.into(),
            container_name: ext.to_uppercase(),
            gapless_support: GaplessSupport::TrueGapless,
            is_dop: false,
            dsd_native_rate: dsd,
            dsd_to_pcm_active: dsd.is_some(),
        };
        let mut d = Self {
            path,
            child: None,
            fmt,
            codec,
            total,
            buf: vec![0; 4096 * channels as usize * if packed24 { 3 } else { 4 }],
            packed24,
        };
        d.start(0.)?;
        Ok(d)
    }
    fn close(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
    fn start(&mut self, seconds: f64) -> Result<()> {
        self.close();
        let mut cmd = if self.packed24 {
            let mut c = tool("wvunpack");
            c.args(["-q", "--raw-pcm", "-o", "-"]).arg(&self.path);
            c
        } else {
            let mut c = tool("ffmpeg");
            c.args([
                "-nostdin",
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-i",
            ])
            .arg(&self.path)
            .arg("-ss")
            .arg(format!("{seconds:.9}"))
            .args(["-map", "0:a:0", "-f", "s32le", "pipe:1"]);
            c
        };
        self.child = Some(cmd.stdout(Stdio::piped()).spawn()?);
        Ok(())
    }
}
impl Drop for External {
    fn drop(&mut self) {
        self.close();
    }
}
impl Decoder for External {
    fn format(&self) -> StreamFormat {
        self.fmt
    }
    fn codec_info(&self) -> CodecInfo {
        self.codec.clone()
    }
    fn total_frames(&self) -> Option<u64> {
        self.total
    }
    fn seek(&mut self, t: f64) -> Result<f64> {
        self.start(t)?;
        Ok(if self.packed24 { 0. } else { t })
    }
    fn read(&mut self, out: &mut Vec<i32>) -> Result<usize> {
        out.clear();
        let Some(child) = self.child.as_mut() else {
            return Ok(0);
        };
        let width = if self.packed24 { 3 } else { 4 };
        let stride = width * self.fmt.channels as usize;
        let pipe = child.stdout.as_mut().unwrap();
        let mut n = 0;
        while n < self.buf.len() {
            let count = pipe.read(&mut self.buf[n..])?;
            if count == 0 {
                if !child.wait()?.success() {
                    return Err(AudioError::Decode("Falló la decodificación externa".into()));
                }
                self.child = None;
                break;
            }
            n += count;
        }
        if n % stride != 0 {
            return Err(AudioError::Decode("Trama incompleta".into()));
        }
        for b in self.buf[..n].chunks_exact(width) {
            out.push(i32::from_le_bytes(if self.packed24 {
                [0, b[0], b[1], b[2]]
            } else {
                [b[0], b[1], b[2], b[3]]
            }));
        }
        Ok(n / stride)
    }
}
