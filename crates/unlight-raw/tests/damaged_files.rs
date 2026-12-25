//! Files that aren't what their name says, or are only part of it, must come back as errors
//! (or as a photo), and never panic or hang the import.

use std::{fs, path::Path, sync::mpsc, thread, time::Duration};

fn samples() -> Option<std::path::PathBuf> {
    std::env::var_os("UNLIGHT_SAMPLES").map(Into::into).filter(|path: &std::path::PathBuf| path.is_dir())
}

/// Runs everything the library does with a raw file, off-thread so a hang fails the test.
fn read_everything(path: &Path) {
    let path = path.to_owned();
    let (done, finished) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = unlight_raw::read_metadata(&path);
        let _ = unlight_raw::load_preview(&path);
        let _ = unlight_raw::load_preview_sized(&path, 1024);
        let _ = unlight_raw::load(&path);
        let _ = done.send(());
    });
    finished.recv_timeout(Duration::from_secs(120)).expect("reading a damaged file hung");
    worker.join().expect("reading a damaged file panicked");
}

#[test]
fn empty_tiny_and_garbage_files_with_raw_names_are_errors_not_panics() {
    let dir = tempfile::tempdir().unwrap();
    let cases: [(&str, Vec<u8>); 4] = [
        ("empty.CR3", Vec::new()),
        ("zeros.ARW", vec![0; 4096]),
        ("noise.NEF", (0..100_000u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect()),
        ("tiff_header.DNG", b"II*\0\x08\0\0\0\0\0\0\0\0\0".to_vec()),
    ];
    for (name, bytes) in cases {
        let path = dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        assert!(unlight_raw::load(&path).is_err(), "{name} decoded");
        read_everything(&path);
    }
}

#[test]
fn truncated_real_files_do_not_panic_or_hang() {
    let Some(samples) = samples() else { return };
    let dir = tempfile::tempdir().unwrap();
    for name in ["sony-a7c-iso12800.ARW", "canon-eosr.CR3", "pixel4xl.dng", "fuji-xt4.RAF", "nikon-z6.NEF"] {
        let bytes = fs::read(samples.join(name)).unwrap();
        for share in [1000, 4, 2] {
            let cut = if share == 1000 { 20_000 } else { bytes.len() / share };
            let path = dir.path().join(format!("cut-{share}-{name}"));
            fs::write(&path, &bytes[..cut]).unwrap();
            read_everything(&path);
        }
    }
}
