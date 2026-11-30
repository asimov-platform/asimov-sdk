// This is free and unencumbered software released into the public domain.

/// Where a keyring keeps its secrets: its users' secret keys and named
/// secrets.
///
/// Unless one is chosen, a keyring takes the backend that
/// `ASIMOV_KEYRING_BACKEND` names, or selects one as
/// [`Keyring::open`](crate::Keyring::open) describes. With the `builder`
/// feature, `Keyring::builder` chooses one instead, and the environment is
/// then not consulted: an application can so keep its secrets out of files,
/// whatever the environment says.
///
/// Available with the `std` feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KeyringBackend {
    /// The platform's own store: the Keychain on Apple platforms, the native
    /// credential store on Windows, and the Secret Service on Linux. Where it
    /// is unavailable, secret operations fail; files are never used instead.
    Native,

    /// Private, persistent files in the `.keyring` subdirectory of the state
    /// directory. They are not encrypted: only their being readable by their
    /// owner alone protects them.
    ///
    /// Available on Unix.
    #[cfg(unix)]
    File,
}
