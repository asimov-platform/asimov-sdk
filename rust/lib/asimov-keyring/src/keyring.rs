// This is free and unencumbered software released into the public domain.

#![cfg(feature = "std")]

use super::{KeyringBackend, KeyringError, store::Store};
use alloc::{
    string::{String, ToString},
    sync::Arc,
};
use asimov_core::crates::cap_std::{self, fs::Dir};
use asimov_directory::fs::StateDirectory;
use asimov_id::PublicKey;
use iroh_base::SecretKey;
use secrecy::{
    SecretString,
    zeroize::{Zeroize, Zeroizing},
};
use std::{io::Write, path::PathBuf, sync::Mutex};

/// Service name used to identify ASIMOV secret-key entries in the keyring store.
///
/// A named secret's entry has the service `sh.asimov/<name>`. A keyring has
/// this service unless `Keyring::builder` names another.
pub const KEYRING_SERVICE: &str = "sh.asimov";

/// Stores user secret keys in a selected backend and public keys in local files.
///
/// Secret keys are indexed by the keyring's service, which is
/// [`KEYRING_SERVICE`] by default, and a user name. Public keys are stored as
/// text in the `keyring` subdirectory of the state directory, which is the
/// ASIMOV home state directory by default. With the `builder` feature,
/// `Keyring::builder` sets either, and may choose the backend.
/// User names must be portable, single filename components; invalid
/// names return [`KeyringError::InvalidUser`] before any backend or file access.
/// Reads cannot follow symlinks outside the opened cache directory, and atomic
/// writes replace the named entry rather than following its symlink target.
///
/// The secret-key backend is opened only for initialization or secret-key
/// operations. Public-key reads use only local files. Handles own an opened
/// backend through a shared guard; the last handle releases it. Secret-key
/// operations for the same user and backend instance are serialized within
/// this process, including cache publication and rollback. Direct backend
/// access and other processes are outside this coordination for native stores.
/// The file backend also locks secret-key operations across processes.
/// Operations return [`KeyringError::LockPoisoned`] if a coordination lock
/// cannot be acquired because a previous holder panicked.
///
/// The same backend also holds named secrets: text such as passwords and
/// tokens, kept beside a user's secret key under a name of the caller's
/// choosing. See [`Self::set_secret`]. They have no public part and no cache
/// file, and never affect the user's keys. [`Self::has_secret`] tells whether
/// one exists without reading it.
///
/// Available with the `std` feature.
#[derive(Clone)]
pub struct Keyring {
    // Retained only to locate fixtures; production I/O uses the directory handle.
    #[cfg(test)]
    path: PathBuf,
    directory: Arc<Dir>,
    service: Arc<str>,
    store: Arc<Mutex<StoreState>>,
}

enum StoreState {
    // The state directory, and the backend chosen, if any.
    Unopened(Dir, Option<KeyringBackend>),
    Open(Arc<Store>),
}

#[cfg(feature = "builder")]
#[bon::bon]
impl Keyring {
    /// Opens a keyring with a state directory, service, or backend of the
    /// caller's choosing.
    ///
    /// Every option has a default, so `Keyring::builder().build()` is
    /// [`Self::open`]. An application that embeds ASIMOV sets them to keep
    /// its keys and secrets apart from the user's own ASIMOV installation:
    ///
    /// ```no_run
    /// # use asimov_keyring::{Keyring, KeyringBackend};
    /// let keyring = Keyring::builder()
    ///     .directory("/var/lib/example")
    ///     .service("com.example")
    ///     .backend(KeyringBackend::Native)
    ///     .build()?;
    /// # Ok::<(), asimov_keyring::KeyringError>(())
    /// ```
    ///
    /// A state directory serves one service: neither its public-key files nor
    /// the file backend's secrets carry the service. On a platform backend,
    /// keyrings of one service share their entries whatever their directories.
    ///
    /// # Errors
    ///
    /// Returns [`KeyringError::InvalidService`] before any file access, or an
    /// error if the state directory cannot be located, created, or opened, or
    /// a coordination lock has been poisoned. Without a given store, backend
    /// configuration and access errors are deferred as [`Self::open`] defers
    /// them.
    ///
    /// Available with the `builder` feature.
    #[builder]
    pub fn builder(
        /// The state directory, created if needed. Public keys are kept in
        /// its `keyring` subdirectory, and the file backend's secrets in
        /// `.keyring`. Defaults to the ASIMOV home state directory.
        #[builder(into)]
        directory: Option<PathBuf>,
        /// The service that identifies the keyring's entries in the backend:
        /// a portable, single filename component, as user names must be.
        /// Defaults to [`KEYRING_SERVICE`].
        #[builder(into)]
        service: Option<String>,
        /// The kind of backend that holds the secrets. A backend chosen here
        /// is used whatever `ASIMOV_KEYRING_BACKEND` says, and never falls
        /// back to another. Defaults to the one that the environment names,
        /// or that is selected as [`Self::open`] describes. Not consulted if
        /// a `store` is given.
        backend: Option<KeyringBackend>,
        /// The backend that holds the secrets, shared and kept alive as
        /// [`Self::with_store`] describes. Defaults to the platform's,
        /// selected as [`Self::open`] describes.
        store: Option<Arc<keyring_core::CredentialStore>>,
    ) -> Result<Self, KeyringError> {
        Self::open_with(directory, service, backend, store)
    }
}

impl Keyring {
    /// Returns the current operating-system user's locally stored public key.
    ///
    /// Uses `"default"` as the user name if the operating-system user name cannot
    /// be obtained. Uses [`Self::ensure_public_key`] to initialize a missing
    /// identity. An existing public key never requires opening or reading the
    /// secret-key backend, even if that backend is locked or unavailable.
    ///
    /// # Errors
    ///
    /// Returns an error if reading the public-key file or initializing a missing
    /// identity fails. Malformed or unreadable files are reported without
    /// accessing the secret-key backend.
    pub fn my_public_key() -> Result<PublicKey, KeyringError> {
        let mut keyring = Keyring::open()?;
        let user = whoami::username().unwrap_or_else(|_| "default".to_string());
        keyring.ensure_public_key(&user)
    }

    /// Opens the public-key directory, creating it if necessary.
    ///
    /// Defers secret-key backend selection and opening until initialization or
    /// an explicit secret-key operation; reading public keys needs only files.
    ///
    /// Uses the native Keychain store on Apple platforms, the native Windows
    /// store on Windows, and the Secret Service on Linux. Other platforms use
    /// the mock store. Overlapping native handles reuse the backend. Does not
    /// read or change the process-wide `keyring_core` default store.
    /// By default on Linux, reuses an existing file store or selects one if no
    /// Secret Service is available, including in Docker containers.
    /// On Unix, `ASIMOV_KEYRING_BACKEND=file` selects private, persistent files
    /// explicitly; `native` forces the platform backend without fallback.
    /// See the [crate documentation](crate) for storage and deployment.
    /// With the `builder` feature, `Keyring::builder` opens a keyring
    /// elsewhere, with another service, or with a backend of its choosing.
    ///
    /// # Errors
    ///
    /// Returns an error if locating or opening the public-key directory fails.
    /// Backend configuration and access errors are deferred to secret-key
    /// operations. Unrecognized backend names never select a fallback store.
    pub fn open() -> Result<Self, KeyringError> {
        Self::open_with(None, None, None, None)
    }

