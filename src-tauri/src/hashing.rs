// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Small checksum helpers shared by pack and model downloads.

use std::io::Read;
use std::path::Path;

use sha1::Sha1;
use sha2::{Digest, Sha256};

fn digest_file<D: Digest>(path: &Path, prefix: &[u8]) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut hash = D::new();
    hash.update(prefix);
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    Ok(hex::encode(hash.finalize()))
}

/// SHA-256 of a file on disk, hex-encoded.
pub(crate) fn sha256_file(path: &Path) -> Result<String, String> {
    digest_file::<Sha256>(path, b"")
}

/// Git's object id for a file: SHA-1 over `blob <length>\0` followed by the
/// content. Hugging Face stores files that are not LFS as git blobs and
/// reports this id as `blobId`, so a download that predates the file manifest
/// can still be checked byte-for-byte without a content SHA-256.
pub(crate) fn git_blob_sha1_file(path: &Path) -> Result<String, String> {
    let length = std::fs::metadata(path)
        .map_err(|error| error.to_string())?
        .len();
    digest_file::<Sha1>(path, format!("blob {length}\0").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_blob_hash_matches_the_known_vector() {
        let dir = std::env::temp_dir().join(format!("flashcat-hash-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("value.txt");
        std::fs::write(&path, b"test content\n").unwrap();
        assert_eq!(
            git_blob_sha1_file(&path).unwrap(),
            "d670460b4b4aece5915caf5c68d12f560a9fe3e4"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
