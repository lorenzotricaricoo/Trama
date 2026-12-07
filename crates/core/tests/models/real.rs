//! Checks against the real files, ignored by default: they need the network.

use super::*;

/// Checks that every pinned URL still serves a file of the pinned size, with ranges.
#[test]
#[ignore = "network: run manually"]
fn the_pinned_urls_serve_the_pinned_sizes() {
    let spec = transcription_model();
    for file in &spec.files {
        let response = ureq::get(&file.url)
            .header("Range", "bytes=0-0")
            .call()
            .unwrap();
        assert_eq!(response.status().as_u16(), 206, "{}", file.url);
        let range = response.headers()["content-range"].to_str().unwrap();
        assert_eq!(
            range,
            format!("bytes 0-0/{}", file.size),
            "{} has another size",
            file.name
        );
    }
}

/// Downloads the real transcription model (about 2.5 GB) into `TRAMA_MODELS`, or a
/// temporary folder.
#[test]
#[ignore = "network: downloads about 2.5 GB"]
fn the_real_transcription_model_downloads() {
    let tmp = tempfile::tempdir().unwrap();
    let root = std::env::var_os("TRAMA_MODELS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_owned());
    let store = ModelStore::new(root, transcription_model());
    store
        .download(&AtomicBool::new(false), &|p| {
            eprint!("\r{:.1}%", p.fraction() * 100.0);
        })
        .unwrap();
    eprintln!();
    assert_eq!(verify(&store).state, ModelState::Ready);
}
