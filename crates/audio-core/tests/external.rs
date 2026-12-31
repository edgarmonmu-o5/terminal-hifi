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

#[test]
fn cue_reassembles_dsd_and_flac() {
    let Some(dir) = std::env::var_os("THFI_FIXTURES") else {
        return;
    };
    for name in ["dsd.dff", "tone.flac"] {
        let path = std::path::PathBuf::from(&dir).join(name);
        let decode = |start, end| {
            let mut source = audio_core::Source::from(path.clone());
            source.start75 = start;
            source.end75 = end;
            let mut d = source.open(audio_core::DsdOutputMode::DoP).unwrap();
            let mut data = Vec::new();
            let mut packet = Vec::new();
            while d.read(&mut packet).unwrap() > 0 {
                data.extend_from_slice(&packet);
            }
            data
        };
        let original = decode(0, None);
        let mut joined = decode(0, Some(5));
        joined.extend(decode(5, None));
        assert!(!original.is_empty());
        assert_eq!(joined.len(), original.len(), "{name}");
        assert!(joined == original, "CUE boundary mismatch in {name}");
    }
}
