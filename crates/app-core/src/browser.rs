//! Explorador interactivo de archivos, carpetas y unidades integrado en la TUI de
//! **Terminal Hi-Fi**, permitiendo abrir la aplicación sin argumentos CLI y seleccionar
//! canciones o álbumes completos (con soporte Gapless y encolado en vivo).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use audio_core::is_supported_audio_path;
use crossterm::event::{KeyCode, KeyEvent};

/// Límite de seguridad al expandir carpetas recursivamente para evitar escaneos masivos de disco.
const MAX_COLLECTED_TRACKS: usize = 4_000;

/// Tipo de entrada mostrada en la lista del explorador.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrowserEntryKind {
    /// Entrada `..` para subir un nivel (o ir a la vista de unidades en Windows).
    ParentDir,
    /// Unidad montada (`C:\`, `D:\`, etc. en Windows; `/` en Unix).
    Drive,
    /// Subcarpeta navegable.
    Directory,
    /// Archivo de audio soportado por `audio-core`.
    AudioFile,
}

/// Elemento individual del explorador de música.
#[derive(Clone, Debug)]
pub struct BrowserEntry {
    /// Ruta destino (`None` indica volver a la vista raíz de unidades en Windows).
    pub path: Option<PathBuf>,
    /// Nombre visible del archivo, carpeta o unidad.
    pub name: String,
    /// Insignia informativa a la derecha (ej. `[CARPETA]`, `[DSF · 214.2 MB]`).
    pub badge: String,
    /// Tipo de entrada.
    pub kind: BrowserEntryKind,
}

/// Modo de entrada de texto en línea dentro del explorador.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum BrowserInputMode {
    #[default]
    Normal,
    /// Filtrado en vivo sobre el directorio actual (`/`).
    Filter(String),
    /// Entrada o pegado directo de ruta (`g`).
    GotoPath(String),
}

/// Acción resultante de procesar una tecla dentro del explorador.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BrowserAction {
    None,
    /// Reproducir inmediatamente un único archivo seleccionado (`Enter`).
    PlaySingle(PathBuf),
    /// Reemplazar la cola con un álbum/carpeta y empezar desde `start_idx` (`p` / `Espacio`).
    PlayCollection {
        paths: Vec<PathBuf>,
        start_idx: usize,
        label: String,
    },
    /// Agregar pistas al final de la cola actual sin cortar la reproducción (`e`).
    Enqueue {
        paths: Vec<PathBuf>,
        label: String,
    },
    /// Cerrar el modal del explorador.
    Close,
    /// Salir limpiamente de la aplicación (`q`).
    QuitApp,
}

/// Estado interactivo del explorador de archivos y carpetas.
pub struct FileBrowser {
    is_open: bool,
    current_dir: Option<PathBuf>,
    all_entries: Vec<BrowserEntry>,
    visible_indices: Vec<usize>,
    selected: usize,
    input_mode: BrowserInputMode,
    active_filter: String,
    error_msg: Option<String>,
}

impl FileBrowser {
    /// Crea un explorador apuntando a `initial_hint` (si existe) o a la carpeta de Música/Escritorio.
    pub fn new(open_initially: bool, initial_hint: Option<&Path>) -> Self {
        let start_dir = initial_hint
            .and_then(|p| {
                if p.is_dir() {
                    Some(p.to_path_buf())
                } else if p.is_file() {
                    p.parent().map(Path::to_path_buf)
                } else {
                    None
                }
            })
            .or_else(default_start_dir);

        let mut browser = Self::empty();
        browser.current_dir = start_dir;
        browser.is_open = open_initially;
        browser.refresh();
        browser
    }
    pub(crate) fn empty() -> Self {
        Self {
            is_open: false,
            current_dir: None,
            all_entries: Vec::new(),
            visible_indices: Vec::new(),
            selected: 0,
            input_mode: BrowserInputMode::Normal,
            active_filter: String::new(),
            error_msg: None,
        }
    }

