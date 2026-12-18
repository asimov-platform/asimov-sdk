// This is free and unencumbered software released into the public domain.

//! Re-exports the types from `known_types_luma`, including
//! [`LumaHandle`] and [`LumaId`].
//!
//! Use those types for Luma-specific data, or wrap the handle in
//! [`SocialHandle::Luma`](crate::SocialHandle::Luma) when working across
//! platforms. [`SocialHandle::luma`](crate::SocialHandle::luma) parses
//! a handle directly into the platform-tagged representation.
//!
//! Available with the `luma` feature, which is enabled by default.
//!
//! [`LumaHandle`]: crate::luma::LumaHandle
//! [`LumaId`]: crate::luma::LumaId

pub use known_types_luma::{LumaHandle, LumaId};
