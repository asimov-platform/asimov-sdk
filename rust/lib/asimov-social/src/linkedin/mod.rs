// This is free and unencumbered software released into the public domain.

//! Re-exports the types from `known_types_linkedin`, including
//! [`LinkedinHandle`] and [`LinkedinId`].
//!
//! Use those types for LinkedIn-specific data, or wrap the handle in
//! [`SocialHandle::Linkedin`](crate::SocialHandle::Linkedin) when working across
//! platforms. [`SocialHandle::linkedin`](crate::SocialHandle::linkedin) parses
//! a handle directly into the platform-tagged representation.
//!
//! Available with the `linkedin` feature, which is enabled by default.
//!
//! [`LinkedinHandle`]: crate::linkedin::LinkedinHandle
//! [`LinkedinId`]: crate::linkedin::LinkedinId

pub use known_types_linkedin::{LinkedinHandle, LinkedinId};
