//! ABI v1. A controller belongs to the calling thread (WinUI dispatcher).
//! Read-only queries can be made from any worker. JSON is UTF-8.
use app_core::{app::App, desktop};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    ffi::CString,
    panic::{AssertUnwindSafe, catch_unwind},
};
thread_local! {static SESSION:RefCell<Option<Box<App>>>=const{RefCell::new(None)};}

fn reply(f: impl FnOnce() -> music_library::Result<Value>) -> *mut u8 {
    let result = catch_unwind(AssertUnwindSafe(|| {
        match f() {
            Ok(v) => json!({"value":v}),
            Err(e) => json!({"error":e.to_string()}),
        }
        .to_string()
    }))
    .unwrap_or_else(|_| r#"{"error":"Error interno del núcleo"}"#.into());
    CString::new(result).map_or(std::ptr::null_mut(), |s| s.into_raw().cast())
}
#[unsafe(no_mangle)]
pub extern "C" fn thfi_version() -> u32 {
    1
}
/// The window must stay alive until thfi_close on this same thread.
#[unsafe(no_mangle)]
pub extern "C" fn thfi_open(hwnd: u64) -> *mut u8 {
    reply(|| {
        SESSION.with_borrow_mut(|s| {
            if s.is_some() {
                return Err("Sesión abierta".into());
            }
            *s = Some(Box::new(desktop::init(hwnd as usize)?));
            Ok(Value::Null)
        })
    })
}
/// # Safety
/// input must reference len readable bytes for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thfi_request(input: *const u8, len: u32, readonly: u8) -> *mut u8 {
    reply(|| {
        if input.is_null() || len > 8 * 1024 * 1024 {
            return Err("Solicitud inválida".into());
        }
        // SAFETY: checked null and length above; lifetime is scoped to this call.
        let request =
            serde_json::from_slice(unsafe { std::slice::from_raw_parts(input, len as usize) })?;
        if readonly != 0 {
            desktop::query(&request)
        } else {
            SESSION.with_borrow_mut(|s| s.as_mut().ok_or("Sesión cerrada")?.request(request))
        }
    })
}
/// # Safety
/// out points to 76 aligned, writable floats. No pointer survives this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thfi_poll(out: *mut f32, len: u32) -> i32 {
    if out.is_null() || len != 76 || !out.is_aligned() {
        return -1;
    }
    catch_unwind(|| {
        SESSION.with_borrow_mut(|s| {
            let Some(a) = s else { return -2 };
            // SAFETY: checked shape and alignment; caller supplies exclusive storage.
            a.telemetry(unsafe { &mut *out.cast::<[f32; 76]>() });
            0
        })
    })
    .unwrap_or(-3)
}
/// # Safety
/// Pass only an unmodified pointer returned by this library, exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn thfi_free(ptr: *mut u8) {
    if !ptr.is_null() {
        drop(unsafe { CString::from_raw(ptr.cast()) })
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn thfi_close() {
    let _ = catch_unwind(|| {
        SESSION.with_borrow_mut(|s| {
            if let Some(mut a) = s.take() {
                a.shutdown()
            }
        })
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lifecycle() {
        if std::env::var_os("THFI_FFI_CHILD").is_none() {
            let dir = std::env::temp_dir().join(format!("thfi-ffi-{}", std::process::id()));
            let r = std::process::Command::new(std::env::current_exe().unwrap())
                .env("THFI_HOME", &dir)
                .env("THFI_FFI_CHILD", "1")
                .args(["--exact", "tests::lifecycle"])
                .status()
                .unwrap();
            let _ = std::fs::remove_dir_all(dir);
            assert!(r.success());
            return;
        }
        let take = |p: *mut u8| unsafe {
            let v: Value =
                serde_json::from_slice(std::ffi::CStr::from_ptr(p.cast()).to_bytes()).unwrap();
            thfi_free(p);
            v
        };
        assert_eq!(thfi_version(), 1);
        assert_eq!(take(thfi_open(0)), json!({"value":null}));
        let req = |v: Value, r| {
            let b = v.to_string();
            take(unsafe { thfi_request(b.as_ptr(), b.len() as u32, r) })
        };
        assert!(req(json!({"op":"command","text":"new Canciones"}), 0)["error"].is_null());
        assert_eq!(req(json!({"op":"lists"}), 1)["value"][0][1], "Canciones");
        let root = std::path::PathBuf::from(std::env::var_os("THFI_HOME").unwrap()).join("Música");
        std::fs::create_dir_all(&root).unwrap();
        let command = |name: &str, path: &std::path::Path| {
            req(
                json!({"op":"command","text":format!("{name} {}",path.display())}),
                0,
            )
        };
        assert!(command("root", &root)["error"].is_null());
        let album = root.join("Año 2026");
        assert!(command("mkdir", &album)["error"].is_null());
        assert!(album.is_dir());
        assert!(command("mkdir", &root.parent().unwrap().join("Outside"))["error"].is_string());
        assert_eq!(req(json!({"op":"stats"}), 1)["value"]["active_days"], 0);
        assert!(req(json!({"op":"bad"}), 0)["error"].is_string());
        let mut f = [0.; 76];
        assert_eq!(unsafe { thfi_poll(f.as_mut_ptr(), 76) }, 0);
        assert_eq!(unsafe { thfi_poll(f.as_mut_ptr(), 75) }, -1);
        thfi_close();
        thfi_close();
        assert_eq!(unsafe { thfi_poll(f.as_mut_ptr(), 76) }, -2);
    }
}
