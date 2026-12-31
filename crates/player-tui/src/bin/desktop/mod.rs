//! Ventana Win32. Toda la reproducción se delega al mismo App que usa la terminal.
mod paint;

use audio_core::Player;
use player_tui::{app::App, browser::collect_audio_files};
use std::{
    cell::RefCell,
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::Dialogs::*,
            Input::KeyboardAndMouse::{ReleaseCapture, SetCapture},
            Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Library,
    Pick(usize),
    Open,
    Append,
    Previous,
    Play,
    Next,
    Mute,
    Seek,
    Volume,
    Mode,
    Gain,
    Analyze,
    Track(usize),
    Eq,
    EqToggle,
    EqReset,
    Band(usize),
}

struct Window {
    app: App,
    first: usize,
    rows: usize,
    buttons: Vec<(RECT, Action)>,
    hover: Option<Action>,
    drag: Option<(usize, RECT)>,
    cover: Option<Vec<u32>>,
}
thread_local! {
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
}

// Un diálogo nativo puede bombear mensajes reentrantes. Nunca conservar un
// préstamo mutable al abrirlo. Ignorar ticks reentrantes durante operaciones COM.
fn with_window(f: impl FnOnce(&mut Window)) {
    WINDOW.with(|w| {
        if let Ok(mut cell) = w.try_borrow_mut()
            && let Some(ui) = cell.as_mut()
        {
            f(ui);
        }
    });
}
impl Window {
    fn import(&mut self, paths: Vec<PathBuf>, append: bool) {
        let mut files = Vec::new();
        for path in paths {
            collect_audio_files(&path, &mut files);
        }
        if append {
            self.app.enqueue_paths(files, "Archivos");
        } else {
            self.first = 0;
            self.app.replace_queue_and_play(files, 0);
        }
        self.cover = None;
    }
    fn follow(&mut self) {
        let i = self.app.current_idx;
        if i < self.first || i >= self.first + self.rows {
            self.first = i.saturating_sub(1);
        }
        self.cover = None;
    }
    fn tick(&mut self) {
        let prev = self.app.current_idx;
        self.app.tick();
        if prev != self.app.current_idx {
            self.follow();
        }
        if self.cover.is_none()
            && let Some(img) = self.app.cover.image()
        {
            self.cover = Some(
                img.pixels()
                    .map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]]))
                    .collect(),
            );
        }
    }
    fn hit(&self, x: i32, y: i32) -> Option<(Action, f64)> {
        self.buttons
            .iter()
            .find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
            .map(|(r, a)| {
                (
                    *a,
                    f64::from(x - r.left) / f64::from((r.right - r.left - 1).max(1)),
                )
            })
    }
    fn act(&mut self, action: Action, fraction: f64) {
        let prev = self.app.current_idx;
        let a = &mut self.app;
        match action {
            Action::Library => {
                if a.library.open {
                    a.library.open = false;
                } else {
                    a.open_library()
                }
            }
            Action::Pick(i) => {
                a.library.selected = i;
                a.submit();
            }
            Action::Eq => a.eq_open = !a.eq_open,
            Action::EqToggle => a.toggle_eq(),
            Action::EqReset => a.reset_eq(),
            Action::Play => a.toggle_pause(),
            Action::Next => a.next_track(),
            Action::Previous => a.prev_track(),
            Action::Mute => a.toggle_mute(),
            Action::Mode => a.toggle_bit_perfect(),
            Action::Gain => a.cycle_replay_gain(),
            Action::Analyze => a.analyze_current_replaygain(),
            Action::Track(i) => a.start_track(i),
            Action::Seek => {
                if let Some(p) = &a.playback
                    && let Some(d) = p.duration_secs()
                {
                    p.seek_secs(d * fraction);
                }
            }
            Action::Volume => {
                if let Some(p) = &a.playback {
                    a.adjust_volume(fraction as f32 - p.volume());
                }
            }
            _ => {}
        }
        if a.current_idx != prev {
            self.follow();
        }
    }
}