    /// Indica si el modal del explorador está abierto actualmente.
    pub const fn is_open(&self) -> bool {
        self.is_open
    }

    /// Abre el explorador, refrescando el directorio actual.
    pub fn open(&mut self) {
        self.is_open = true;
        self.error_msg = None;
        self.input_mode = BrowserInputMode::Normal;
        self.refresh();
    }

    /// Abre el explorador situado en una carpeta concreta (ej. la de la pista actual).
    pub fn open_at(&mut self, dir: Option<PathBuf>) {
        if let Some(d) = dir
            && d.is_dir()
        {
            self.current_dir = Some(d);
            self.active_filter.clear();
        }
        self.open();
    }

    /// Cierra el modal del explorador.
    pub fn close(&mut self) {
        self.is_open = false;
        self.input_mode = BrowserInputMode::Normal;
        self.error_msg = None;
    }

    /// Directorio actual (`None` representa la lista de unidades del sistema en Windows).
    pub fn current_dir(&self) -> Option<&Path> {
        self.current_dir.as_deref()
    }

    /// Modo de entrada de texto actual (`Normal`, `Filter` o `GotoPath`).
    pub fn input_mode(&self) -> &BrowserInputMode {
        &self.input_mode
    }

    /// Filtro de texto activo actualmente (cadena vacía si no hay filtro).
    pub fn active_filter(&self) -> &str {
        &self.active_filter
    }

    /// Último aviso o error dentro del explorador, si existe.
    pub fn error_msg(&self) -> Option<&str> {
        self.error_msg.as_deref()
    }

    /// Índice seleccionado dentro de la lista visible (`None` si está vacía).
    pub fn selected_index(&self) -> Option<usize> {
        if self.visible_indices.is_empty() {
            None
        } else {
            Some(self.selected.min(self.visible_indices.len() - 1))
        }
    }

    /// Iterador sobre las entradas visibles actuales tras aplicar el filtro.
    pub fn visible_entries(&self) -> Vec<&BrowserEntry> {
        self.visible_indices
            .iter()
            .filter_map(|&idx| self.all_entries.get(idx))
            .collect()
    }

    /// Cuenta de carpetas y archivos de audio visibles en el directorio actual.
    pub fn counts(&self) -> (usize, usize) {
        let mut dirs = 0usize;
        let mut audio = 0usize;
        for &idx in &self.visible_indices {
            if let Some(entry) = self.all_entries.get(idx) {
                match entry.kind {
                    BrowserEntryKind::Directory | BrowserEntryKind::Drive => dirs += 1,
                    BrowserEntryKind::AudioFile => audio += 1,
                    BrowserEntryKind::ParentDir => {}
                }
            }
        }
        (dirs, audio)
    }

