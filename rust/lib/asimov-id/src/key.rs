// This is free and unencumbered software released into the public domain.

use core::ops::RangeInclusive;

pub const PUBLIC_KEY_PREFIX: &str = "ⒶY";

/// What a public key's IRI begins with: the `asimov` scheme, whose
/// authority is then the key in Base58.
pub const PUBLIC_KEY_IRI_PREFIX: &str = "asimov://";

pub const PUBLIC_KEY_LEN_MIN: usize = 3 + 1 + 32; // "ⒶY"
pub const PUBLIC_KEY_LEN_MAX: usize = 3 + 1 + 44;
pub const PUBLIC_KEY_LEN: RangeInclusive<usize> = PUBLIC_KEY_LEN_MIN..=PUBLIC_KEY_LEN_MAX;

#[deprecated(since = "25.3", note = "use `PublicKey` instead")]
pub type Key = crate::PublicKey; // TODO: remove in 26.0
