pub mod asr;
pub mod cost;
pub mod downloader;
pub mod error;
pub mod llm;
pub mod media;
pub mod models;
pub mod pipeline;
pub mod storage;
pub mod subtitle;
pub mod system;

pub use asr::*;
pub use cost::*;
pub use downloader::*;
pub use error::{sanitize_secret_text, CoreError, CoreErrorPayload, CoreResult};
pub use llm::*;
pub use media::*;
pub use models::*;
pub use pipeline::*;
pub use storage::*;
pub use subtitle::*;
pub use system::*;
pub use tokio_util::sync::CancellationToken;

/// Computes lowercase hexadecimal SHA-256 digest for arbitrary bytes.
pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};

    let digest = Sha256::digest(data);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_hex_computes_known_digest_and_cancellation_token_is_exported() {
        assert_eq!(
            sha256_hex(b"hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        let token = CancellationToken::new();
        assert!(!token.is_cancelled());
        token.cancel();
        assert!(token.is_cancelled());
    }
}
