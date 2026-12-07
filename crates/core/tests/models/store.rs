//! The model store: downloads, resuming, verifying and removing.

use super::*;

#[test]
fn downloads_and_verifies_a_model() {
    let fx = fixture();
    let store = fx.store();
    let status = store.status().unwrap();
    assert_eq!(status.state, ModelState::Missing);
    assert_eq!(status.downloaded_bytes, 0);
    assert_eq!(status.total_bytes, fx.total());
    assert!(
        !store.dir().exists(),
        "nothing is created before a download"
    );

    let progress = download(&store).unwrap();

    assert_eq!(read(&store.file("big.onnx")), fx.big);
    assert_eq!(read(&store.file("small.txt")), fx.small);
    let status = store.status().unwrap();
    assert_eq!(status.state, ModelState::Ready);
    assert_eq!(status.downloaded_bytes, fx.total());
    assert_eq!(status.error_code, None);
    let sums = std::fs::read_to_string(store.dir().join("SHA256SUMS")).unwrap();
    assert!(sums.contains(&format!("{}  big.onnx\n", sha256(&fx.big))));

    // Progress goes up to the total, never backwards.
    assert!(
        progress
            .windows(2)
            .all(|w| w[0].downloaded <= w[1].downloaded)
    );
    assert_eq!(progress.last().unwrap().downloaded, fx.total());
    assert!(progress.len() > 10, "{} progress steps", progress.len());

    // A ready model is not downloaded again.
    let before = fx.server.requests().len();
    download(&store).unwrap();
    assert_eq!(fx.server.requests().len(), before);
}

#[test]
fn resumes_after_the_connection_drops() {
    let fx = fixture();
    fx.server.with(|s| s.drop_after = Some(300_000));
    let store = fx.store();

    download(&store).unwrap();

    assert_eq!(read(&store.file("big.onnx")), fx.big);
    assert_eq!(state(&store), ModelState::Ready);
    // The second request asked for the rest only, and the range survived the redirect.
    let requests = fx.server.requests_for("/cdn/big.onnx");
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert_eq!(requests[0].range, None);
    assert_eq!(requests[1].range.as_deref(), Some("bytes=300000-"));
}

