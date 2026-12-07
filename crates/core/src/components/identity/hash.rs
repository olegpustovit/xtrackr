use super::IdentifierKind;

/// Keyed HMAC-SHA256 over kind and normalised value. The key is a server secret.
#[derive(Clone)]
pub struct IdentifierHasher {
    key: Vec<u8>,
}

impl IdentifierHasher {
    pub fn new(key: &[u8]) -> Self {
        Self { key: key.to_vec() }
    }
    pub fn hash(&self, kind: IdentifierKind, normalized: &str) -> [u8; 32] {
        todo!("{:?} {kind:?} {normalized}", self.key.len())
    }
}