    /// Recarga el contenido de `current_dir` desde el sistema de archivos.
    pub fn refresh(&mut self) {
        self.all_entries.clear();
        self.error_msg = None;

        match &self.current_dir {
            None => {
                self.all_entries = list_system_roots();
            }
            Some(dir) => {
                let parent_target = dir.parent().map(Path::to_path_buf);
                #[cfg(windows)]
                let parent_badge = if parent_target.is_some() {
                    "[SUBIR]"
                } else {
                    "[UNIDADES]"
                };
                #[cfg(not(windows))]
                let parent_badge = "[SUBIR]";

                // En Windows siempre mostramos `..` para poder subir incluso hasta la lista de unidades.
                #[cfg(windows)]
                self.all_entries.push(BrowserEntry {
                    path: parent_target,
                    name: String::from(".."),
                    badge: String::from(parent_badge),
                    kind: BrowserEntryKind::ParentDir,
                });
                #[cfg(not(windows))]
                if let Some(parent) = parent_target {
                    self.all_entries.push(BrowserEntry {
                        path: Some(parent),
                        name: String::from(".."),
                        badge: String::from(parent_badge),
                        kind: BrowserEntryKind::ParentDir,
                    });
                }

                match fs::read_dir(dir) {
                    Ok(rd) => {
                        let mut dirs: Vec<BrowserEntry> = Vec::new();
                        let mut files: Vec<BrowserEntry> = Vec::new();

                        for entry in rd.flatten() {
                            let path = entry.path();
                            let name = entry.file_name().to_string_lossy().into_owned();
                            if should_skip_entry(&name) {
                                continue;
                            }

                            let Ok(kind) = entry.file_type() else {
                                continue;
                            };
                            if kind.is_dir() || (kind.is_symlink() && path.is_dir()) {
                                dirs.push(BrowserEntry {
                                    path: Some(path),
                                    name,
                                    badge: String::from("[CARPETA]"),
                                    kind: BrowserEntryKind::Directory,
                                });
                            } else if kind.is_file() && is_supported_audio_path(&path) {
                                let ext = path
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .unwrap_or("AUDIO")
                                    .to_ascii_uppercase();
                                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                                let badge = format!("[{ext} · {}]", fmt_bytes(size));
                                files.push(BrowserEntry {
                                    path: Some(path),
                                    name,
                                    badge,
                                    kind: BrowserEntryKind::AudioFile,
                                });
                            }
                        }

                        dirs.sort_by_cached_key(|a| a.name.to_lowercase());
                        files.sort_by_cached_key(|a| a.name.to_lowercase());

                        self.all_entries.extend(dirs);
                        self.all_entries.extend(files);
                    }
                    Err(err) => {
                        self.error_msg = Some(format!("No se pudo leer la carpeta ({err})"));
                    }
                }
            }
        }

        self.rebuild_visible();
    }

    fn rebuild_visible(&mut self) {
        let needle = self.active_filter.trim().to_lowercase();
        self.visible_indices.clear();
        for (idx, entry) in self.all_entries.iter().enumerate() {
            if needle.is_empty()
                || entry.kind == BrowserEntryKind::ParentDir
                || entry.name.to_lowercase().contains(&needle)
            {
                self.visible_indices.push(idx);
            }
        }
        if self.visible_indices.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.visible_indices.len() {
            self.selected = self.visible_indices.len() - 1;
        }
    }

    fn navigate_to(&mut self, dir: Option<PathBuf>) {
        self.current_dir = dir;
        self.active_filter.clear();
        self.selected = 0;
        self.refresh();
    }

    fn go_up(&mut self) {
        if let Some(dir) = &self.current_dir {
            if let Some(parent) = dir.parent() {
                self.navigate_to(Some(parent.to_path_buf()));
            } else {
                #[cfg(windows)]
                self.navigate_to(None);
            }
        }
    }

    /// Salta a uno de los 5 accesos rápidos (`1`: Música, `2`: Escritorio, `3`: Descargas,
    /// `4`: Carpeta actual, `5`: Unidades del sistema).
    pub fn jump_bookmark(&mut self, slot: u8) {
        match slot {
            1 => {
                if let Some(p) = find_music_dir() {
                    self.navigate_to(Some(p));
                } else {
                    self.error_msg = Some(String::from("No se encontró la carpeta Música"));
                }
            }
            2 => {
                if let Some(p) = find_desktop_dir() {
                    self.navigate_to(Some(p));
                } else {
                    self.error_msg = Some(String::from("No se encontró la carpeta Escritorio"));
                }
            }
            3 => {
                if let Some(p) = find_downloads_dir() {
                    self.navigate_to(Some(p));
                } else {
                    self.error_msg = Some(String::from("No se encontró la carpeta Descargas"));
                }
            }
            4 => {
                if let Ok(cwd) = env::current_dir() {
                    self.navigate_to(Some(cwd));
                }
            }
            5 => {
                #[cfg(windows)]
                self.navigate_to(None);
                #[cfg(not(windows))]
                self.navigate_to(Some(PathBuf::from("/")));
            }
            _ => {}
        }
    }

    fn selected_entry(&self) -> Option<&BrowserEntry> {
        let &idx = self.visible_indices.get(self.selected)?;
        self.all_entries.get(idx)
    }

