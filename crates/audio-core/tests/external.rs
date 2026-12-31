#[test]
fn optional_local_codecs() {
    let Some(dir) = std::env::var_os("THFI_FIXTURES") else {
        return;
    };
    for (path, expected) in [
        ("tone.opus", 24000),
        ("tone.wv", 24000),
        ("dst.dff", 47040),
        ("dsd.wv", 47040),
    ] {
        let mut d = audio_core::open_decoder(&std::path::PathBuf::from(&dir).join(path)).unwrap();
        let mut v = vec![];
        let mut n = 0;
        loop {
            let count = d.read(&mut v).unwrap();
            if count == 0 {
                break;
            }
            n += count;
        }
        assert_eq!(n, expected, "{path}");
    }
}
