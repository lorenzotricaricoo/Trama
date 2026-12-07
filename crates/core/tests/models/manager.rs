//! The manager that runs downloads in the background.

use super::*;

fn is(state: ModelState) -> impl Fn(&ModelStatus) -> bool {
    move |status| status.state == state
}

#[test]
fn the_manager_downloads_in_the_background() {
    let fx = fixture();
    fx.server.with(|s| s.hold_after = Some(100_000));
    let (sink, events) = Events::model_sink(PATIENCE);
    let manager = ModelManager::new(fx.store(), sink);
    assert_eq!(manager.status().unwrap().state, ModelState::Missing);

    let started = manager.download().unwrap();
    assert_eq!(started.state, ModelState::Downloading);
    assert_eq!(started.progress, Some(0.0));
    // Asking again while it runs changes nothing.
    events.wait_for(|s| s.downloaded_bytes >= 100_000);
    assert_eq!(manager.download().unwrap().state, ModelState::Downloading);
    assert_eq!(manager.verify().unwrap().state, ModelState::Downloading);
    fx.server.with(|s| s.release = true);

    let seen = events.wait_for(is(ModelState::Ready));
    assert!(
        seen.iter()
            .any(|s| s.state == ModelState::Downloading && s.downloaded_bytes > 0)
    );
    assert_eq!(manager.status().unwrap().state, ModelState::Ready);
    assert_eq!(
        fx.server.requests_for("/cdn/big.onnx").len(),
        1,
        "one download only"
    );
}

#[test]
fn the_manager_cancels_and_resumes() {
    let fx = fixture();
    fx.server.with(|s| s.hold_after = Some(300_000));
    let (sink, events) = Events::model_sink(PATIENCE);
    let manager = ModelManager::new(fx.store(), sink);

    manager.download().unwrap();
    events.wait_for(|s| s.state == ModelState::Downloading && s.downloaded_bytes >= 300_000);
    manager.cancel().unwrap();
    fx.server.with(|s| s.release = true);

    let seen = events.wait_for(|s| s.state != ModelState::Downloading);
    let stopped = seen.last().unwrap();
    assert_eq!(stopped.state, ModelState::Missing);
    assert_eq!(stopped.error_code, None, "a cancel is not an error");
    let kept = stopped.downloaded_bytes;
    assert!(kept >= 300_000 && kept < BIG_LEN as u64, "{kept}");

    manager.download().unwrap();
    events.wait_for(is(ModelState::Ready));
    let requests = fx.server.requests_for("/cdn/big.onnx");
    assert_eq!(
        requests.last().unwrap().range,
        Some(format!("bytes={kept}-"))
    );
}

#[test]
fn the_manager_reports_a_failed_download() {
    let fx = fixture();
    fx.server.with(|s| {
        s.files.remove("/small.txt");
    });
    let (sink, events) = Events::model_sink(PATIENCE);
    let manager = ModelManager::new(fx.store(), sink);

    manager.download().unwrap();
    let seen = events.wait_for(|s| s.state != ModelState::Downloading);
    let failed = seen.last().unwrap();
    assert_eq!(failed.state, ModelState::Missing);
    assert_eq!(failed.error_code, Some("http_status"));
    assert_eq!(manager.status().unwrap().error_code, Some("http_status"));
}

#[test]
fn the_manager_removes_the_model_even_while_downloading() {
    let fx = fixture();
    fx.server.with(|s| s.hold_after = Some(100_000));
    let (sink, events) = Events::model_sink(PATIENCE);
    let manager = ModelManager::new(fx.store(), sink);

    manager.download().unwrap();
    events.wait_for(|s| s.downloaded_bytes >= 100_000);
    let server = fx.server.clone();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        server.with(|s| s.release = true);
    });
    let status = manager.remove().unwrap();
    releaser.join().unwrap();

    assert_eq!(status.state, ModelState::Missing);
    assert_eq!(status.downloaded_bytes, 0);
    assert!(!manager.store().dir().exists());
}

#[test]
fn the_manager_verifies_the_model() {
    let fx = fixture();
    let (sink, events) = Events::model_sink(PATIENCE);
    let manager = ModelManager::new(fx.store(), sink);
    manager.download().unwrap();
    events.wait_for(is(ModelState::Ready));

    std::fs::write(manager.store().file("small.txt"), content(5_000, 1)).unwrap();
    assert_eq!(manager.verify().unwrap().state, ModelState::Verifying);
    let seen = events.wait_for(|s| s.state != ModelState::Verifying);
    let status = seen.last().unwrap();
    assert_eq!(status.state, ModelState::Corrupt);
    assert_eq!(status.error_code, Some("checksum_mismatch"));
    assert!(seen.iter().any(|s| s.progress == Some(1.0)));

    manager.download().unwrap();
    events.wait_for(is(ModelState::Ready));
}