    /// Procesa un evento de teclado mientras el explorador está abierto.
    pub fn handle_key(&mut self, key: KeyEvent, queue_is_empty: bool) -> BrowserAction {
        self.error_msg = None;

        match &mut self.input_mode {
            BrowserInputMode::Filter(buf) => {
                match key.code {
                    KeyCode::Esc => {
                        self.input_mode = BrowserInputMode::Normal;
                        self.active_filter.clear();
                        self.rebuild_visible();
                    }
                    KeyCode::Enter => {
                        self.active_filter = buf.clone();
                        self.input_mode = BrowserInputMode::Normal;
                        self.rebuild_visible();
                    }
                    KeyCode::Backspace => {
                        buf.pop();
                        self.active_filter = buf.clone();
                        self.rebuild_visible();
                    }
                    KeyCode::Char(c) => {
                        buf.push(c);
                        self.active_filter = buf.clone();
                        self.rebuild_visible();
                    }
                    _ => {}
                }
                return BrowserAction::None;
            }
            BrowserInputMode::GotoPath(buf) => {
                match key.code {
                    KeyCode::Esc => {
                        self.input_mode = BrowserInputMode::Normal;
                    }
                    KeyCode::Backspace => {
                        buf.pop();
                    }
                    KeyCode::Char(c) => {
                        buf.push(c);
                    }
                    KeyCode::Enter => {
                        let cleaned = buf.trim().trim_matches('"').trim_matches('\'').to_string();
                        self.input_mode = BrowserInputMode::Normal;
                        if cleaned.is_empty() {
                            return BrowserAction::None;
                        }
                        let path = PathBuf::from(&cleaned);
                        if path.is_dir() {
                            self.navigate_to(Some(path));
                        } else if path.is_file() && is_supported_audio_path(&path) {
                            return BrowserAction::PlaySingle(path);
                        } else {
                            self.error_msg = Some(format!(
                                "Ruta inexistente o formato no soportado: {cleaned}"
                            ));
                        }
                    }
                    _ => {}
                }
                return BrowserAction::None;
            }
            BrowserInputMode::Normal => {}
        }

        match key.code {
            KeyCode::Up | KeyCode::Char('k') | KeyCode::Char('K') => {
                self.selected = self.selected.saturating_sub(1);
                BrowserAction::None
            }
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Char('J') => {
                if !self.visible_indices.is_empty() {
                    self.selected = (self.selected + 1).min(self.visible_indices.len() - 1);
                }
                BrowserAction::None
            }
            KeyCode::PageUp => {
                self.selected = self.selected.saturating_sub(10);
                BrowserAction::None
            }
            KeyCode::PageDown => {
                if !self.visible_indices.is_empty() {
                    self.selected = (self.selected + 10).min(self.visible_indices.len() - 1);
                }
                BrowserAction::None
            }
            KeyCode::Home => {
                self.selected = 0;
                BrowserAction::None
            }
            KeyCode::End => {
                if !self.visible_indices.is_empty() {
                    self.selected = self.visible_indices.len() - 1;
                }
                BrowserAction::None
            }
            KeyCode::Left | KeyCode::Backspace => {
                self.go_up();
                BrowserAction::None
            }
            KeyCode::Right => {
                if let Some(entry) = self.selected_entry().cloned() {
                    match entry.kind {
                        BrowserEntryKind::ParentDir
                        | BrowserEntryKind::Drive
                        | BrowserEntryKind::Directory => {
                            self.navigate_to(entry.path);
                        }
                        BrowserEntryKind::AudioFile => {}
                    }
                }
                BrowserAction::None
            }
            KeyCode::Enter => {
                if let Some(entry) = self.selected_entry().cloned() {
                    match entry.kind {
                        BrowserEntryKind::ParentDir
                        | BrowserEntryKind::Drive
                        | BrowserEntryKind::Directory => {
                            self.navigate_to(entry.path);
                            BrowserAction::None
                        }
                        BrowserEntryKind::AudioFile => match entry.path {
                            Some(path) => BrowserAction::PlaySingle(path),
                            None => BrowserAction::None,
                        },
                    }
                } else {
                    BrowserAction::None
                }
            }
            KeyCode::Char('p') | KeyCode::Char('P') | KeyCode::Char(' ') => {
                self.action_play_folder_or_album()
            }
            KeyCode::Char('e') | KeyCode::Char('E') => self.action_enqueue_selected(),
            KeyCode::Char('1') => {
                self.jump_bookmark(1);
                BrowserAction::None
            }
            KeyCode::Char('2') => {
                self.jump_bookmark(2);
                BrowserAction::None
            }
            KeyCode::Char('3') => {
                self.jump_bookmark(3);
                BrowserAction::None
            }
            KeyCode::Char('4') => {
                self.jump_bookmark(4);
                BrowserAction::None
            }
            KeyCode::Char('5') => {
                self.jump_bookmark(5);
                BrowserAction::None
            }
            KeyCode::Char('/') => {
                self.input_mode = BrowserInputMode::Filter(self.active_filter.clone());
                BrowserAction::None
            }
            KeyCode::Char('g') | KeyCode::Char('G') => {
                self.input_mode = BrowserInputMode::GotoPath(String::new());
                BrowserAction::None
            }
            KeyCode::Esc => {
                if !self.active_filter.is_empty() {
                    self.active_filter.clear();
                    self.rebuild_visible();
                    BrowserAction::None
                } else if !queue_is_empty {
                    BrowserAction::Close
                } else {
                    self.error_msg = Some(String::from(
                        "Cola vacía: elige un archivo [Enter], una carpeta [p] o pulsa [q] para salir",
                    ));
                    BrowserAction::None
                }
            }
            KeyCode::Char('o') | KeyCode::Char('O') | KeyCode::Tab => {
                if !queue_is_empty {
                    BrowserAction::Close
                } else {
                    BrowserAction::None
                }
            }
            KeyCode::Char('q') | KeyCode::Char('Q') => BrowserAction::QuitApp,
            _ => BrowserAction::None,
        }
    }