    // Opens a keyring, taking the default for each option that is `None`.
    fn open_with(
        directory: Option<PathBuf>,
        service: Option<String>,
        backend: Option<KeyringBackend>,
        store: Option<Arc<keyring_core::CredentialStore>>,
    ) -> Result<Self, KeyringError> {
        let service = service.as_deref().unwrap_or(KEYRING_SERVICE);
        asimov_core::validate_filename_component(service).map_err(KeyringError::InvalidService)?;
        let path = match directory {
            Some(path) => {
                std::fs::create_dir_all(&path)?;
                path
            },
            None => StateDirectory::home()?.as_str().into(),
        };
        let root = Dir::open_ambient_dir(&path, cap_std::ambient_authority())?;
        root.create_dir_all("keyring")?;
        let directory = Arc::new(root.open_dir("keyring")?);
        let store = match store {
            Some(backend) => StoreState::Open(Store::shared(backend)?),
            None => StoreState::Unopened(root, backend),
        };
        Ok(Self {
            #[cfg(test)]
            path: path.join("keyring"),
            directory,
            service: service.into(),
            store: Arc::new(Mutex::new(store)),
        })
    }

    /// Opens a handle with an explicit backend and public-key cache directory.
    ///
    /// Handles supplied clones of the same backend [`Arc`] share coordination.
    /// Distinct backend instances are independent. Creates the directory if
    /// needed, without changing the `keyring_core` default store. The backend
    /// remains alive while any handle or caller retains ownership.
    /// The supplied path selects the trusted cache root. Its opened directory
    /// handle is retained, so later path/symlink replacement cannot redirect I/O.
    ///
    /// # Errors
    ///
    /// Returns an error if the cache directory cannot be created or a
    /// coordination lock has been poisoned.
    pub fn with_store(
        path: impl Into<PathBuf>,
        backend: Arc<keyring_core::CredentialStore>,
    ) -> Result<Self, KeyringError> {
        let path = path.into();
        std::fs::create_dir_all(&path)?;
        let directory = Arc::new(Dir::open_ambient_dir(&path, cap_std::ambient_authority())?);
        Ok(Self {
            #[cfg(test)]
            path,
            directory,
            service: KEYRING_SERVICE.into(),
            store: Arc::new(Mutex::new(StoreState::Open(Store::shared(backend)?))),
        })
    }

    fn store(&self) -> Result<Arc<Store>, KeyringError> {
        let mut state = self.store.lock().map_err(|_| KeyringError::LockPoisoned)?;
        let store = match &*state {
            StoreState::Open(store) => return Ok(store.clone()),
            StoreState::Unopened(root, backend) => {
                Store::configured(root, &self.service, *backend)?
            },
        };
        *state = StoreState::Open(store.clone());
        Ok(store)
    }

    // Serializes secret-key operations across processes, as backends other than
    // the file store have no lock of their own. User names may begin with a dot,
    // so no lock file inside the directory is collision-free; lock it instead.
    #[cfg(unix)]
    fn lock_directory(&self) -> Result<std::fs::File, KeyringError> {
        let directory = self.directory.open(".")?.into_std();
        directory.lock()?;
        Ok(directory)
    }

    #[cfg(not(unix))]
    fn lock_directory(&self) -> Result<(), KeyringError> {
        Ok(())
    }

    /// Consumes this handle without deleting keys or affecting other handles.
    ///
    /// Equivalent to dropping it. Currently always returns `Ok(())`.
    pub fn close(self) -> Result<(), KeyringError> {
        drop(self);
        Ok(())
    }

    /// Reads a user's public key from its local file.
    ///
    /// Trims surrounding whitespace before parsing. Returns `Ok(None)` when
    /// the file does not exist; does not consult the secret-key store.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be read for a reason other than a
    /// missing file, or its contents cannot be parsed as a public key.
    pub fn get_public_key(&self, user: &str) -> Result<Option<PublicKey>, KeyringError> {
        asimov_core::validate_filename_component(user)?;
        self.read_public_key(user)
    }

    /// Returns a local public key, initializing the identity if its file is absent.
    ///
    /// An existing file is read without opening or consulting the secret-key
    /// backend. If absent, uses [`Self::ensure_secret_key`] to create the key
    /// pair or recover its public key from an existing secret. A public-key
    /// lookup never checks whether an existing file matches the stored secret;
    /// [`Self::ensure_secret_key`] repairs stale or malformed public keys.
    ///
    /// # Errors
    ///
    /// Returns file read/parse errors without accessing the backend. If the
    /// file is absent, also returns errors from [`Self::ensure_secret_key`].
    pub fn ensure_public_key(&mut self, user: &str) -> Result<PublicKey, KeyringError> {
        if let Some(public_key) = self.get_public_key(user)? {
            return Ok(public_key);
        }
        self.ensure_secret_key(user)
            .map(|secret| secret.public().into())
    }