#[test]
fn a_fast_failure_is_the_last_event() {
    // The start event must never arrive after the outcome, or the interface would stay
    // on "downloading".
    for _ in 0..50 {
        let fx = fixture();
        let store = ModelStore::new(&fx.root, fx.spec.clone()).with_free_space(|_| Ok(0));
        let (sink, events) = Events::model_sink(PATIENCE);
        let manager = ModelManager::new(store, sink);

        manager.download().unwrap();
        let seen = events.wait_for(|s| s.state != ModelState::Downloading);
        assert_eq!(seen.last().unwrap().error_code, Some("not_enough_space"));
        assert!(
            events.next_within(Duration::from_millis(5)).is_none(),
            "an event arrived after the outcome"
        );
        assert_eq!(
            manager.status().unwrap().error_code,
            Some("not_enough_space")
        );
    }
}

#[test]
fn concurrent_removals_both_delete_the_model() {
    let fx = fixture();
    fx.server.with(|s| s.hold_after = Some(100_000));
    let (sink, events) = Events::model_sink(PATIENCE);
    let manager = Arc::new(ModelManager::new(fx.store(), sink));
    manager.download().unwrap();
    events.wait_for(|s| s.downloaded_bytes >= 100_000);

    let removers: Vec<_> = (0..2)
        .map(|_| {
            let manager = Arc::clone(&manager);
            std::thread::spawn(move || manager.remove().unwrap())
        })
        .collect();
    // Asked while the download is held, whether or not the removals have started yet: no
    // second download, the status stays the running one. (Whether it is refused because
    // a removal waits is not what this checks.)
    assert_eq!(manager.download().unwrap().state, ModelState::Downloading);
    fx.server.with(|s| s.release = true);
    for remover in removers {
        let status = remover.join().unwrap();
        assert_eq!(status.state, ModelState::Missing);
        assert_eq!(status.downloaded_bytes, 0);
    }
    assert!(!manager.store().dir().exists());
}

#[test]
fn a_panic_in_the_download_is_reported_and_not_stuck() {
    let fx = fixture();
    let panicked = Arc::new(AtomicBool::new(false));
    let (sink, events) = Events::model_sink(PATIENCE);
    let flag = Arc::clone(&panicked);
    let panicking: Arc<dyn ModelEventSink> = Arc::new(move |status: ModelStatus| {
        if status.state == ModelState::Downloading
            && status.downloaded_bytes > 0
            && !flag.swap(true, Ordering::SeqCst)
        {
            panic!("a bug in the progress path");
        }
        sink.send(status);
    });
    let manager = ModelManager::new(fx.store(), panicking);

    manager.download().unwrap();
    let seen = events.wait_for(|s| s.state != ModelState::Downloading);
    let failed = seen.last().unwrap();
    assert_eq!(failed.state, ModelState::Missing);
    assert_eq!(failed.error_code, Some(PANICKED));

    manager.download().unwrap();
    events.wait_for(is(ModelState::Ready));
}

#[test]
fn a_check_can_be_cancelled() {
    let fx = fixture();
    let store = fx.store();
    download(&store).unwrap();

    let err = store.verify(&AtomicBool::new(true), &|_| {}).unwrap_err();
    assert!(matches!(err, ModelError::Cancelled), "{err:?}");
    assert_eq!(state(&store), ModelState::Ready);
}

#[test]
fn retries_that_start_over_count_as_failures() {
    let fx = fixture();
    let store = fx.store();
    std::fs::create_dir_all(store.dir()).unwrap();
    std::fs::write(store.dir().join("big.onnx.part"), &fx.big[..100_000]).unwrap();
    // Ranges are ignored and every connection drops early: each attempt throws the part
    // away and gets less far than before, which is not progress.
    fx.server.with(|s| {
        s.ignore_range = true;
        s.drop_always = Some(50_000);
    });

    let err = download(&store).unwrap_err();
    assert_eq!(err.code(), "network", "{err:?}");
    assert_eq!(fx.server.requests_for("/cdn/big.onnx").len(), 4);
}