    fn action_play_folder_or_album(&mut self) -> BrowserAction {
        let selected = self.selected_entry().cloned();
        match selected {
            Some(entry)
                if matches!(
                    entry.kind,
                    BrowserEntryKind::Directory | BrowserEntryKind::Drive
                ) =>
            {
                let Some(dir) = entry.path else {
                    return BrowserAction::None;
                };
                let mut paths = Vec::new();
                collect_audio_files(&dir, &mut paths);
                if paths.is_empty() {
                    self.error_msg = Some(format!(
                        "La carpeta '{}' no contiene archivos de audio soportados",
                        entry.name
                    ));
                    BrowserAction::None
                } else {
                    BrowserAction::PlayCollection {
                        paths,
                        start_idx: 0,
                        label: entry.name,
                    }
                }
            }
            Some(entry) if entry.kind == BrowserEntryKind::AudioFile => {
                let Some(cur_dir) = self.current_dir.clone() else {
                    return BrowserAction::None;
                };
                let mut paths = Vec::new();
                collect_audio_files(&cur_dir, &mut paths);
                if paths.is_empty() {
                    return BrowserAction::None;
                }
                let start_idx = entry
                    .path
                    .as_ref()
                    .and_then(|sel| paths.iter().position(|p| p == sel))
                    .unwrap_or(0);
                let label = cur_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Álbum")
                    .to_string();
                BrowserAction::PlayCollection {
                    paths,
                    start_idx,
                    label,
                }
            }
            _ => {
                let Some(cur_dir) = self.current_dir.clone() else {
                    return BrowserAction::None;
                };
                let mut paths = Vec::new();
                collect_audio_files(&cur_dir, &mut paths);
                if paths.is_empty() {
                    self.error_msg = Some(String::from(
                        "La carpeta actual no contiene archivos de audio soportados",
                    ));
                    BrowserAction::None
                } else {
                    let label = cur_dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Carpeta")
                        .to_string();
                    BrowserAction::PlayCollection {
                        paths,
                        start_idx: 0,
                        label,
                    }
                }
            }
        }
    }

