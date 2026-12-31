//! The child owns a private endpoint. No changes to the user's active session.
use std::{process::Command, thread, time::Duration};
#[test]
fn remote_in_second_process() {
    if std::env::var_os("THFI_IPC_CHILD").is_some() {
        let rx = player_tui::ipc::start();
        let (cmd, reply) = rx.recv_timeout(Duration::from_secs(8)).unwrap();
        assert_eq!(cmd, "search canción");
        reply.send("resultado".into()).unwrap();
        thread::sleep(Duration::from_millis(200));
        return;
    }
    // Some CI sandboxes prohibit all Unix sockets. Report as a disabled
    // environment via the explicit opt-in rather than bypass a system restriction.
    if std::env::var_os("THFI_TEST_IPC").is_none() {
        return;
    }
    let home = std::env::temp_dir().join(format!("thfi-ipc-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let mut server = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "remote_in_second_process"])
        .env("THFI_IPC_CHILD", "1")
        .env("THFI_HOME", &home)
        .spawn()
        .unwrap();
    let mut received = false;
    for _ in 0..50 {
        thread::sleep(Duration::from_millis(75));
        let out = Command::new(env!("CARGO_BIN_EXE_terminal-hifi"))
            .env("THFI_HOME", &home)
            .args(["--remote", "search", "canción"])
            .output()
            .unwrap();
        if out.status.success() {
            assert_eq!(out.stdout, b"resultado\n");
            received = true;
            break;
        }
        if server.try_wait().unwrap().is_some() {
            break;
        }
    }
    let ok = server.wait().unwrap().success();
    std::fs::remove_dir_all(home).unwrap();
    assert!(ok && received);
}
