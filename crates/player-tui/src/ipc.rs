//! Local IPC. Only an explicit allow-list of non-destructive commands is exposed.
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    sync::mpsc::{self, Receiver, Sender},
    time::Duration,
};
#[derive(Serialize, Deserialize)]
struct Request {
    v: u8,
    cmd: String,
}
pub type Message = (String, Sender<String>);
fn read_line(stream: &mut impl Read, max: u64) -> io::Result<String> {
    let mut line = String::new();
    BufReader::new(stream.take(max)).read_line(&mut line)?;
    if !line.ends_with('\n') {
        return Err(io::Error::other("Trama IPC incompleta"));
    }
    Ok(line)
}
fn handle(mut stream: impl Read + Write, tx: &Sender<Message>) -> io::Result<()> {
    let req: Request = serde_json::from_str(&read_line(&mut stream, 8192)?)?;
    let op = req.cmd.split_whitespace().next().unwrap_or("");
    let s = if req.v == 1
        && matches!(
            op,
            "play"
                | "pause"
                | "next"
                | "prev"
                | "stop"
                | "status"
                | "queue"
                | "search"
                | "history"
                | "lyrics"
                | "shuffle"
                | "repeat"
                | "play-list"
                | "play-next"
                | "track"
                | "lists"
                | "folders"
                | "collections"
                | "enqueue"
                | "play-album"
                | "qmove"
        ) {
        let (reply, rx) = mpsc::channel();
        tx.send((req.cmd, reply)).map_err(io::Error::other)?;
        rx.recv_timeout(Duration::from_secs(4))
            .map_err(io::Error::other)?
    } else {
        "Comando IPC no permitido".into()
    };
    let mut b = serde_json::to_vec(&s)?;
    if b.len() > 4_000_000 {
        b = br#""Respuesta demasiado grande""#.to_vec();
    }
    b.push(b'\n');
    stream.write_all(&b)
}
pub fn start() -> Receiver<Message> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Err(e) = platform::serve(tx) {
            log::debug!("IPC local: {e}");
        }
    });
    rx
}
pub fn send(cmd: String) -> io::Result<String> {
    let mut stream = platform::connect()?;
    let mut b = serde_json::to_vec(&Request { v: 1, cmd })?;
    if b.len() >= 8192 {
        return Err(io::Error::other("Comando demasiado largo"));
    }
    b.push(b'\n');
    stream.write_all(&b)?;
    Ok(serde_json::from_str(&read_line(&mut stream, 4_000_001)?)?)
}
#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    };
    fn socket() -> std::path::PathBuf {
        crate::config::directory(true).join("ipc/control.sock")
    }
    pub fn connect() -> io::Result<UnixStream> {
        let s = UnixStream::connect(socket())?;
        s.set_read_timeout(Some(Duration::from_secs(6)))?;
        Ok(s)
    }
    pub fn serve(tx: Sender<Message>) -> io::Result<()> {
        let p = socket();
        let dir = p.parent().unwrap();
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        if p.exists() {
            match UnixStream::connect(&p) {
                Ok(_) => return Ok(()),
                Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => std::fs::remove_file(&p)?,
                Err(e) => return Err(e),
            }
        }
        let listener = UnixListener::bind(&p)?;
        for s in listener.incoming().flatten() {
            s.set_read_timeout(Some(Duration::from_secs(2)))?;
            s.set_write_timeout(Some(Duration::from_secs(2)))?;
            let _ = handle(s, &tx);
        }
        Ok(())
    }
}
#[cfg(windows)]
mod platform {
    use super::*;
    use std::{
        fs::{File, OpenOptions},
        os::windows::io::FromRawHandle,
        ptr::null_mut,
    };
    use windows_sys::{
        Win32::{
            Foundation::*,
            Security::{Authorization::*, SECURITY_ATTRIBUTES},
            Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
            System::Pipes::*,
        },
        core::w,
    };
    fn name() -> String {
        let id = md5::compute(crate::config::directory(true).to_string_lossy().as_bytes());
        format!(r"\\.\pipe\terminal-hifi-{id:x}")
    }
    pub fn connect() -> io::Result<File> {
        OpenOptions::new().read(true).write(true).open(name())
    }
    pub fn serve(tx: Sender<Message>) -> io::Result<()> {
        let wide: Vec<_> = name().encode_utf16().chain([0]).collect();
        // SAFETY: Windows copies the descriptor at creation. The File owns the
        // returned handle, and the synchronous connection remains valid until drop.
        unsafe {
            let mut sd = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                w!("D:P(A;;GA;;;OW)"),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let h = CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_REJECT_REMOTE_CLIENTS,
                1,
                65536,
                8192,
                3000,
                &sa,
            );
            LocalFree(sd);
            if h == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let mut file = File::from_raw_handle(h);
            loop {
                if ConnectNamedPipe(h, null_mut()) == 0 && GetLastError() != ERROR_PIPE_CONNECTED {
                    return Err(io::Error::last_os_error());
                }
                let _ = handle(&mut file, &tx);
                // File::flush is a no-op. Let the client consume the reply
                // before DisconnectNamedPipe discards unread data.
                windows_sys::Win32::Storage::FileSystem::FlushFileBuffers(h);
                DisconnectNamedPipe(h);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_unlisted_and_truncated() {
        let (tx, rx) = mpsc::channel();
        let mut bad = std::io::Cursor::new(b"{\"v\":1,\"cmd\":\"delete 1\"}\n".to_vec());
        handle(&mut bad, &tx).unwrap();
        assert!(rx.try_recv().is_err());
        assert!(
            String::from_utf8(bad.into_inner())
                .unwrap()
                .contains("no permitido")
        );
        assert!(read_line(&mut &b"12345\n"[..], 4).is_err());
    }
}