    fn action_enqueue_selected(&mut self) -> BrowserAction {
        let Some(entry) = self.selected_entry().cloned() else {
            return BrowserAction::None;
        };
        let Some(path) = entry.path else {
            return BrowserAction::None;
        };
        match entry.kind {
            BrowserEntryKind::AudioFile => BrowserAction::Enqueue {
                paths: vec![path],
                label: entry.name,
            },
            BrowserEntryKind::Directory | BrowserEntryKind::Drive => {
                let mut paths = Vec::new();
                collect_audio_files(&path, &mut paths);
                if paths.is_empty() {
                    self.error_msg = Some(format!(
                        "La carpeta '{}' no contiene archivos de audio soportados",
                        entry.name
                    ));
                    BrowserAction::None
                } else {
                    BrowserAction::Enqueue {
                        paths,
                        label: entry.name,
                    }
                }
            }
            BrowserEntryKind::ParentDir => BrowserAction::None,
        }
    }
}

/// Expande un archivo o carpeta recursivamente en archivos de audio soportados y ordenados.
pub fn collect_audio_files(path: &Path, out: &mut Vec<PathBuf>) {
    if out.len() >= MAX_COLLECTED_TRACKS {
        return;
    }
    if path.is_file() {
        if is_supported_audio_path(path) {
            out.push(path.to_path_buf());
        }
    } else if path.is_dir() {
        let mut entries = Vec::new();
        walk_dir_recursive(path, &mut entries);
        entries.sort();
        let remaining = MAX_COLLECTED_TRACKS.saturating_sub(out.len());
        out.extend(entries.into_iter().take(remaining));
    }
}

fn walk_dir_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    if out.len() >= MAX_COLLECTED_TRACKS {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| !t.is_symlink()))
        .map(|e| e.path())
        .collect();
    paths.sort();
    for p in paths {
        if out.len() >= MAX_COLLECTED_TRACKS {
            break;
        }
        if p.is_dir() {
            if let Some(name) = p.file_name().and_then(|n| n.to_str())
                && should_skip_entry(name)
            {
                continue;
            }
            walk_dir_recursive(&p, out);
        } else if p.is_file() && is_supported_audio_path(&p) {
            out.push(p);
        }
    }
}

fn should_skip_entry(name: &str) -> bool {
    name.starts_with('.')
        || name.eq_ignore_ascii_case("$RECYCLE.BIN")
        || name.eq_ignore_ascii_case("System Volume Information")
}

fn default_start_dir() -> Option<PathBuf> {
    find_music_dir()
        .or_else(find_desktop_dir)
        .or_else(|| env::current_dir().ok())
}

fn user_home_dir() -> Option<PathBuf> {
    env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)
}

fn onedrive_dir() -> Option<PathBuf> {
    env::var_os("OneDrive")
        .or_else(|| env::var_os("OneDriveConsumer"))
        .map(PathBuf::from)
        .or_else(|| {
            let candidate = user_home_dir()?.join("OneDrive");
            candidate.is_dir().then_some(candidate)
        })
}

fn find_first_existing(candidates: &[Option<PathBuf>]) -> Option<PathBuf> {
    candidates.iter().flatten().find(|p| p.is_dir()).cloned()
}

fn find_music_dir() -> Option<PathBuf> {
    let home = user_home_dir();
    let od = onedrive_dir();
    find_first_existing(&[
        home.as_ref().map(|h| h.join("Music")),
        home.as_ref().map(|h| h.join("Música")),
        od.as_ref().map(|o| o.join("Música")),
        od.as_ref().map(|o| o.join("Music")),
    ])
}

