use hmac::{Hmac, Mac};
use sha2::Sha256;

use super::IdentifierKind;

/// Keyed HMAC-SHA256 over kind and normalised value. The key is a server secret.
#[derive(Clone)]
pub struct IdentifierHasher {
    mac: Hmac<Sha256>,
}

impl IdentifierHasher {
    pub fn new(key: &[u8]) -> Self {
        Self {
            mac: Hmac::new_from_slice(key).expect("HMAC accepts keys of any length"),
        }
    }

    pub fn hash(&self, kind: IdentifierKind, normalized: &str) -> [u8; 32] {
        let mut mac = self.mac.clone();
        mac.update(&[kind as u8]);
        mac.update(normalized.as_bytes());
        mac.finalize().into_bytes().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_digest_and_domain_separation() {
        let hasher = IdentifierHasher::new(b"test-key");
        let input = "ada@example.com";
        let email = hasher.hash(IdentifierKind::Email, input);
        assert_eq!(
            email,
            [
                45, 253, 70, 36, 124, 160, 218, 128, 140, 155, 202, 93, 27, 62, 84, 83, 23, 62,
                191, 137, 31, 139, 129, 186, 182, 187, 112, 167, 137, 204, 75, 17
            ]
        );
        assert_ne!(email, hasher.hash(IdentifierKind::Phone, input));
        assert_ne!(
            email,
            IdentifierHasher::new(b"other-key").hash(IdentifierKind::Email, input)
        );
    }
}