pub fn report(message: &str) {
    let msg: Vec<_> = message.encode_utf16().chain([0]).collect();
    // SAFETY: ambas cadenas están terminadas en cero y viven durante la llamada.
    unsafe {
        MessageBoxW(null_mut(), msg.as_ptr(), w!("Terminal Hi-Fi"), MB_ICONERROR);
    }
}
pub fn run() -> Result<(), String> {
    let player = Player::with_default_backend().map_err(|e| e.to_string())?;
    let paths: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let restore = paths.is_empty();
    let cfg = player_tui::config::Config::read().map_err(|e| e.to_string())?;
    let mut app = App::new(player, cfg.options(), paths);
    app.attach(cfg, restore).map_err(|e| e.to_string())?;
    if !app.queue.is_empty() {
        app.start_track(app.current_idx);
    } else {
        app.status_message = "Abre archivos o arrastra una carpeta a la ventana".into();
    }
    WINDOW.with(|w| {
        *w.borrow_mut() = Some(Window {
            app,
            first: 0,
            rows: 1,
            buttons: Vec::new(),
            hover: None,
            drag: None,
            cover: None,
        })
    });
    // SAFETY: ventana y bucle de mensajes tienen un único propietario (el hilo de la interfaz).
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = w!("TerminalHiFiDesktop");
        let wc = WNDCLASSW {
            hInstance: instance,
            lpszClassName: class,
            lpfnWndProc: Some(window_proc),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let hwnd = CreateWindowExW(
            0,
            class,
            w!("Terminal Hi-Fi"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1040,
            690,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        DragAcceptFiles(hwnd, 1);
        with_window(|ui| ui.app.attach_system(Some(hwnd)));
        if SetTimer(hwnd, 1, 33, None) == 0 {
            return Err("No se pudo iniciar la actualización de pantalla".into());
        }
        let mut msg = MSG::default();
        loop {
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                -1 => return Err(std::io::Error::last_os_error().to_string()),
                0 => break,
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
    Ok(())
}
fn browse(hwnd: HWND, append: bool) {
    let mut data = vec![0u16; 65536];
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: w!(
            "Audio\0*.flac;*.wav;*.wave;*.mp3;*.m4a;*.mp4;*.alac;*.aac;*.ogg;*.oga;*.aif;*.aiff;*.dsf;*.dff;*.opus;*.wv\0Todos\0*.*\0"
        ),
        lpstrFile: data.as_mut_ptr(),
        nMaxFile: data.len() as u32,
        Flags: OFN_EXPLORER | OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: el búfer UTF-16 es válido y se pasa su tamaño en caracteres.
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return;
    }
    let mut parts = data
        .split(|&v| v == 0)
        .take_while(|s| !s.is_empty())
        .map(|s| PathBuf::from(OsString::from_wide(s)));
    if let Some(base) = parts.next() {
        let mut files: Vec<_> = parts.map(|name| base.join(name)).collect();
        if files.is_empty() {
            files.push(base);
        }
        with_window(|ui| ui.import(files, append));
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: los parámetros tipados por mensaje los suministra Windows; ningún
    // puntero recibido se guarda después de procesar el mensaje correspondiente.
    unsafe {
        match msg {
            WM_GETMINMAXINFO => {
                let info = &mut *(lp as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT { x: 880, y: 620 };
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r = RECT::default();
                GetClientRect(hwnd, &mut r);
                if r.right > 0 && r.bottom > 0 {
                    with_window(|ui| paint::draw(ui, dc, r.right, r.bottom));
                }
                EndPaint(hwnd, &ps);
            }
            WM_TIMER => {
                if IsIconic(hwnd) == 0 {
                    InvalidateRect(hwnd, null(), 0);
                }
                with_window(|ui| ui.tick());
            }
            WM_CAPTURECHANGED => with_window(|ui| ui.drag = None),
            WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
                let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
                let mut open = None;
                with_window(|ui| {
                    let hit = ui.hit(x, y);
                    if msg == WM_LBUTTONDOWN
                        && let Some((Action::Band(i), _)) = hit
                        && let Some((r, _)) = ui.buttons.iter().find(|(_, a)| *a == Action::Band(i))
                    {
                        ui.drag = Some((i, *r));
                        SetCapture(hwnd);
                    }
                    if let Some((i, r)) = ui.drag {
                        let pct = (y - r.top) as f64 / (r.bottom - r.top - 1).max(1) as f64;
                        ui.app
                            .set_band(i, (24. - 48. * pct.clamp(0., 1.)).round() / 2.);
                        if msg == WM_LBUTTONUP {
                            ui.drag = None;
                            ReleaseCapture();
                        }
                        InvalidateRect(hwnd, null(), 0);
                        return;
                    }
                    ui.hover = hit.map(|v| v.0);
                    if hit.is_some() {
                        SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                    }
                    if msg == WM_LBUTTONUP
                        && let Some((action, f)) = hit
                    {
                        if action == Action::Open || action == Action::Append {
                            open = Some(action == Action::Append);
                        } else {
                            ui.act(action, f);
                        }
                    }
                });
                if let Some(append) = open {
                    browse(hwnd, append);
                }
            }
            WM_MOUSEWHEEL => with_window(|ui| {
                if ui.app.library.open {
                    ui.app
                        .library
                        .move_by(if (wp >> 16) as i16 > 0 { -3 } else { 3 });
                    return;
                }
                if ui.app.eq_open {
                    if let Some(Action::Band(i)) = ui.hover {
                        ui.app.eq_band = i;
                        ui.app
                            .change_band(if (wp >> 16) as i16 > 0 { 1 } else { -1 });
                    }
                    return;
                }
                let delta = if (wp >> 16) as i16 > 0 { -3 } else { 3 };
                ui.first = ui
                    .first
                    .saturating_add_signed(delta)
                    .min(ui.app.queue.len().saturating_sub(ui.rows));
            }),
            WM_DROPFILES => {
                let drop = wp as HDROP;
                let mut files = Vec::new();
                for i in 0..DragQueryFileW(drop, u32::MAX, null_mut(), 0) {
                    let n = DragQueryFileW(drop, i, null_mut(), 0);
                    let mut buf = vec![0u16; n as usize + 1];
                    let len = DragQueryFileW(drop, i, buf.as_mut_ptr(), n + 1);
                    if len > 0 {
                        files.push(PathBuf::from(OsString::from_wide(&buf[..len as usize])));
                    }
                }
                DragFinish(drop);
                with_window(|ui| ui.import(files, false));
            }
            WM_CHAR => with_window(|ui| {
                if ui.app.library.open
                    && let Some(c) = char::from_u32(wp as u32)
                {
                    ui.app.library.type_char(c);
                }
            }),
            WM_KEYDOWN => {
                let mut handled = false;
                with_window(|ui| {
                    if ui.app.library.open {
                        handled = true;
                        match wp {
                            0x1b => ui.app.library.open = false,
                            0x0d => ui.app.submit(),
                            0x26 => ui.app.library.move_by(-1),
                            0x28 => ui.app.library.move_by(1),
                            0x21 => ui.app.library.move_by(-10),
                            0x22 => ui.app.library.move_by(10),
                            _ => {}
                        }
                    } else if wp == 0x71 {
                        ui.app.open_library();
                        handled = true;
                    }
                });
                if handled {
                    return 0;
                }

                if wp == 0x4f {
                    browse(hwnd, false);
                } else {
                    with_window(|ui| match wp {
                        0x45 => ui.act(Action::Eq, 0.),
                        0x1b if ui.app.eq_open => ui.app.eq_open = false,
                        0x25 if ui.app.eq_open => ui.app.select_band(-1),
                        0x27 if ui.app.eq_open => ui.app.select_band(1),
                        0x26 if ui.app.eq_open => ui.app.change_band(1),
                        0x28 if ui.app.eq_open => ui.app.change_band(-1),
                        0x30 | 0x60 if ui.app.eq_open => ui.app.reset_eq(),
                        0x58 if ui.app.eq_open => ui.app.toggle_eq(),
                        32 => ui.act(Action::Play, 0.0),
                        0x4e => ui.act(Action::Next, 0.0),
                        0x50 => ui.act(Action::Previous, 0.0),
                        0x25 => ui.app.seek_relative(-5.0),
                        0x27 => ui.app.seek_relative(5.0),
                        0x4d => ui.app.toggle_mute(),
                        0x42 => ui.app.toggle_bit_perfect(),
                        0x52 => ui.app.cycle_replay_gain(),
                        0x41 => ui.app.analyze_current_replaygain(),
                        0xbb | 0x6b => ui.app.adjust_volume(0.05),
                        0xbd | 0x6d => ui.app.adjust_volume(-0.05),
                        _ => {}
                    });
                }
            }
            WM_DESTROY => {
                KillTimer(hwnd, 1);
                with_window(|ui| ui.app.shutdown());
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        0
    }
}