    // Publication is atomic, so public-only readers need no secret-store lock.
    fn read_public_key(&self, user: &str) -> Result<Option<PublicKey>, KeyringError> {
        match self.directory.read_to_string(user) {
            Ok(encoded_pk) => Ok(Some(encoded_pk.trim().parse()?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Retrieves a user's secret key from this handle's backend.
    ///
    /// Returns `Ok(None)` when no entry exists for the keyring's service and
    /// `user`. Temporary secret-byte buffers are zeroized on success and error.
    ///
    /// # Errors
    ///
    /// Returns an error if the keyring entry cannot be accessed or read, or
    /// [`KeyringError::CorruptSecret`] if it is not exactly 32 bytes long.
    pub fn get_secret_key(&self, user: &str) -> Result<Option<SecretKey>, KeyringError> {
        asimov_core::validate_filename_component(user)?;
        let store = self.store()?;
        let lock = store.user_lock(user)?;
        let _guard = lock.lock().map_err(|_| KeyringError::LockPoisoned)?;
        let _directory_lock = self.lock_directory()?;
        let _file_lock = store.file_lock(user)?;
        self.read_secret_key(user)
    }

    fn read_secret_key(&self, user: &str) -> Result<Option<SecretKey>, KeyringError> {
        let store = self.store()?;
        match store.entry(&self.service, user)?.get_secret() {
            Ok(secret) => store.secret_key(&Zeroizing::new(secret)).map(Some),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Returns a user's existing secret key, or generates and stores a key pair.
    ///
    /// Atomically repairs a missing, stale, or malformed public-key cache from
    /// the stored secret. A matching cache is left untouched. If no secret
    /// exists, delegates to [`Self::rekey`].
    ///
    /// # Errors
    ///
    /// Returns an error if retrieving the secret, repairing the cache, or
    /// storing a new key pair fails, including [`KeyringError::CorruptSecret`]
    /// for a stored secret that is not exactly 32 bytes long. A cache repair
    /// failure never changes the stored secret; retry after fixing the cache.
    pub fn ensure_secret_key(&mut self, user: &str) -> Result<SecretKey, KeyringError> {
        asimov_core::validate_filename_component(user)?;
        let store = self.store()?;
        let lock = store.user_lock(user)?;
        let _guard = lock.lock().map_err(|_| KeyringError::LockPoisoned)?;
        let _directory_lock = self.lock_directory()?;
        let _file_lock = store.file_lock(user)?;
        match self.read_secret_key(user)? {
            Some(secret_key) => {
                self.repair_public_key(user, secret_key.public().into())?;
                Ok(secret_key)
            },
            None => self
                .replace_key_pair(user)
                .map(|(secret_key, _)| secret_key),
        }
    }

    /// Generates and stores a new key pair, replacing any existing keys for `user`.
    ///
    /// Returns the secret key followed by its public key. Stages and syncs the
    /// public-key file before changing the secret, then atomically publishes
    /// the cache. Holds the shared user's lock through publication or rollback.
    ///
    /// # Errors
    ///
    /// Returns an error if accessing storage or storing either key fails. If
    /// publishing the cache fails, restores the previous secret (or removes a
    /// newly created entry). If rollback also fails, returns
    /// [`KeyringError::RekeyRollbackFailed`]. After an interrupted rekey, use
    /// [`Self::ensure_secret_key`] to repair the cache from the stored secret.
    pub fn rekey(&mut self, user: &str) -> Result<(SecretKey, PublicKey), KeyringError> {
        asimov_core::validate_filename_component(user)?;
        let store = self.store()?;
        let lock = store.user_lock(user)?;
        let _guard = lock.lock().map_err(|_| KeyringError::LockPoisoned)?;
        let _directory_lock = self.lock_directory()?;
        let _file_lock = store.file_lock(user)?;
        self.replace_key_pair(user)
    }

    fn replace_key_pair(&self, user: &str) -> Result<(SecretKey, PublicKey), KeyringError> {
        let store = self.store()?;
        let entry = store.entry(&self.service, user)?;
        let previous_secret = match entry.get_secret() {
            Ok(secret) => Some(Zeroizing::new(secret)),
            Err(keyring_core::Error::NoEntry) => None,
            Err(error) => return Err(error.into()),
        };
        let secret_key = SecretKey::generate();
        let public_key = secret_key.public().into();
        let staged = self.stage_public_key(public_key)?;
        store.set_secret_key(&entry, &secret_key)?;
        if let Err(error) = staged.replace(user) {
            let rollback = match previous_secret {
                Some(secret) => entry.set_secret(secret.as_slice()),
                None => entry.delete_credential(),
            };
            return Err(match rollback {
                Ok(()) => error.into(),
                Err(rollback_error) => KeyringError::RekeyRollbackFailed {
                    cache_error: error,
                    rollback_error,
                },
            });
        }
        Ok((secret_key, public_key))
    }

    fn repair_public_key(&self, user: &str, public_key: PublicKey) -> Result<(), KeyringError> {
        match self.read_public_key(user) {
            Ok(Some(cached)) if cached == public_key => return Ok(()),
            Ok(_) | Err(KeyringError::KeyError(_)) => {},
            Err(KeyringError::IoError(error))
                if error.kind() == std::io::ErrorKind::InvalidData => {},
            Err(error) => return Err(error),
        }
        self.stage_public_key(public_key)?.replace(user)?;
        Ok(())
    }

    fn stage_public_key(
        &self,
        public_key: PublicKey,
    ) -> Result<cap_tempfile::TempFile<'_>, std::io::Error> {
        let mut file = cap_tempfile::TempFile::new(&self.directory)?;
        #[cfg(unix)]
        {
            use cap_std::fs::{Permissions, PermissionsExt};
            file.as_file()
                .set_permissions(Permissions::from_mode(0o600))?;
        }
        writeln!(file, "{public_key}")?;
        file.as_file().sync_all()?;
        Ok(file)
    }

    /// Retrieves a user's named secret from this handle's backend.
    ///
    /// Returns `Ok(None)` when the user has no secret of that name.
    ///
    /// # Errors
    ///
    /// Returns [`KeyringError::InvalidUser`] or [`KeyringError::InvalidName`]
    /// before any backend access, an error if the entry cannot be accessed or
    /// read, or [`KeyringError::CorruptNamedSecret`] if it does not hold text.
    pub fn get_secret(&self, user: &str, name: &str) -> Result<Option<SecretString>, KeyringError> {
        match self.secret_entry(user, name)?.get_password() {
            Ok(secret) => Ok(Some(SecretString::from(secret))),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            // The error carries the stored bytes, which must go no further.
            Err(keyring_core::Error::BadEncoding(mut secret)) => {
                secret.zeroize();
                Err(KeyringError::CorruptNamedSecret)
            },
            Err(error) => Err(error.into()),
        }
    }

    /// Returns whether a user has a named secret, without reading it.
    ///
    /// The secret is never returned, and on the macOS keychain not even read:
    /// that keychain may ask the user for leave before it releases a secret,
    /// but not before it says that it holds one. A secret that is not text
    /// counts as one, though [`Self::get_secret`] reports it as corrupt.
    ///
    /// # Errors
    ///
    /// Returns [`KeyringError::InvalidUser`] or [`KeyringError::InvalidName`]
    /// before any backend access, or an error if the backend cannot be asked.
    pub fn has_secret(&self, user: &str, name: &str) -> Result<bool, KeyringError> {
        validate_secret(user, name)?;
        Ok(self.store()?.has_secret(&self.service, user, name)?)
    }

    /// Stores a named secret for a user, replacing any that has the name.
    ///
    /// A secret is text, such as a password or a token. It is stored as the
    /// platform stores text, not encoded further, so the platform's own
    /// keychain application shows it as it is. Its entry there has the
    /// service `<service>/<name>`, which is `sh.asimov/<name>` by default,
    /// and the user as account. The file backend keeps it in
    /// `.keyring/<user>/secrets/<name>`, replaced atomically.
    ///
    /// Names must be portable, single filename components, as user names must.
    /// A user's secrets are independent of each other and of the user's keys:
    /// [`Self::rekey`] leaves them alone. Native stores may limit a secret's
    /// length.
    ///
    /// # Errors
    ///
    /// Returns [`KeyringError::InvalidUser`] or [`KeyringError::InvalidName`]
    /// before any backend access, or an error if the entry cannot be accessed
    /// or written.
    pub fn set_secret(&mut self, user: &str, name: &str, secret: &str) -> Result<(), KeyringError> {
        self.secret_entry(user, name)?.set_password(secret)?;
        Ok(())
    }

    /// Deletes a user's named secret, and returns whether there was one.
    ///
    /// # Errors
    ///
    /// Returns [`KeyringError::InvalidUser`] or [`KeyringError::InvalidName`]
    /// before any backend access, or an error if the entry cannot be accessed
    /// or deleted.
    pub fn delete_secret(&mut self, user: &str, name: &str) -> Result<bool, KeyringError> {
        match self.secret_entry(user, name)?.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring_core::Error::NoEntry) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    // Each operation on a named secret is one backend call, which the backend
    // makes atomic, so they take none of the locks that key pairs need.
    fn secret_entry(&self, user: &str, name: &str) -> Result<keyring_core::Entry, KeyringError> {
        validate_secret(user, name)?;
        Ok(self.store()?.secret_entry(&self.service, user, name)?)
    }
}

// The user is checked first, and reported as such.
fn validate_secret(user: &str, name: &str) -> Result<(), KeyringError> {
    asimov_core::validate_filename_component(user)?;
    asimov_core::validate_filename_component(name).map_err(KeyringError::InvalidName)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_keyring(test: impl FnOnce(&mut Keyring)) {
        let directory = tempfile::tempdir().unwrap();
        let mut keyring =
            Keyring::with_store(directory.path(), keyring_core::mock::Store::new().unwrap())
                .unwrap();
        test(&mut keyring);
    }

    #[test]
    fn stored_secrets_require_exact_length() {
        with_keyring(|keyring| {
            let user = "secret-length-test";
            let entry = keyring
                .store()
                .unwrap()
                .entry(KEYRING_SERVICE, user)
                .unwrap();
            assert!(keyring.get_secret_key(user).unwrap().is_none());

            for length in [0, 1, 31, 33, 64] {
                let secret = Zeroizing::new(alloc::vec![42; length]);
                entry.set_secret(secret.as_slice()).unwrap();
                assert!(matches!(
                    keyring.get_secret_key(user),
                    Err(KeyringError::CorruptSecret { length: actual }) if actual == length
                ));
                assert!(matches!(
                    keyring.ensure_secret_key(user),
                    Err(KeyringError::CorruptSecret { length: actual }) if actual == length
                ));
                // Corruption must not be treated as absence and replaced by rekeying.
                let stored = Zeroizing::new(entry.get_secret().unwrap());
                assert_eq!(stored.as_slice(), secret.as_slice());
            }

            for byte in [0, 42, 255] {
                let secret = Zeroizing::new([byte; 32]);
                entry.set_secret(secret.as_slice()).unwrap();
                let key = keyring.get_secret_key(user).unwrap().unwrap();
                let actual = Zeroizing::new(key.to_bytes());
                assert_eq!(*actual, *secret);
                assert_eq!(
                    keyring.ensure_secret_key(user).unwrap().public(),
                    key.public()
                );
            }

            entry.delete_credential().unwrap();
            assert!(keyring.get_secret_key(user).unwrap().is_none());
        });
    }

    fn store_secret(keyring: &Keyring, user: &str) -> SecretKey {
        let secret = Zeroizing::new([42; 32]);
        keyring
            .store()
            .unwrap()
            .entry(KEYRING_SERVICE, user)
            .unwrap()
            .set_secret(secret.as_slice())
            .unwrap();
        SecretKey::from_bytes(&secret)
    }

    #[test]
    fn public_key_lookups_do_not_read_secrets() {
        with_keyring(|keyring| {
            let user = "public-only";
            let secret = store_secret(keyring, user);
            // Even a stale but valid public key must not trigger a secret read.
            let cached: PublicKey = SecretKey::from_bytes(&[7; 32]).public().into();
            let contents = alloc::format!("  {cached}\n\n");
            std::fs::write(keyring.path.join(user), &contents).unwrap();
            let entry = keyring
                .store()
                .unwrap()
                .entry(KEYRING_SERVICE, user)
                .unwrap();
            let mock: &keyring_core::mock::Cred = entry.as_any().downcast_ref().unwrap();
            mock.set_error(keyring_core::Error::NoStorageAccess(
                alloc::boxed::Box::new(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
            ));

            for _ in 0..2 {
                assert_eq!(keyring.get_public_key(user).unwrap(), Some(cached));
                assert_eq!(keyring.ensure_public_key(user).unwrap(), cached);
            }
            assert_eq!(
                std::fs::read_to_string(keyring.path.join(user)).unwrap(),
                contents
            );
            // Only the explicit secret request consumes the injected denial.
            assert!(matches!(
                keyring.get_secret_key(user),
                Err(KeyringError::KeyringError(
                    keyring_core::Error::NoStorageAccess(_)
                ))
            ));
            assert_eq!(
                keyring.ensure_secret_key(user).unwrap().public(),
                secret.public()
            );
            assert_eq!(
                keyring.get_public_key(user).unwrap(),
                Some(secret.public().into())
            );
        });
    }

    #[test]
    fn public_key_initialization_stores_or_recovers_identity() {
        with_keyring(|keyring| {
            let user = "initialize-public";
            let public = keyring.ensure_public_key(user).unwrap();
            let secret = keyring.get_secret_key(user).unwrap().unwrap();
            assert_eq!(public, secret.public().into());
            assert_eq!(keyring.get_public_key(user).unwrap(), Some(public));

            // Losing the public file must not rotate an existing secret.
            std::fs::remove_file(keyring.path.join(user)).unwrap();
            assert_eq!(keyring.ensure_public_key(user).unwrap(), public);
            assert_eq!(keyring.get_public_key(user).unwrap(), Some(public));
        });
    }

    #[test]
    fn invalid_public_key_files_do_not_trigger_secret_reads() {
        with_keyring(|keyring| {
            let user = "invalid-public";
            let secret = store_secret(keyring, user);
            let entry = keyring
                .store()
                .unwrap()
                .entry(KEYRING_SERVICE, user)
                .unwrap();
            let mock: &keyring_core::mock::Cred = entry.as_any().downcast_ref().unwrap();
            mock.set_error(keyring_core::Error::Invalid(
                "test".into(),
                "no access".into(),
            ));
            let path = keyring.path.join(user);

            std::fs::write(&path, "bad key").unwrap();
            assert!(matches!(
                keyring.ensure_public_key(user),
                Err(KeyringError::KeyError(_))
            ));
            std::fs::write(&path, [255]).unwrap();
            assert!(matches!(
                keyring.ensure_public_key(user),
                Err(KeyringError::IoError(_))
            ));
            std::fs::remove_file(&path).unwrap();
            std::fs::create_dir(&path).unwrap();
            assert!(matches!(
                keyring.ensure_public_key(user),
                Err(KeyringError::IoError(_))
            ));
            std::fs::remove_dir(&path).unwrap();

            assert!(matches!(
                keyring.get_secret_key(user),
                Err(KeyringError::KeyringError(_))
            ));
            assert_eq!(
                keyring.ensure_secret_key(user).unwrap().public(),
                secret.public()
            );
        });
    }

    #[test]
    fn missing_stale_and_malformed_caches_preserve_identity() {
        with_keyring(|keyring| {
            let user = "cache-test";
            let secret = store_secret(keyring, user);
            let expected: PublicKey = secret.public().into();
            let stale: PublicKey = SecretKey::from_bytes(&[7; 32]).public().into();
            let stale = stale.to_string();

            for cached in [
                None,
                Some(stale.as_bytes()),
                Some(b"bad key"),
                Some(&[255][..]),
            ] {
                let path = keyring.path.join(user);
                if let Some(bytes) = cached {
                    std::fs::write(&path, bytes).unwrap();
                }
                assert_eq!(
                    keyring.ensure_secret_key(user).unwrap().public(),
                    secret.public()
                );
                assert_eq!(
                    keyring.get_secret_key(user).unwrap().unwrap().public(),
                    secret.public()
                );
                assert_eq!(keyring.get_public_key(user).unwrap(), Some(expected));
                assert_eq!(
                    std::fs::read_to_string(path).unwrap(),
                    alloc::format!("{expected}\n")
                );
                assert_eq!(std::fs::read_dir(&keyring.path).unwrap().count(), 1);
            }
        });
    }

    #[test]
    fn matching_cache_is_not_rewritten() {
        with_keyring(|keyring| {
            let user = "matching-cache";
            let secret = store_secret(keyring, user);
            let expected: PublicKey = secret.public().into();
            let contents = alloc::format!("  {expected}\n\n");
            let path = keyring.path.join(user);
            std::fs::write(&path, &contents).unwrap();
            keyring.ensure_secret_key(user).unwrap();
            assert_eq!(std::fs::read_to_string(path).unwrap(), contents);
        });
    }

    #[test]
    fn stale_cache_is_replaced_atomically() {
        with_keyring(|keyring| {
            use std::io::Read;

            let user = "atomic-cache";
            let secret = store_secret(keyring, user);
            let expected: PublicKey = secret.public().into();
            let path = keyring.path.join(user);
            std::fs::write(&path, "stale cache").unwrap();
            let mut old_file = std::fs::File::open(&path).unwrap();
            keyring.ensure_secret_key(user).unwrap();
            let mut old_contents = alloc::string::String::new();
            old_file.read_to_string(&mut old_contents).unwrap();
            assert_eq!(old_contents, "stale cache");
            assert_eq!(keyring.get_public_key(user).unwrap(), Some(expected));
        });
    }

    #[test]
    fn unwritable_cache_preserves_secret_and_can_be_retried() {
        with_keyring(|keyring| {
            let user = "blocked-cache";
            let secret = store_secret(keyring, user);
            let blocked = keyring.path.join(user);
            std::fs::create_dir(&blocked).unwrap();
            assert!(matches!(
                keyring.ensure_secret_key(user),
                Err(KeyringError::IoError(_))
            ));
            assert!(matches!(keyring.rekey(user), Err(KeyringError::IoError(_))));
            assert_eq!(
                keyring.get_secret_key(user).unwrap().unwrap().public(),
                secret.public()
            );
            std::fs::remove_dir(blocked).unwrap();
            assert_eq!(
                keyring.ensure_secret_key(user).unwrap().public(),
                secret.public()
            );
            assert_eq!(
                keyring.get_public_key(user).unwrap(),
                Some(secret.public().into())
            );
        });
    }

    #[test]
    fn failed_rekey_publication_restores_the_previous_entry() {
        with_keyring(|keyring| {
            let user = "failed-rekey";
            let entry = keyring
                .store()
                .unwrap()
                .entry(KEYRING_SERVICE, user)
                .unwrap();
            let path = keyring.path.join(user);
            // A directory at the destination allows staging but prevents rename.
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join("sentinel"), b"untouched").unwrap();

            for length in [None, Some(32), Some(3)] {
                let previous = length.map(|length| Zeroizing::new(alloc::vec![42; length]));
                if let Some(secret) = &previous {
                    entry.set_secret(secret.as_slice()).unwrap();
                }
                assert!(matches!(keyring.rekey(user), Err(KeyringError::IoError(_))));
                match previous {
                    Some(secret) => {
                        let stored = Zeroizing::new(entry.get_secret().unwrap());
                        assert_eq!(stored.as_slice(), secret.as_slice());
                        entry.delete_credential().unwrap();
                    },
                    None => assert!(matches!(
                        entry.get_secret(),
                        Err(keyring_core::Error::NoEntry)
                    )),
                }
                assert_eq!(std::fs::read(path.join("sentinel")).unwrap(), b"untouched");
                assert_eq!(std::fs::read_dir(&keyring.path).unwrap().count(), 1);
            }

            std::fs::remove_dir_all(path).unwrap();
            let (secret, public) = keyring.rekey(user).unwrap();
            assert_eq!(PublicKey::from(secret.public()), public);
            assert_eq!(
                keyring.get_secret_key(user).unwrap().unwrap().public(),
                secret.public()
            );
            assert_eq!(keyring.get_public_key(user).unwrap(), Some(public));
        });
    }

    #[test]
    fn absent_secret_is_created_and_explicit_rekey_rotates_it() {
        with_keyring(|keyring| {
            let user = "new-key";
            let first = keyring.ensure_secret_key(user).unwrap();
            assert_eq!(
                keyring.get_public_key(user).unwrap(),
                Some(first.public().into())
            );
            let (second, public) = keyring.rekey(user).unwrap();
            assert_ne!(second.public(), first.public());
            assert_eq!(keyring.get_public_key(user).unwrap(), Some(public));
            assert_eq!(
                keyring.get_secret_key(user).unwrap().unwrap().public(),
                second.public()
            );
        });
    }

    #[test]
    fn backend_read_errors_do_not_rotate_or_publish() {
        with_keyring(|keyring| {
            let user = "backend-error";
            let secret = store_secret(keyring, user);
            let entry = keyring
                .store()
                .unwrap()
                .entry(KEYRING_SERVICE, user)
                .unwrap();
            let mock: &keyring_core::mock::Cred = entry.as_any().downcast_ref().unwrap();
            let path = keyring.path.join(user);
            std::fs::write(&path, "untouched cache").unwrap();

            for rekey in [false, true] {
                mock.set_error(keyring_core::Error::Invalid(
                    "injected".into(),
                    "read failure".into(),
                ));
                let result = if rekey {
                    keyring.rekey(user).map(|_| ())
                } else {
                    keyring.ensure_secret_key(user).map(|_| ())
                };
                assert!(matches!(result, Err(KeyringError::KeyringError(_))));
                assert_eq!(
                    keyring.get_secret_key(user).unwrap().unwrap().public(),
                    secret.public()
                );
                assert_eq!(std::fs::read_to_string(&path).unwrap(), "untouched cache");
            }
        });
    }

    #[test]
    fn overlapping_handles_release_only_their_own_ownership() {
        let directory = tempfile::tempdir().unwrap();
        let backend = keyring_core::mock::Store::new().unwrap();
        let weak = Arc::downgrade(&backend);
        let mut first = Keyring::with_store(directory.path(), backend.clone()).unwrap();
        let second = Keyring::with_store(directory.path(), backend).unwrap();
        assert!(Arc::ptr_eq(
            &first.store().unwrap(),
            &second.store().unwrap()
        ));
        let secret = first.ensure_secret_key("shared").unwrap();
        let third = first.clone();

        first.close().unwrap();
        assert_eq!(
            second.get_secret_key("shared").unwrap().unwrap().public(),
            secret.public()
        );
        drop(second);
        assert!(weak.upgrade().is_some());
        assert_eq!(
            third.get_public_key("shared").unwrap(),
            Some(secret.public().into())
        );
        third.close().unwrap();
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn separate_backends_are_independent() {
        with_keyring(|first| {
            with_keyring(|second| {
                let first_key = first.ensure_secret_key("same-user").unwrap();
                assert!(second.get_secret_key("same-user").unwrap().is_none());
                let second_key = second.ensure_secret_key("same-user").unwrap();
                assert_ne!(first_key.public(), second_key.public());
                first.rekey("same-user").unwrap();
                assert_eq!(
                    second
                        .get_secret_key("same-user")
                        .unwrap()
                        .unwrap()
                        .public(),
                    second_key.public()
                );
            });
        });
    }

    #[test]
    fn errors_release_handles_and_operation_locks() {
        let directory = tempfile::tempdir().unwrap();
        let backend = keyring_core::mock::Store::new().unwrap();
        let weak = Arc::downgrade(&backend);
        let mut survivor = Keyring::with_store(directory.path(), backend.clone()).unwrap();
        let secret = survivor.ensure_secret_key("error-test").unwrap();
        let blocked_cache = directory.path().join("error-test");
        std::fs::remove_file(&blocked_cache).unwrap();
        std::fs::create_dir(&blocked_cache).unwrap();
        let failed = || -> Result<(), KeyringError> {
            let mut handle = Keyring::with_store(directory.path(), backend.clone())?;
            handle.ensure_secret_key("error-test")?;
            Ok(())
        };
        assert!(matches!(failed(), Err(KeyringError::IoError(_))));
        std::fs::remove_dir(blocked_cache).unwrap();
        assert_eq!(
            survivor.ensure_secret_key("error-test").unwrap().public(),
            secret.public()
        );
        drop(survivor);

        // Failed construction must not retain the caller's backend either.
        let blocked = directory.path().join("file");
        std::fs::write(&blocked, b"not a directory").unwrap();
        assert!(Keyring::with_store(blocked, backend).is_err());
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn handles_do_not_change_the_process_default_store() {
        struct RestoreDefault(Option<Arc<keyring_core::CredentialStore>>);
        impl Drop for RestoreDefault {
            fn drop(&mut self) {
                if let Some(previous) = self.0.take() {
                    keyring_core::set_default_store(previous);
                } else {
                    keyring_core::unset_default_store();
                }
            }
        }
        // Only this test accesses the global default; all fixtures are injected.
        let _restore = RestoreDefault(keyring_core::get_default_store());
        let default: Arc<keyring_core::CredentialStore> = keyring_core::mock::Store::new().unwrap();
        keyring_core::set_default_store(default.clone());
        with_keyring(|handle| {
            handle.ensure_secret_key("private").unwrap();
            assert!(matches!(
                keyring_core::Entry::new(KEYRING_SERVICE, "private")
                    .unwrap()
                    .get_secret(),
                Err(keyring_core::Error::NoEntry)
            ));
            handle.clone().close().unwrap();
            assert!(Arc::ptr_eq(
                &keyring_core::get_default_store().unwrap(),
                &default
            ));
        });
        assert!(Arc::ptr_eq(
            &keyring_core::get_default_store().unwrap(),
            &default
        ));
    }

    #[cfg(unix)]
    #[test]
    fn secret_key_operations_wait_for_other_processes() {
        use core::time::Duration;

        let directory = tempfile::tempdir().unwrap();
        // A separately opened lock behaves like one held by another process.
        let held = std::fs::File::open(directory.path()).unwrap();
        held.lock().unwrap();
        let path = directory.path().to_path_buf();
        let (sender, receiver) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut keyring =
                Keyring::with_store(path, keyring_core::mock::Store::new().unwrap()).unwrap();
            keyring.ensure_secret_key("alice").unwrap();
            sender.send(()).unwrap();
        });
        assert!(receiver.recv_timeout(Duration::from_millis(200)).is_err());
        drop(held);
        receiver.recv_timeout(Duration::from_secs(5)).unwrap();
        thread.join().unwrap();
    }

    #[test]
    fn concurrent_ensure_creates_one_identity() {
        let directory = tempfile::tempdir().unwrap();
        let backend = keyring_core::mock::Store::new().unwrap();
        let observer = Keyring::with_store(directory.path(), backend.clone()).unwrap();
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            let tasks: alloc::vec::Vec<_> = (0..8)
                .map(|_| {
                    let mut handle =
                        Keyring::with_store(directory.path(), backend.clone()).unwrap();
                    let barrier = &barrier;
                    scope.spawn(move || {
                        barrier.wait();
                        handle.ensure_secret_key("concurrent").unwrap().public()
                    })
                })
                .collect();
            let keys: alloc::vec::Vec<_> =
                tasks.into_iter().map(|task| task.join().unwrap()).collect();
            assert!(keys.iter().all(|key| *key == keys[0]));
            assert_eq!(
                observer.get_public_key("concurrent").unwrap(),
                Some(keys[0].into())
            );
        });
    }

    #[test]
    fn concurrent_rekey_and_repair_leave_a_consistent_pair() {
        with_keyring(|observer| {
            observer.ensure_secret_key("rotating").unwrap();
            let barrier = std::sync::Barrier::new(4);
            std::thread::scope(|scope| {
                for index in 0..4 {
                    let mut handle = observer.clone();
                    let barrier = &barrier;
                    scope.spawn(move || {
                        barrier.wait();
                        for _ in 0..16 {
                            if index % 2 == 0 {
                                handle.rekey("rotating").unwrap();
                            } else {
                                handle.ensure_secret_key("rotating").unwrap();
                            }
                        }
                    });
                }
            });
            let secret = observer.get_secret_key("rotating").unwrap().unwrap();
            assert_eq!(
                observer.get_public_key("rotating").unwrap(),
                Some(secret.public().into())
            );
        });
    }

    #[test]
    fn rejects_invalid_users_before_accessing_storage() {
        with_keyring(|keyring| {
            for user in [
                "",
                ".",
                "..",
                "../victim",
                "/tmp/victim",
                "a/b",
                "a\\b",
                "C:\\victim",
                "C:victim",
                "\\\\server\\share",
                "key:stream",
                "key\0",
                "key.",
                "key ",
                "NUL",
                "con.txt",
            ] {
                assert!(
                    matches!(
                        keyring.get_public_key(user),
                        Err(KeyringError::InvalidUser(_))
                    ),
                    "{user:?}"
                );
                assert!(
                    matches!(
                        keyring.get_secret_key(user),
                        Err(KeyringError::InvalidUser(_))
                    ),
                    "{user:?}"
                );
                assert!(
                    matches!(
                        keyring.ensure_public_key(user),
                        Err(KeyringError::InvalidUser(_))
                    ),
                    "{user:?}"
                );
                assert!(
                    matches!(
                        keyring.ensure_secret_key(user),
                        Err(KeyringError::InvalidUser(_))
                    ),
                    "{user:?}"
                );
                assert!(
                    matches!(keyring.rekey(user), Err(KeyringError::InvalidUser(_))),
                    "{user:?}"
                );
                assert!(matches!(
                    keyring
                        .store()
                        .unwrap()
                        .entry(KEYRING_SERVICE, user)
                        .unwrap()
                        .get_secret(),
                    Err(keyring_core::Error::NoEntry)
                ));
            }
            assert_eq!(std::fs::read_dir(&keyring.path).unwrap().count(), 0);
            for user in ["alice@example.org", "Alice Smith", "用户"] {
                let secret = keyring.ensure_secret_key(user).unwrap();
                assert_eq!(
                    keyring.get_public_key(user).unwrap(),
                    Some(secret.public().into())
                );
            }
        });
    }

    fn exposed(secret: Option<SecretString>) -> Option<alloc::string::String> {
        use secrecy::ExposeSecret;
        secret.map(|secret| secret.expose_secret().to_string())
    }

    #[test]
    fn named_secrets_are_stored_replaced_and_deleted() {
        with_keyring(|keyring| {
            let user = "alice";
            assert!(keyring.get_secret(user, "vault").unwrap().is_none());
            assert!(!keyring.delete_secret(user, "vault").unwrap());

            for secret in ["hunter2", "correct horse battery staple", "пароль 🔑"] {
                keyring.set_secret(user, "vault", secret).unwrap();
                assert_eq!(
                    exposed(keyring.get_secret(user, "vault").unwrap()).as_deref(),
                    Some(secret)
                );
            }
            // Another handle on the backend sees the same secret.
            assert!(keyring.clone().get_secret(user, "vault").unwrap().is_some());

            assert!(keyring.delete_secret(user, "vault").unwrap());
            assert!(keyring.get_secret(user, "vault").unwrap().is_none());
            assert!(!keyring.delete_secret(user, "vault").unwrap());
        });
    }

    #[test]
    fn named_secrets_are_independent_of_keys_and_each_other() {
        with_keyring(|keyring| {
            let key = keyring.ensure_secret_key("alice").unwrap();
            keyring.set_secret("alice", "vault", "one").unwrap();
            keyring.set_secret("alice", "token", "two").unwrap();
            keyring.set_secret("bob", "vault", "three").unwrap();
            // A secret may even be named after its user, or after the key.
            keyring.set_secret("alice", "alice", "four").unwrap();
            keyring.set_secret("alice", "secret", "five").unwrap();
            let get =
                |keyring: &Keyring, user, name| exposed(keyring.get_secret(user, name).unwrap());
            assert_eq!(get(keyring, "alice", "vault").as_deref(), Some("one"));
            assert_eq!(get(keyring, "alice", "token").as_deref(), Some("two"));
            assert_eq!(get(keyring, "bob", "vault").as_deref(), Some("three"));
            assert_eq!(get(keyring, "alice", "alice").as_deref(), Some("four"));
            assert_eq!(get(keyring, "alice", "secret").as_deref(), Some("five"));
            assert_eq!(get(keyring, "bob", "token"), None);

            // Secrets create no identity, change none, and publish nothing.
            assert_eq!(
                keyring.get_secret_key("alice").unwrap().unwrap().public(),
                key.public()
            );
            assert!(keyring.get_secret_key("bob").unwrap().is_none());
            assert!(keyring.get_public_key("bob").unwrap().is_none());
            assert_eq!(std::fs::read_dir(&keyring.path).unwrap().count(), 1);

            // Nor do the keys and the other secrets notice a secret going.
            let (rotated, _) = keyring.rekey("alice").unwrap();
            assert!(keyring.delete_secret("alice", "vault").unwrap());
            assert_eq!(get(keyring, "alice", "vault"), None);
            assert_eq!(get(keyring, "alice", "token").as_deref(), Some("two"));
            assert_eq!(get(keyring, "bob", "vault").as_deref(), Some("three"));
            assert_eq!(
                keyring.get_secret_key("alice").unwrap().unwrap().public(),
                rotated.public()
            );
        });
    }

    #[test]
    fn named_secrets_are_found_without_being_read() {
        with_keyring(|keyring| {
            assert!(!keyring.has_secret("alice", "vault").unwrap());
            keyring.set_secret("alice", "vault", "hunter2").unwrap();
            assert!(keyring.has_secret("alice", "vault").unwrap());
            // Only that secret, of that user, is found.
            assert!(!keyring.has_secret("alice", "token").unwrap());
            assert!(!keyring.has_secret("bob", "vault").unwrap());
            // Nor is a user's key a secret of any name.
            keyring.ensure_secret_key("carol").unwrap();
            assert!(!keyring.has_secret("carol", "secret").unwrap());
            assert!(!keyring.has_secret("carol", "carol").unwrap());

            // A secret that is not text is found all the same.
            let entry = keyring
                .store()
                .unwrap()
                .secret_entry(KEYRING_SERVICE, "bob", "vault")
                .unwrap();
            entry.set_secret(&[0xff, 0xfe]).unwrap();
            assert!(keyring.has_secret("bob", "vault").unwrap());
            assert!(matches!(
                keyring.get_secret("bob", "vault"),
                Err(KeyringError::CorruptNamedSecret)
            ));

            assert!(keyring.delete_secret("alice", "vault").unwrap());
            assert!(!keyring.has_secret("alice", "vault").unwrap());
        });
    }

    #[cfg(all(unix, feature = "builder"))]
    #[test]
    fn named_secrets_in_files_are_found_without_being_read() {
        let directory = tempfile::tempdir().unwrap();
        let mut keyring = Keyring::builder()
            .directory(directory.path())
            .backend(KeyringBackend::File)
            .build()
            .unwrap();
        assert!(!keyring.has_secret("alice", "vault").unwrap());
        keyring.set_secret("alice", "vault", "hunter2").unwrap();
        assert!(keyring.has_secret("alice", "vault").unwrap());
        assert!(!keyring.has_secret("alice", "token").unwrap());
        assert!(keyring.delete_secret("alice", "vault").unwrap());
        assert!(!keyring.has_secret("alice", "vault").unwrap());
    }

    // This one goes to the real keychain of whoever runs it: it adds an item
    // there, finds it, and deletes it. Run it on purpose, by name.
    #[cfg(all(target_vendor = "apple", feature = "builder"))]
    #[test]
    #[ignore = "changes the real keychain"]
    fn named_secrets_in_the_keychain_are_found_without_being_read() {
        let directory = tempfile::tempdir().unwrap();
        let service = alloc::format!("sh.asimov.test.{}", std::process::id());
        let mut keyring = Keyring::builder()
            .directory(directory.path())
            .service(service)
            .backend(KeyringBackend::Native)
            .build()
            .unwrap();
        assert!(!keyring.has_secret("alice", "vault").unwrap());
        keyring.set_secret("alice", "vault", "hunter2").unwrap();
        let found = keyring.has_secret("alice", "vault");
        let others = keyring.has_secret("alice", "token");
        let deleted = keyring.delete_secret("alice", "vault");
        assert!(found.unwrap());
        assert!(!others.unwrap());
        assert!(deleted.unwrap());
        assert!(!keyring.has_secret("alice", "vault").unwrap());
    }

    #[test]
    fn named_secrets_that_are_not_text_are_reported_without_their_contents() {
        with_keyring(|keyring| {
            let entry = keyring
                .store()
                .unwrap()
                .secret_entry(KEYRING_SERVICE, "alice", "vault")
                .unwrap();
            let stored = Zeroizing::new(alloc::vec![0xff, 0xfe, 0x2a]);
            entry.set_secret(stored.as_slice()).unwrap();
            let error = keyring.get_secret("alice", "vault").unwrap_err();
            assert!(matches!(error, KeyringError::CorruptNamedSecret));
            assert!(!alloc::format!("{error} {error:?}").contains("42"));
            // Corruption is not absence: the entry is left for the caller.
            assert_eq!(
                Zeroizing::new(entry.get_secret().unwrap()).as_slice(),
                stored.as_slice()
            );
            keyring.set_secret("alice", "vault", "hunter2").unwrap();
            assert!(keyring.get_secret("alice", "vault").unwrap().is_some());
        });
    }

    #[test]
    fn named_secret_backend_errors_are_returned_and_change_nothing() {
        with_keyring(|keyring| {
            keyring.set_secret("alice", "vault", "hunter2").unwrap();
            let entry = keyring
                .store()
                .unwrap()
                .secret_entry(KEYRING_SERVICE, "alice", "vault")
                .unwrap();
            let mock: &keyring_core::mock::Cred = entry.as_any().downcast_ref().unwrap();
            let denied = || {
                keyring_core::Error::NoStorageAccess(alloc::boxed::Box::new(std::io::Error::from(
                    std::io::ErrorKind::PermissionDenied,
                )))
            };
            let failed = |result: Result<(), KeyringError>| {
                matches!(
                    result,
                    Err(KeyringError::KeyringError(
                        keyring_core::Error::NoStorageAccess(_)
                    ))
                )
            };
            mock.set_error(denied());
            assert!(failed(keyring.get_secret("alice", "vault").map(|_| ())));
            mock.set_error(denied());
            assert!(failed(keyring.has_secret("alice", "vault").map(|_| ())));
            mock.set_error(denied());
            assert!(failed(keyring.set_secret("alice", "vault", "changed")));
            mock.set_error(denied());
            assert!(failed(keyring.delete_secret("alice", "vault").map(|_| ())));
            assert_eq!(
                exposed(keyring.get_secret("alice", "vault").unwrap()).as_deref(),
                Some("hunter2")
            );
        });
    }

    #[test]
    fn named_secrets_reject_invalid_users_and_names_before_accessing_storage() {
        with_keyring(|keyring| {
            for invalid in [
                "",
                ".",
                "..",
                "../victim",
                "a/b",
                "a\\b",
                "key:stream",
                "key\0",
                "key.",
                "NUL",
            ] {
                assert!(
                    matches!(
                        keyring.get_secret("alice", invalid),
                        Err(KeyringError::InvalidName(_))
                    ),
                    "{invalid:?}"
                );
                assert!(
                    matches!(
                        keyring.set_secret("alice", invalid, "hunter2"),
                        Err(KeyringError::InvalidName(_))
                    ),
                    "{invalid:?}"
                );
                assert!(
                    matches!(
                        keyring.delete_secret("alice", invalid),
                        Err(KeyringError::InvalidName(_))
                    ),
                    "{invalid:?}"
                );
                assert!(
                    matches!(
                        keyring.has_secret("alice", invalid),
                        Err(KeyringError::InvalidName(_))
                    ),
                    "{invalid:?}"
                );
                // The user is checked first, and reported as such.
                assert!(
                    matches!(
                        keyring.get_secret(invalid, "vault"),
                        Err(KeyringError::InvalidUser(_))
                    ),
                    "{invalid:?}"
                );
                assert!(
                    matches!(
                        keyring.set_secret(invalid, invalid, "hunter2"),
                        Err(KeyringError::InvalidUser(_))
                    ),
                    "{invalid:?}"
                );
                assert!(
                    matches!(
                        keyring.delete_secret(invalid, "vault"),
                        Err(KeyringError::InvalidUser(_))
                    ),
                    "{invalid:?}"
                );
                assert!(
                    matches!(
                        keyring.has_secret(invalid, "vault"),
                        Err(KeyringError::InvalidUser(_))
                    ),
                    "{invalid:?}"
                );
            }
            for name in [
                "vault.ChWu7CqYFTXcnFwLNyQbM",
                "API token",
                "金庫",
                ".hidden",
            ] {
                keyring.set_secret("alice", name, "hunter2").unwrap();
                assert!(keyring.get_secret("alice", name).unwrap().is_some());
                assert!(keyring.delete_secret("alice", name).unwrap());
            }
        });
    }

    #[cfg(feature = "builder")]
    #[test]
    fn builder_keeps_services_apart_on_a_shared_backend() {
        use keyring_core::api::CredentialStoreApi;
        let root = tempfile::tempdir().unwrap();
        let backend = keyring_core::mock::Store::new().unwrap();
        let open = |directory: &str, service: Option<&str>| {
            Keyring::builder()
                .directory(root.path().join(directory))
                .maybe_service(service)
                .store(backend.clone())
                .build()
                .unwrap()
        };
        let mut ours = open("asimov", None);
        let mut theirs = open("nested/embedded", Some("com.example"));

        // Each service has an identity of its own for the same user, with its
        // public key in the `keyring` subdirectory of its state directory.
        let our_key = ours.ensure_secret_key("alice").unwrap();
        let their_key = theirs.ensure_secret_key("alice").unwrap();
        assert_ne!(our_key.public(), their_key.public());
        assert_eq!(theirs.path, root.path().join("nested/embedded/keyring"));
        assert_eq!(
            std::fs::read_to_string(theirs.path.join("alice")).unwrap(),
            alloc::format!("{}\n", PublicKey::from(their_key.public()))
        );

        // Named secrets are as separate.
        ours.set_secret("alice", "token", "one").unwrap();
        theirs.set_secret("alice", "token", "two").unwrap();
        let secret = |keyring: &Keyring| exposed(keyring.get_secret("alice", "token").unwrap());
        assert_eq!(secret(&ours).as_deref(), Some("one"));
        assert_eq!(secret(&theirs).as_deref(), Some("two"));

        // The backend's entries carry the service that the builder was given.
        let entry = |service: &str| backend.build(service, "alice", None).unwrap();
        assert_eq!(entry("sh.asimov/token").get_password().unwrap(), "one");
        assert_eq!(entry("com.example/token").get_password().unwrap(), "two");
        for (service, key) in [("sh.asimov", &our_key), ("com.example", &their_key)] {
            let stored = Zeroizing::new(entry(service).get_secret().unwrap());
            assert_eq!(stored.as_slice(), Zeroizing::new(key.to_bytes()).as_slice());
        }
        // Deleting one service's secret leaves the other's.
        assert!(ours.delete_secret("alice", "token").unwrap());
        assert_eq!(secret(&theirs).as_deref(), Some("two"));

        // Reopening the directory with its service finds the same identity.
        let reopened = open("nested/embedded", Some("com.example"));
        assert_eq!(
            reopened.get_secret_key("alice").unwrap().unwrap().public(),
            their_key.public()
        );
        assert_eq!(secret(&reopened).as_deref(), Some("two"));
    }

    #[cfg(feature = "builder")]
    #[test]
    fn builder_rejects_invalid_services_before_any_file_access() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("state");
        for service in ["", ".", "..", "a/b", "com.example/", "com.example.", "NUL"] {
            let result = Keyring::builder()
                .directory(&directory)
                .service(service)
                .store(keyring_core::mock::Store::new().unwrap())
                .build();
            assert!(
                matches!(result, Err(KeyringError::InvalidService(_))),
                "{service:?}"
            );
        }
        assert!(!directory.exists());
    }

    #[cfg(unix)]
    #[test]
    fn escaping_cache_symlinks_are_not_read_or_written_through() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let outside = root.path().join("outside");
        std::fs::write(&outside, "untouched").unwrap();
        let mut keyring = Keyring::with_store(
            root.path().join("keys"),
            keyring_core::mock::Store::new().unwrap(),
        )
        .unwrap();
        let user = "alice";
        let secret = store_secret(&keyring, user);
        for target in [
            outside,
            root.path().join("missing"),
            PathBuf::from("../outside"),
        ] {
            let cache = keyring.path.join(user);
            symlink(target, &cache).unwrap();
            assert!(matches!(
                keyring.get_public_key(user),
                Err(KeyringError::IoError(_))
            ));
            assert!(matches!(
                keyring.ensure_secret_key(user),
                Err(KeyringError::IoError(_))
            ));
            assert_eq!(
                keyring.get_secret_key(user).unwrap().unwrap().public(),
                secret.public()
            );
            std::fs::remove_file(&cache).unwrap();
        }
        // Atomic publication replaces the link itself, never its target.
        symlink("../outside", keyring.path.join(user)).unwrap();
        let (_, public) = keyring.rekey(user).unwrap();
        assert_eq!(keyring.get_public_key(user).unwrap(), Some(public));
        assert!(
            !std::fs::symlink_metadata(keyring.path.join(user))
                .unwrap()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("outside")).unwrap(),
            "untouched"
        );
        assert!(!root.path().join("missing").exists());
        symlink(user, keyring.path.join("alias")).unwrap();
        assert_eq!(keyring.get_public_key("alias").unwrap(), Some(public));
    }

    #[cfg(unix)]
    #[test]
    fn replacing_the_cache_path_does_not_redirect_an_open_handle() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("keys");
        let moved = root.path().join("moved");
        let outside = root.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("alice"), "untouched").unwrap();
        let mut keyring =
            Keyring::with_store(&cache, keyring_core::mock::Store::new().unwrap()).unwrap();
        std::fs::rename(&cache, &moved).unwrap();
        std::os::unix::fs::symlink(&outside, &cache).unwrap();
        let (_, public) = keyring.rekey("alice").unwrap();
        assert_eq!(keyring.get_public_key("alice").unwrap(), Some(public));
        assert_eq!(
            std::fs::read_to_string(moved.join("alice")).unwrap(),
            alloc::format!("{public}\n")
        );
        assert_eq!(
            std::fs::read_to_string(outside.join("alice")).unwrap(),
            "untouched"
        );
    }
}
