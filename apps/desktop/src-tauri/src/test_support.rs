//! Helpers shared by the shell's unit tests.

use tempfile::TempDir;
use trama_core::storage::Library;

/// A new library in a temporary folder. The folder is deleted when the returned
/// `TempDir` is dropped, so keep it for as long as the library is used.
pub(crate) fn test_library() -> (TempDir, Library) {
    let dir = TempDir::new().unwrap();
    let library = Library::open(dir.path()).unwrap();
    (dir, library)
}
