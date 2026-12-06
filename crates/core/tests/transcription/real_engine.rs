//! The real loader without a model: a missing, corrupt or junk model.

use super::*;

#[test]
fn the_real_engine_reports_a_missing_or_corrupt_model() {
    let dir = tempfile::tempdir().unwrap();
    let err = SherpaLoader::new(dir.path()).load().err().unwrap();
    assert_eq!(
        (err.code, err.retryable),
        (error_code::MODEL_MISSING, false)
    );

    let spec = transcription_model();
    let model_dir = dir.path().join(&spec.id);
    std::fs::create_dir_all(&model_dir).unwrap();
    std::fs::write(model_dir.join("CORRUPT"), "encoder.weights\n").unwrap();
    let err = SherpaLoader::new(dir.path()).load().err().unwrap();
    assert_eq!(err.code, error_code::MODEL_CORRUPT);
}

#[test]
fn the_real_engine_rejects_files_that_are_not_a_model() {
    // A "ready" model whose files are junk: sherpa-onnx refuses it, and it says so.
    let dir = tempfile::tempdir().unwrap();
    let mut spec: ModelSpec = transcription_model();
    for file in &mut spec.files {
        file.size = 4;
    }
    let model_dir = dir.path().join(&spec.id);
    std::fs::create_dir_all(&model_dir).unwrap();
    let mut sums = String::new();
    for file in &spec.files {
        std::fs::write(model_dir.join(&file.name), b"junk").unwrap();
        sums.push_str(&format!("{}  {}\n", file.sha256, file.name));
    }
    std::fs::write(model_dir.join("SHA256SUMS"), sums).unwrap();
    let err = SherpaLoader::with_spec(dir.path(), spec)
        .load()
        .err()
        .unwrap();
    assert_eq!(err.code, error_code::MODEL_LOAD_FAILED);
}
