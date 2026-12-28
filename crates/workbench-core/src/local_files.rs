//! The local file system as a storage provider (desktop builds).

use std::path::PathBuf;

use workbench_api as api;

/// Keys are paths. Each operation runs on `blocking`'s thread pool, so a slow
/// disk holds up neither the UI thread nor the async executor's workers.
pub(crate) struct LocalFiles;

impl api::StorageProvider for LocalFiles {
    fn label(&self) -> &str {
        "Local files"
    }

    fn read(&self, key: &str) -> api::StorageFuture<Vec<u8>> {
        let path = PathBuf::from(key);
        Box::pin(blocking::unblock(move || {
            std::fs::read(path).map_err(|e| e.to_string())
        }))
    }

    fn write(&self, key: &str, bytes: Vec<u8>) -> api::StorageFuture<()> {
        let path = PathBuf::from(key);
        Box::pin(blocking::unblock(move || {
            product_kit::atomic_write(&path, &bytes).map_err(|e| e.to_string())
        }))
    }

    fn inspect(&self, key: &str) -> api::StorageFuture<Option<api::FileStamp>> {
        let path = PathBuf::from(key);
        Box::pin(blocking::unblock(move || match std::fs::metadata(&path) {
            Ok(meta) => Ok(api::FileStamp::from_metadata(&meta)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }))
    }

    fn digest(&self, key: &str) -> api::StorageFuture<[u8; 32]> {
        let path = PathBuf::from(key);
        Box::pin(blocking::unblock(move || {
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            Ok(product_kit::storage::sha256(&bytes))
        }))
    }
}
