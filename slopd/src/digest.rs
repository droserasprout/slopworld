//! Content identity shared by stores, caches and wire revisions.
use sha2::{Digest, Sha256};

/// SHA-256 as 64 lowercase hex digits. Stored hashes depend on this form.
pub(crate) fn sha256_hex(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
