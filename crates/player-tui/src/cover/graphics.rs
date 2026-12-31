//! Optional native images over the portable block renderer. Only re-encode
//! when the image or viewport changes. Never copy metadata into escape codes.
use super::CoverState;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageFormat, RgbImage, imageops};
use std::{
    env,
    fmt::Write as _,
    io::{Cursor, Write, stdout},
};

#[derive(Debug, Eq, PartialEq, Copy, Clone)]
enum Protocol {
    Blocks,
    Kitty,
    Iterm,
    Sixel,
}
fn detect(get: impl Fn(&str) -> String) -> Protocol {
    let term = get("TERM");
    let app = get("TERM_PROGRAM");
    match get("THFI_GRAPHICS").as_str() {
        "kitty" => Protocol::Kitty,
        "iterm2" => Protocol::Iterm,
        "sixel" => Protocol::Sixel,
        "" | "auto" if get("TMUX").is_empty() && get("STY").is_empty() => {
            if !get("KITTY_WINDOW_ID").is_empty() || term.contains("kitty") {
                Protocol::Kitty
            } else if app == "iTerm.app" {
                Protocol::Iterm
            } else if term.contains("sixel") || term.contains("mlterm") || app == "mlterm" {
                Protocol::Sixel
            } else {
                Protocol::Blocks
            }
        }
        _ => Protocol::Blocks,
    }
}
fn sixel(image: &RgbImage, w: u16, h: u16) -> String {
    let img = imageops::resize(
        image,
        u32::from(w) * 7,
        u32::from(h) * 12,
        imageops::FilterType::Triangle,
    );
    let colors: Vec<u8> = img
        .pixels()
        .map(|p| (p[0] >> 6) * 16 + (p[1] >> 6) * 4 + (p[2] >> 6))
        .collect();
    let mut s = format!("\x1bPq\"1;1;{};{}", img.width(), img.height());
    for c in 0..64 {
        let _ = write!(
            s,
            "#{c};2;{};{};{}",
            (c / 16) * 100 / 3,
            (c / 4 % 4) * 100 / 3,
            (c % 4) * 100 / 3
        );
    }
    let width = img.width() as usize;
    for (i, strip) in colors.chunks(width * 6).enumerate() {
        if i != 0 {
            s.push('-');
        }
        for c in 0..64 {
            if !strip.contains(&c) {
                continue;
            }
            let _ = write!(s, "#{c}");
            for x in 0..width {
                let mut mask = 0;
                for (bit, row) in strip.chunks_exact(width).enumerate() {
                    if row[x] == c {
                        mask |= 1 << bit;
                    }
                }
                s.push((63u8 + mask) as char);
            }
            s.push('$');
        }
    }
    s.push_str("\x1b\\");
    s
}
fn render(mode: Protocol, img: &RgbImage, w: u16, h: u16) -> Option<String> {
    if mode == Protocol::Blocks {
        return None;
    }
    if mode == Protocol::Sixel {
        return Some(sixel(img, w, h));
    }
    let mut png = Cursor::new(Vec::new());
    img.write_to(&mut png, ImageFormat::Png).ok()?;
    let data = STANDARD.encode(png.into_inner());
    if mode == Protocol::Iterm {
        return Some(format!(
            "\x1b]1337;File=inline=1;width={w};height={h};preserveAspectRatio=1:{data}\x07"
        ));
    }
    let mut s = String::new();
    let parts = data.as_bytes().chunks(4096);
    let count = parts.len();
    for (i, chunk) in parts.enumerate() {
        s.push_str("\x1b_G");
        if i == 0 {
            let _ = write!(s, "a=T,f=100,i=81673,q=2,c={w},r={h},C=1,");
        }
        let _ = write!(
            s,
            "m={};{}\x1b\\",
            u8::from(i + 1 < count),
            std::str::from_utf8(chunk).ok()?
        );
    }
    Some(s)
}
pub struct Overlay {
    mode: Protocol,
    last: Option<(u64, u16, u16)>,
}
impl Default for Overlay {
    fn default() -> Self {
        Self {
            mode: detect(|k| env::var(k).unwrap_or_default()),
            last: None,
        }
    }
}
impl Overlay {
    fn clear(&mut self) {
        if self.last.take().is_some() && self.mode == Protocol::Kitty {
            let _ = stdout().write_all(b"\x1b_Ga=d,d=I,i=81673,q=2\x1b\\");
            let _ = stdout().flush();
        }
    }
    pub fn draw(&mut self, cover: &CoverState, area: Option<ratatui::layout::Rect>) {
        if self.mode == Protocol::Blocks {
            return;
        }
        let (Some(img), Some(r)) = (cover.image(), area) else {
            self.clear();
            return;
        };
        let key = (cover.loaded_id, r.width, r.height);
        if self.last == Some(key) {
            return;
        }
        self.clear();
        if let Some(data) = render(self.mode, img, r.width, r.height) {
            let mut out = stdout().lock();
            let _ = write!(out, "\x1b7\x1b[{};{}H{data}\x1b8", r.y + 1, r.x + 1);
            let _ = out.flush();
            self.last = Some(key);
        }
    }
}
impl Drop for Overlay {
    fn drop(&mut self) {
        self.clear()
    }
}
#[test]
fn auto_protocol_and_framing() {
    for (k, v, p) in [
        ("TERM", "xterm-kitty", Protocol::Kitty),
        ("TERM_PROGRAM", "iTerm.app", Protocol::Iterm),
        ("TERM", "xterm-sixel", Protocol::Sixel),
        ("TERM", "xterm", Protocol::Blocks),
    ] {
        assert_eq!(detect(|n| if n == k { v.into() } else { String::new() }), p);
        let frame = render(p, &RgbImage::new(1, 1), 2, 1);
        if p == Protocol::Blocks {
            assert!(frame.is_none())
        } else {
            let s = frame.unwrap();
            assert!(s.starts_with('\x1b') && (s.ends_with("\x1b\\") || s.ends_with('\x07')));
        }
    }
}
