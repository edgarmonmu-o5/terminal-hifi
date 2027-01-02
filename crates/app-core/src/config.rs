use audio_core::{PlaybackOptions, ReplayGainMode, equalizer::Settings};
use music_library::Result;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, env, fs, path::PathBuf};
#[derive(Default, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shuffle {
    #[default]
    Off,
    Track,
    Album,
}
#[derive(Default, Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    #[default]
    Off,
    One,
    All,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub device: Option<String>,
    pub impulse: Option<PathBuf>,
    pub bit_perfect: bool,
    pub winui_bit_perfect: Option<bool>,
    pub volume: f32,
    pub muted: bool,
    pub replaygain: String,
    pub rg_preamp: f32,
    pub protect: bool,
    pub roots: Vec<PathBuf>,
    pub shuffle: Shuffle,
    pub repeat: Repeat,
    pub seed: u64,
    pub session: String,
    pub lastfm: bool,
    pub listenbrainz: bool,
    pub discord: bool,
    pub theme: String,
    pub material: String,
    pub transparency: f32,
    pub eq: Settings,
    pub presets: BTreeMap<String, Settings>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            device: None,
            impulse: None,
            bit_perfect: true,
            winui_bit_perfect: None,
            volume: 1.,
            muted: false,
            replaygain: "off".into(),
            rg_preamp: 0.,
            protect: true,
            roots: vec![],
            shuffle: Shuffle::Off,
            repeat: Repeat::Off,
            seed: 13579,
            session: "last".into(),
            lastfm: false,
            listenbrainz: false,
            discord: false,
            theme: "dark".into(),
            material: "mica".into(),
            transparency: 0.65,
            eq: Settings::default(),
            presets: BTreeMap::new(),
        }
    }
}
pub fn directory(data: bool) -> PathBuf {
    if let Some(p) = env::var_os("THFI_HOME") {
        return p.into();
    }
    let name = if cfg!(windows) {
        if data { "LOCALAPPDATA" } else { "APPDATA" }
    } else if data {
        "XDG_DATA_HOME"
    } else {
        "XDG_CONFIG_HOME"
    };
    let base = env::var_os(name).map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(env::var_os("HOME").unwrap_or_else(|| ".".into())).join(if data {
            ".local/share"
        } else {
            ".config"
        })
    });
    base.join(if cfg!(windows) {
        "TerminalHiFi"
    } else {
        "terminal-hifi"
    })
}
pub fn database() -> Result<music_library::Library> {
    let dir = directory(true);
    fs::create_dir_all(&dir)?;
    music_library::Library::open(&dir.join("library.sqlite3"))
}
impl Config {
    pub fn read() -> Result<Self> {
        let p = directory(false).join("config.toml");
        if !p.try_exists()? {
            return Ok(Self::default());
        }
        let c: Self = toml::from_str(&fs::read_to_string(p)?)?;
        if !c.eq.valid()
            || c.presets.values().any(|s| !s.valid())
            || !(0.0..=1.).contains(&c.volume)
            || !(-15.0..=15.).contains(&c.rg_preamp)
        {
            return Err("Volumen o preamp inválido".into());
        }
        Ok(c)
    }
    pub fn save(&self) -> Result<()> {
        let dir = directory(false);
        fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!(".config-{}.tmp", std::process::id()));
        let data = toml::to_string_pretty(self)?;
        if fs::read_to_string(dir.join("config.toml")).is_ok_and(|saved| saved == data) {
            return Ok(());
        }
        fs::write(&tmp, data)?;
        fs::rename(tmp, dir.join("config.toml"))?;
        Ok(())
    }
    pub fn options(&self) -> PlaybackOptions {
        PlaybackOptions {
            device: self.device.clone(),
            impulse: self.impulse.clone(),
            bit_perfect: self.bit_perfect,
            allow_resample_fallback: !self.bit_perfect,
            software_volume: self.volume,
            muted: self.muted,
            prevent_clipping: self.protect,
            preamp_db: self.rg_preamp,
            replay_gain_mode: match self.replaygain.as_str() {
                "track" => ReplayGainMode::Track,
                "album" => ReplayGainMode::Album,
                _ => ReplayGainMode::Off,
            },
            equalizer: self.eq,
            ..Default::default()
        }
    }
    pub fn capture(&mut self, o: &PlaybackOptions) {
        self.device = o.device.clone();
        self.impulse = o.impulse.clone();
        if o.system_output {
            self.winui_bit_perfect = Some(o.bit_perfect);
        } else {
            self.bit_perfect = o.bit_perfect;
        }
        self.volume = o.software_volume;
        self.muted = o.muted;
        self.protect = o.prevent_clipping;
        self.rg_preamp = o.preamp_db;
        self.eq = o.equalizer;
        self.replaygain = format!("{:?}", o.replay_gain_mode).to_lowercase();
    }
}
