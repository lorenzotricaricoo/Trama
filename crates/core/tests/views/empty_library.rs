//! Every payload of the screens on a library with nothing in it.

use super::*;

#[test]
fn an_empty_library_is_pinned() {
    let dir = tempfile::TempDir::new().unwrap();
    let b = builder(&dir);
    let me = b.library.me().unwrap().id;
    let now = b.library.now();
    let f = Fixture {
        names: HashMap::from([(me, "me".to_owned())]),
        ids: HashMap::from([("me", me)]),
        library: b.library,
        _dir: dir,
        now,
    };
    let payloads = payloads(&f, &[], &["me"], &[]);
    let golden =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/views_empty.json");
    check_golden(&golden, payloads);
}