#[test]
fn resumes_an_interrupted_download_after_a_restart() {
    let fx = fixture();
    let store = fx.store();
    let cancel = AtomicBool::new(false);
    let err = store
        .download(&cancel, &|p| {
            if p.downloaded >= 400_000 {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap_err();
    assert!(matches!(err, ModelError::Cancelled), "{err:?}");

    let status = store.status().unwrap();
    assert_eq!(status.state, ModelState::Missing);
    let kept = status.downloaded_bytes;
    assert!(kept >= 400_000 && kept < BIG_LEN as u64, "{kept}");
    assert!(store.dir().join("big.onnx.part").exists());
    drop(store);

    // A new store over the same folder, as after an app restart.
    let store = fx.store();
    let progress = download(&store).unwrap();
    assert_eq!(progress[0].downloaded, kept);
    assert_eq!(read(&store.file("big.onnx")), fx.big);
    assert_eq!(state(&store), ModelState::Ready);
    let requests = fx.server.requests_for("/cdn/big.onnx");
    assert_eq!(
        requests.last().unwrap().range,
        Some(format!("bytes={kept}-"))
    );
}

#[test]
fn a_wrong_checksum_marks_the_model_corrupt_until_downloaded_again() {
    let fx = fixture();
    // The server sends different bytes of the same size.
    fx.server.put("/small.txt", content(fx.small.len(), 99));
    let store = fx.store();

    let err = download(&store).unwrap_err();
    assert!(
        matches!(&err, ModelError::ChecksumMismatch { file } if file == "small.txt"),
        "{err:?}"
    );
    assert_eq!(err.code(), "checksum_mismatch");
    let status = store.status().unwrap();
    assert_eq!(status.state, ModelState::Corrupt);
    assert_eq!(status.error_code, Some("checksum_mismatch"));
    assert!(!store.file("small.txt").exists());
    assert!(!store.dir().join("small.txt.part").exists());
    // The good file is kept.
    assert_eq!(read(&store.file("big.onnx")), fx.big);

    // Upstream fixed: the next download fetches only the bad file.
    fx.server.put("/small.txt", fx.small.clone());
    let before = fx.server.requests_for("/cdn/big.onnx").len();
    download(&store).unwrap();
    assert_eq!(state(&store), ModelState::Ready);
    assert_eq!(fx.server.requests_for("/cdn/big.onnx").len(), before);
    assert_eq!(read(&store.file("small.txt")), fx.small);
}

#[test]
fn a_file_damaged_on_disk_is_detected_and_downloaded_again() {
    let fx = fixture();
    let store = fx.store();
    download(&store).unwrap();

    // Same size, one byte changed: only a full check notices.
    let mut bytes = fx.big.clone();
    bytes[123_456] ^= 0xff;
    std::fs::write(store.file("big.onnx"), &bytes).unwrap();
    assert_eq!(state(&store), ModelState::Ready);

    let status = verify(&store);
    assert_eq!(status.state, ModelState::Corrupt);
    assert_eq!(status.error_code, Some("checksum_mismatch"));
    assert!(!store.file("big.onnx").exists());
    assert_eq!(state(&store), ModelState::Corrupt);

    let small_requests = fx.server.requests_for("/small.txt").len();
    download(&store).unwrap();
    assert_eq!(state(&store), ModelState::Ready);
    assert_eq!(read(&store.file("big.onnx")), fx.big);
    assert_eq!(fx.server.requests_for("/small.txt").len(), small_requests);
    assert_eq!(verify(&store).state, ModelState::Ready);
}

#[test]
fn a_file_that_changed_size_on_disk_is_corrupt() {
    let fx = fixture();
    let store = fx.store();
    download(&store).unwrap();
    std::fs::write(store.file("small.txt"), b"short").unwrap();

    assert_eq!(state(&store), ModelState::Corrupt);
    download(&store).unwrap();
    assert_eq!(state(&store), ModelState::Ready);
    assert_eq!(read(&store.file("small.txt")), fx.small);
}

#[test]
fn a_bad_partial_file_is_downloaded_again_from_the_start() {
    let fx = fixture();
    let store = fx.store();
    std::fs::create_dir_all(store.dir()).unwrap();
    std::fs::write(store.dir().join("big.onnx.part"), content(200_000, 42)).unwrap();

    download(&store).unwrap();

    assert_eq!(read(&store.file("big.onnx")), fx.big);
    assert_eq!(state(&store), ModelState::Ready);
    let ranges: Vec<_> = fx
        .server
        .requests_for("/cdn/big.onnx")
        .into_iter()
        .map(|r| r.range)
        .collect();
    assert_eq!(ranges, vec![Some("bytes=200000-".to_owned()), None]);
}

#[test]
fn a_server_that_ignores_ranges_restarts_the_file() {
    let fx = fixture();
    let store = fx.store();
    std::fs::create_dir_all(store.dir()).unwrap();
    std::fs::write(store.dir().join("big.onnx.part"), &fx.big[..100_000]).unwrap();
    fx.server.with(|s| s.ignore_range = true);

    download(&store).unwrap();

    assert_eq!(read(&store.file("big.onnx")), fx.big);
    assert_eq!(fx.server.requests_for("/cdn/big.onnx").len(), 1);
}

#[test]
fn a_complete_partial_file_is_verified_without_downloading() {
    let fx = fixture();
    let store = fx.store();
    std::fs::create_dir_all(store.dir()).unwrap();
    std::fs::write(store.dir().join("big.onnx.part"), &fx.big).unwrap();

    download(&store).unwrap();

    assert_eq!(state(&store), ModelState::Ready);
    assert!(fx.server.requests_for("/big.onnx").is_empty());
}

#[test]
fn not_enough_space_stops_before_downloading() {
    let fx = fixture();
    let available = Arc::new(Mutex::new(0u64));
    let probe = Arc::clone(&available);
    let store = ModelStore::new(&fx.root, fx.spec.clone())
        .with_free_space(move |_| Ok(*probe.lock().unwrap()))
        .with_retry_delay(Duration::ZERO);

    let err = download(&store).unwrap_err();
    match err {
        ModelError::NotEnoughSpace { needed, available } => {
            assert_eq!(needed, fx.total() + SPACE_MARGIN);
            assert_eq!(available, 0);
        }
        other => panic!("{other:?}"),
    }
    assert!(fx.server.requests().is_empty());
    assert_eq!(state(&store), ModelState::Missing);

    // Only the bytes still missing count.
    std::fs::write(store.dir().join("big.onnx.part"), &fx.big[..600_000]).unwrap();
    let needed = fx.total() - 600_000 + SPACE_MARGIN;
    *available.lock().unwrap() = needed - 1;
    assert!(matches!(
        download(&store).unwrap_err(),
        ModelError::NotEnoughSpace { .. }
    ));
    *available.lock().unwrap() = needed;
    download(&store).unwrap();
    assert_eq!(state(&store), ModelState::Ready);
}

#[test]
fn a_missing_file_on_the_server_is_a_permanent_error() {
    let fx = fixture();
    fx.server.with(|s| {
        s.files.remove("/small.txt");
    });
    let store = fx.store();

    let err = download(&store).unwrap_err();
    assert!(
        matches!(err, ModelError::HttpStatus { status: 404, .. }),
        "{err:?}"
    );
    assert_eq!(err.code(), "http_status");
    assert_eq!(fx.server.requests_for("/small.txt").len(), 1);
    assert_eq!(state(&store), ModelState::Missing);
}

#[test]
fn a_busy_server_is_retried_then_reported() {
    let fx = fixture();
    fx.server.with(|s| {
        s.statuses.insert("/small.txt".into(), 503);
    });
    let store = fx.store();

    let err = download(&store).unwrap_err();
    assert!(
        matches!(err, ModelError::HttpStatus { status: 503, .. }),
        "{err:?}"
    );
    assert_eq!(fx.server.requests_for("/small.txt").len(), 4);
}

#[test]
fn a_file_of_the_wrong_size_is_rejected() {
    let fx = fixture();
    fx.server.put("/small.txt", content(4_000, 7));
    let store = fx.store();

    let err = download(&store).unwrap_err();
    assert!(
        matches!(
            err,
            ModelError::SizeMismatch {
                expected: 5_000,
                actual: 4_000,
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(err.code(), "size_mismatch");
}

#[test]
fn an_unreachable_server_is_a_network_error() {
    let fx = fixture();
    // Nothing listens on this port once the listener is dropped.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut spec = fx.spec.clone();
    spec.files[0].url = format!("http://127.0.0.1:{port}/big.onnx");
    let store = ModelStore::new(&fx.root, spec)
        .with_free_space(|_| Ok(PLENTY))
        .with_retry_delay(Duration::ZERO);

    let err = download(&store).unwrap_err();
    assert_eq!(err.code(), "network", "{err:?}");
}

#[test]
fn removing_deletes_the_model_and_partial_files() {
    let fx = fixture();
    let store = fx.store();
    download(&store).unwrap();
    std::fs::write(store.dir().join("other.part"), b"x").unwrap();

    store.remove().unwrap();

    assert!(!store.dir().exists());
    assert!(fx.root.exists(), "only the model folder goes");
    assert_eq!(state(&store), ModelState::Missing);
    store.remove().unwrap();
}