fn find_desktop_dir() -> Option<PathBuf> {
    let home = user_home_dir();
    let od = onedrive_dir();
    find_first_existing(&[
        od.as_ref().map(|o| o.join("Escritorio")),
        od.as_ref().map(|o| o.join("Desktop")),
        home.as_ref().map(|h| h.join("Desktop")),
        home.as_ref().map(|h| h.join("Escritorio")),
    ])
}

fn find_downloads_dir() -> Option<PathBuf> {
    let home = user_home_dir();
    find_first_existing(&[
        home.as_ref().map(|h| h.join("Downloads")),
        home.as_ref().map(|h| h.join("Descargas")),
    ])
}

fn list_system_roots() -> Vec<BrowserEntry> {
    #[cfg(windows)]
    {
        let mut drives = Vec::new();
        // Enumerate the drive mask without touching sleeping or offline shares.
        // SAFETY: GetLogicalDrives takes no pointers.
        let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
        for letter in b'A'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            let p = PathBuf::from(&root);
            if mask & (1 << (letter - b'A')) != 0 {
                drives.push(BrowserEntry {
                    path: Some(p),
                    name: root,
                    badge: String::from("[UNIDAD]"),
                    kind: BrowserEntryKind::Drive,
                });
            }
        }
        drives
    }
    #[cfg(not(windows))]
    {
        vec![BrowserEntry {
            path: Some(PathBuf::from("/")),
            name: String::from("/"),
            badge: String::from("[RAÍZ]"),
            kind: BrowserEntryKind::Drive,
        }]
    }
}

fn fmt_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::KeyModifiers;

    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn browser_navigates_filters_and_plays_folder_ignoring_non_audio() {
        let root = std::env::temp_dir().join(format!("thfi_browser_test_{}", std::process::id()));
        let album = root.join("Album_HiRes");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&album).unwrap();
        fs::write(album.join("01_intro.flac"), b"fLaC0000").unwrap();
        fs::write(album.join("02_master.dsf"), b"DSD 0000").unwrap();
        fs::write(album.join("readme.txt"), b"ignorar").unwrap();

        let mut browser = FileBrowser::new(true, Some(&root));
        assert!(browser.is_open());

        // Buscar `Album_HiRes` y entrar con Enter.
        let album_idx = browser
            .visible_entries()
            .iter()
            .position(|e| e.name == "Album_HiRes")
            .expect("debe listar Album_HiRes");
        browser.selected = album_idx;
        assert_eq!(
            browser.handle_key(key(KeyCode::Enter), true),
            BrowserAction::None
        );

        // Dentro de Album_HiRes deben verse solo `..`, `01_intro.flac` y `02_master.dsf`.
        let names: Vec<String> = browser
            .visible_entries()
            .into_iter()
            .map(|e| e.name.clone())
            .collect();
        assert!(names.contains(&String::from("01_intro.flac")));
        assert!(names.contains(&String::from("02_master.dsf")));
        assert!(!names.contains(&String::from("readme.txt")));

        // Filtrar en vivo por "dsf" con `/`.
        browser.handle_key(key(KeyCode::Char('/')), true);
        for c in "dsf".chars() {
            browser.handle_key(key(KeyCode::Char(c)), true);
        }
        browser.handle_key(key(KeyCode::Enter), true);
        let filtered: Vec<String> = browser
            .visible_entries()
            .into_iter()
            .map(|e| e.name.clone())
            .collect();
        assert!(filtered.contains(&String::from("02_master.dsf")));
        assert!(!filtered.contains(&String::from("01_intro.flac")));

        // Seleccionar `02_master.dsf` y pulsar `p` -> PlayCollection empezando en índice 1.
        let dsf_idx = filtered.iter().position(|n| n == "02_master.dsf").unwrap();
        browser.selected = dsf_idx;
        match browser.handle_key(key(KeyCode::Char('p')), true) {
            BrowserAction::PlayCollection {
                paths, start_idx, ..
            } => {
                assert_eq!(paths.len(), 2);
                assert_eq!(start_idx, 1);
            }
            other => panic!("acción esperada PlayCollection, obtenida {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }
}
