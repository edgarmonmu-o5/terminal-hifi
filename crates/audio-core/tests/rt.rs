#![cfg(all(feature = "rt-alloc-check", debug_assertions))]
#[test]
fn guard_detects_allocation() {
    if std::env::var_os("THFI_NEGATIVE_CONTROL").is_some() {
        audio_core::render_checked(|| std::hint::black_box(vec![0u8; 300]));
        return;
    }
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "guard_detects_allocation"])
        .env("THFI_NEGATIVE_CONTROL", "1")
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap();
    assert!(
        !result.status.success(),
        "RT guard allowed a heap allocation"
    );
}
