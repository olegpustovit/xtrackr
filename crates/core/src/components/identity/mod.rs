//! Deterministic identity resolution: normalise, hash, merge, rehydrate.
mod hash;
mod normalize;
mod repository;

pub use hash::IdentifierHasher;
pub use normalize::{IdentifierKind, normalize_email, normalize_phone};
pub use repository::{Identity, IdentityError, Resolution, REHYDRATE_DAYS};
