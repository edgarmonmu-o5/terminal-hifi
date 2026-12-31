use crate::*;
pub fn read(path: &Path) -> Result<String> {
    if path.metadata()?.len() > 16 * 1024 * 1024 {
        return Err("Archivo de texto demasiado grande".into());
    }
    let data = fs::read(path)?;
    Ok(match String::from_utf8(data) {
        Ok(s) => s.trim_start_matches('\u{feff}').to_owned(),
        Err(e) => encoding_rs::WINDOWS_1252
            .decode(e.as_bytes())
            .0
            .into_owned(),
    })
}
fn time75(v: &str) -> Option<u64> {
    let mut t = v.split(':').map(|v| v.parse::<u64>().ok());
    let (m, s, f) = (t.next()??, t.next()??, t.next()??);
    (s < 60 && f < 75 && t.next().is_none() && m < 1_000_000).then(|| (60 * m + s) * 75 + f)
}
pub fn cue(path: &Path) -> Result<Vec<Source>> {
    let mut album = None;
    let mut artist = None;
    let mut file = PathBuf::new();
    let mut out: Vec<Source> = Vec::new();
    let mut track = None;
    for line in read(path)?.lines() {
        let Some((cmd, rest)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let rest = rest.trim();
        let val = rest.trim_matches('"').to_owned();
        match cmd.to_ascii_uppercase().as_str() {
            "FILE" => {
                let name = rest
                    .rsplit_once(char::is_whitespace)
                    .ok_or("FILE inválido")?
                    .0
                    .trim()
                    .trim_matches('"');
                file = path
                    .parent()
                    .unwrap_or(Path::new("."))
                    .join(name.replace('\\', "/"));
                track = None;
            }
            "TRACK" => {
                if !rest.to_uppercase().ends_with("AUDIO") {
                    return Err("CUE de datos".into());
                }
                track = Some(Source {
                    path: file.clone(),
                    number: Some(rest.split_whitespace().next().ok_or("TRACK")?.parse()?),
                    artist: artist.clone(),
                    album: album.clone(),
                    ..Default::default()
                });
            }
            "TITLE" => {
                if let Some(t) = &mut track {
                    t.title = Some(val)
                } else {
                    album = Some(val)
                }
            }
            "PERFORMER" => {
                if let Some(t) = &mut track {
                    t.artist = Some(val)
                } else {
                    artist = Some(val)
                }
            }
            "INDEX" => {
                let mut parts = rest.split_whitespace();
                if parts.next() != Some("01") {
                    continue;
                }
                let mut s = track.take().ok_or("Falta TRACK")?;
                if s.path.as_os_str().is_empty() {
                    return Err("Falta FILE".into());
                }
                s.start75 = parts.next().and_then(time75).ok_or("Tiempo CUE inválido")?;
                if let Some(prev) = out.last_mut().filter(|prev| prev.path == s.path) {
                    if prev.start75 >= s.start75 {
                        return Err("Índices CUE desordenados".into());
                    }
                    prev.end75 = Some(s.start75);
                }
                out.push(s);
            }
            _ => {}
        }
    }
    if out.is_empty() {
        return Err("Sin pistas CUE".into());
    }
    Ok(out)
}
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Lyrics {
    pub lines: Vec<(u64, String)>,
    pub plain: String,
}
impl Lyrics {
    pub fn parse(text: &str) -> Self {
        let mut lines = Vec::new();
        let mut offset = 0i64;
        for line in text.lines() {
            let mut rest = line.trim();
            let mut times = vec![];
            while let Some((tag, tail)) = rest.strip_prefix('[').and_then(|v| v.split_once(']')) {
                rest = tail;
                if let Some((m, s)) = tag.split_once(':') {
                    if m.eq_ignore_ascii_case("offset") {
                        offset = s.trim().parse().unwrap_or(0);
                    } else if let (Ok(m), Ok(s)) = (m.parse::<u32>(), s.parse::<f64>())
                        && (0.0..60.0).contains(&s)
                    {
                        times.push(u64::from(m) * 60000 + (s * 1000.).round() as u64)
                    }
                }
            }
            for t in times {
                lines.push((t, rest.trim().to_string()))
            }
        }
        for (t, _) in &mut lines {
            *t = t.saturating_add_signed(offset.saturating_neg());
        }
        lines.sort_by_key(|l| l.0);
        Self {
            lines,
            plain: text.into(),
        }
    }
    pub fn active_index(&self, ms: u64) -> Option<usize> {
        self.lines.partition_point(|(t, _)| *t <= ms).checked_sub(1)
    }
    pub fn active_line(&self, ms: u64) -> Option<&str> {
        self.active_index(ms).map(|i| self.lines[i].1.as_str())
    }
    pub fn load(path: &Path) -> Self {
        use lofty::prelude::{ItemKey, TaggedFileExt};
        for ext in ["lrc", "LRC"] {
            if let Ok(s) = read(&path.with_extension(ext)) {
                return Self::parse(&s);
            }
        }
        if let Ok(f) = lofty::read_from_path(path) {
            for t in f.tags() {
                for k in [ItemKey::Lyrics, ItemKey::UnsyncLyrics] {
                    if let Some(s) = t.get_string(k) {
                        return Self::parse(s);
                    }
                }
            }
        }
        Self::default()
    }
}
pub fn playlist(path: &Path) -> Result<Vec<Source>> {
    let mut out = Vec::new();
    let mut times = None;
    for line in read(path)?.lines().map(str::trim) {
        if let Some(v) = line.strip_prefix("#THFI-CUE:") {
            times = Some(serde_json::from_str::<Source>(v)?);
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.contains("://") {
            return Err("Solo se admiten rutas locales".into());
        }
        let file = path
            .parent()
            .unwrap_or(Path::new("."))
            .join(line.replace('\\', "/"));
        let mut s = times.take().unwrap_or_default();
        s.path = file.canonicalize().unwrap_or(file);
        s.entry = 0;
        if s.start75 > 4_500_000_000 || s.end75.is_some_and(|v| v <= s.start75 || v > 4_500_000_000)
        {
            return Err("Intervalo de pista inválido".into());
        }
        out.push(s)
    }
    Ok(out)
}
