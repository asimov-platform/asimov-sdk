// This is free and unencumbered software released into the public domain.

use crate::{KeyringBackend, KeyringError};
use alloc::{
    collections::BTreeMap,
    string::{String, ToString},
    sync::{Arc, Weak},
    vec::Vec,
};
use asimov_core::crates::cap_std::fs::Dir;
use iroh_base::SecretKey;
use keyring_core::{CredentialStore, Entry};
use secrecy::zeroize::Zeroizing;
use std::sync::Mutex;

/// Shared ownership and in-process coordination for one backend instance.
pub(crate) struct Store {
    backend: Arc<CredentialStore>,
    users: Mutex<BTreeMap<String, Weak<Mutex<()>>>>,
}

impl Store {
    // The service is that of the keyring, which a file store is bound to. A
    // backend that the caller chose is used as it is: the environment is not
    // consulted, so that it cannot move secrets into files, for one.
    pub(crate) fn configured(
        root: &Dir,
        service: &str,
        backend: Option<KeyringBackend>,
    ) -> Result<Arc<Self>, KeyringError> {
        let backend = match backend {
            Some(backend) => Some(backend),
            None => configured_backend()?,
        };
        Self::select(root, service, backend, Self::platform)
    }

    // Without a backend chosen, Linux falls back to files where it has no
    // Secret Service. A chosen backend never falls back.
    fn select(
        _root: &Dir,
        _service: &str,
        backend: Option<KeyringBackend>,
        native: impl FnOnce() -> Result<Arc<Self>, KeyringError>,
    ) -> Result<Arc<Self>, KeyringError> {
        match backend {
            Some(KeyringBackend::Native) => native(),
            #[cfg(unix)]
            Some(KeyringBackend::File) => Self::file(_root, _service),
            #[cfg(target_os = "linux")]
            None => Self::automatic(_root, _service, native),
            #[cfg(not(target_os = "linux"))]
            None => native(),
        }
    }

    #[cfg(unix)]
    fn file(root: &Dir, service: &str) -> Result<Arc<Self>, KeyringError> {
        let store = crate::file_store::FileStore::new(root, service)?;
        Self::shared(Arc::new(store))
    }

    #[cfg(target_os = "linux")]
    fn automatic(
        root: &Dir,
        service: &str,
        native: impl FnOnce() -> Result<Arc<Self>, KeyringError>,
    ) -> Result<Arc<Self>, KeyringError> {
        // Retain the file identity if a Secret Service later becomes available.
        // Invalid or inaccessible file storage must not select a new identity.
        match root.symlink_metadata(crate::file_store::DIRECTORY) {
            Ok(_) => return Self::file(root, service),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
            Err(error) => return Err(error.into()),
        }

        match native() {
            Err(error) if secret_service_absent(&error) => Self::file(root, service),
            other => other,
        }
    }

    pub(crate) fn platform() -> Result<Arc<Self>, KeyringError> {
        static PLATFORM: Mutex<Weak<Store>> = Mutex::new(Weak::new());
        Self::get_or_init(&PLATFORM, platform_backend)
    }

    fn get_or_init(
        slot: &Mutex<Weak<Self>>,
        create: impl FnOnce() -> keyring_core::Result<Arc<CredentialStore>>,
    ) -> Result<Arc<Self>, KeyringError> {
        let mut slot = slot.lock().map_err(|_| KeyringError::LockPoisoned)?;
        if let Some(store) = slot.upgrade() {
            return Ok(store);
        }
        let store = Self::shared(create()?)?;
        *slot = Arc::downgrade(&store);
        Ok(store)
    }

    pub(crate) fn shared(backend: Arc<CredentialStore>) -> Result<Arc<Self>, KeyringError> {
        // Weak references coordinate separately opened handles without retaining
        // their backends after the last handle has been released.
        static STORES: Mutex<Vec<Weak<Store>>> = Mutex::new(Vec::new());
        let mut stores = STORES.lock().map_err(|_| KeyringError::LockPoisoned)?;
        stores.retain(|store| store.strong_count() != 0);
        for store in stores.iter().filter_map(Weak::upgrade) {
            if Arc::ptr_eq(&store.backend, &backend) {
                return Ok(store);
            }
        }
        let store = Arc::new(Self {
            backend,
            users: Mutex::new(BTreeMap::new()),
        });
        stores.push(Arc::downgrade(&store));
        Ok(store)
    }

    // Handles of different services may share a backend, so each names its own.
    pub(crate) fn entry(&self, service: &str, user: &str) -> keyring_core::Result<Entry> {
        self.backend.build(service, user, None)
    }

    // A named secret has a service of its own, so it shares the user's account
    // with the secret key yet can never be taken for it. Neither a keyring's
    // service nor a name contains `/`.
    pub(crate) fn secret_entry(
        &self,
        service: &str,
        user: &str,
        name: &str,
    ) -> keyring_core::Result<Entry> {
        self.backend
            .build(&secret_service(service, name), user, None)
    }

    // Finding a credential reads its secret only on the macOS keychain, which
    // may ask the user for leave to release it. Its attributes need no leave,
    // so they are searched for instead.
    pub(crate) fn has_secret(
        &self,
        service: &str,
        user: &str,
        name: &str,
    ) -> keyring_core::Result<bool> {
        let service = secret_service(service, name);
        #[cfg(target_vendor = "apple")]
        if self
            .backend
            .as_any()
            .is::<apple_native_keyring_store::keychain::Store>()
        {
            let spec =
                std::collections::HashMap::from([("service", service.as_str()), ("user", user)]);
            return Ok(!self.backend.search(&spec)?.is_empty());
        }
        match self.backend.build(&service, user, None)?.get_credential() {
            Ok(_) => Ok(true),
            Err(keyring_core::Error::NoEntry) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn secret_key(&self, stored: &[u8]) -> Result<SecretKey, KeyringError> {
        let parse = |bytes: &[u8]| {
            bytes
                .try_into()
                .map(SecretKey::from_bytes)
                .map_err(|_| KeyringError::CorruptSecret {
                    length: bytes.len(),
                })
        };
        #[cfg(target_os = "linux")]
        if self.is_secret_service() {
            let mut decoded = Zeroizing::new(alloc::vec![0; stored.len()]);
            let length = bs58::decode(stored).onto(&mut decoded[..]).map_err(|_| {
                keyring_core::Error::BadStoreFormat("secret key is not Base58".into())
            })?;
            return parse(&decoded[..length]);
        }
        parse(stored)
    }

    pub(crate) fn set_secret_key(
        &self,
        entry: &Entry,
        secret_key: &SecretKey,
    ) -> keyring_core::Result<()> {
        let secret = Zeroizing::new(secret_key.to_bytes());
        // KDE Wallet stores only UTF-8 secrets.
        #[cfg(target_os = "linux")]
        if self.is_secret_service() {
            let mut encoded = Zeroizing::new([0; 64]);
            let length = bs58::encode(secret.as_slice())
                .onto(&mut encoded[..])
                .expect("Base58 encodes 32 bytes in at most 44 characters");
            return entry.set_secret(&encoded[..length]);
        }
        entry.set_secret(secret.as_slice())
    }

    #[cfg(target_os = "linux")]
    fn is_secret_service(&self) -> bool {
        self.backend
            .as_any()
            .is::<zbus_secret_service_keyring_store::Store>()
    }

    // Keep the file lock through the whole read/modify/cache/rollback operation.
    // Locking individual credential calls would race concurrent first use.
    pub(crate) fn file_lock(&self, _user: &str) -> Result<Option<std::fs::File>, KeyringError> {
        #[cfg(unix)]
        if let Some(store) = self
            .backend
            .as_any()
            .downcast_ref::<crate::file_store::FileStore>()
        {
            return Ok(Some(store.lock(_user)?));
        }
        Ok(None)
    }

    pub(crate) fn user_lock(&self, user: &str) -> Result<Arc<Mutex<()>>, KeyringError> {
        asimov_core::validate_filename_component(user)?;
        let mut users = self.users.lock().map_err(|_| KeyringError::LockPoisoned)?;
        users.retain(|_, lock| lock.strong_count() != 0);
        if let Some(lock) = users.get(user).and_then(Weak::upgrade) {
            return Ok(lock);
        }
        let lock = Arc::new(Mutex::new(()));
        users.insert(user.to_string(), Arc::downgrade(&lock));
        Ok(lock)
    }
}

// The service of a named secret's entry.
fn secret_service(service: &str, name: &str) -> String {
    alloc::format!("{service}/{name}")
}

// The backend that `ASIMOV_KEYRING_BACKEND` names, if it is set.
fn configured_backend() -> Result<Option<KeyringBackend>, KeyringError> {
    match std::env::var_os("ASIMOV_KEYRING_BACKEND").as_deref() {
        None => Ok(None),
        Some(value) if value == "native" => Ok(Some(KeyringBackend::Native)),
        #[cfg(unix)]
        Some(value) if value == "file" => Ok(Some(KeyringBackend::File)),
        _ => Err(keyring_core::Error::Invalid(
            "ASIMOV_KEYRING_BACKEND".into(),
            "expected native, or file on Unix".into(),
        )
        .into()),
    }
}

// Only a missing session bus or Secret Service means no identity can be stored
// there. Other failures, such as denied access or a service restarting, may hide
// an existing identity, so they must not select the file store.
#[cfg(target_os = "linux")]
fn secret_service_absent(error: &KeyringError) -> bool {
    use secret_service::Error;
    let KeyringError::KeyringError(keyring_core::Error::PlatformFailure(error)) = error else {
        return false;
    };
    // `Error::Unavailable` also covers a malformed bus address, a configuration
    // error rather than absence.
    match error.downcast_ref::<Error>() {
        Some(Error::Zbus(zbus::Error::Connection(error, _) | zbus::Error::InputOutput(error))) => {
            error.kind() == std::io::ErrorKind::NotFound
        },
        Some(Error::Zbus(zbus::Error::MethodError(name, ..))) => {
            name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown"
        },
        Some(Error::ZbusFdo(zbus::fdo::Error::ServiceUnknown(_))) => true,
        _ => false,
    }
}

fn platform_backend() -> keyring_core::Result<Arc<CredentialStore>> {
    #[cfg(target_vendor = "apple")]
    let store = apple_native_keyring_store::keychain::Store::new()?;
    #[cfg(target_os = "windows")]
    let store = windows_native_keyring_store::Store::new()?;
    #[cfg(target_os = "linux")]
    let store = zbus_secret_service_keyring_store::Store::new()?;
    #[cfg(not(any(target_vendor = "apple", target_os = "windows", target_os = "linux")))]
    let store = keyring_core::mock::Store::new()?;
    Ok(store)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicUsize, Ordering};

    #[cfg(target_os = "linux")]
    fn automatic(
        root: &Dir,
        native: impl FnOnce() -> Result<Arc<Store>, KeyringError>,
    ) -> Result<Arc<Store>, KeyringError> {
        Store::automatic(root, crate::KEYRING_SERVICE, native)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn automatically_falls_back_without_a_secret_service() {
        use alloc::boxed::Box;

        let path = tempfile::tempdir().unwrap();
        let root = Dir::open_ambient_dir(
            path.path(),
            asimov_core::crates::cap_std::ambient_authority(),
        )
        .unwrap();
        let unavailable = || {
            let missing = std::io::Error::from(std::io::ErrorKind::NotFound);
            Err(
                keyring_core::Error::PlatformFailure(Box::new(secret_service::Error::Zbus(
                    zbus::Error::InputOutput(Arc::new(missing)),
                )))
                .into(),
            )
        };
        let store = automatic(&root, unavailable).unwrap();
        assert!(store.backend.as_any().is::<crate::file_store::FileStore>());
        assert!(path.path().join(".keyring").is_dir());
        drop(store);

        // A Secret Service appearing later must not switch an existing identity.
        let reopened = automatic(&root, || panic!("file store already selected")).unwrap();
        assert!(
            reopened
                .backend
                .as_any()
                .is::<crate::file_store::FileStore>()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn automatic_selection_keeps_accessible_native_storage_and_other_errors() {
        use alloc::boxed::Box;

        let path = tempfile::tempdir().unwrap();
        let root = Dir::open_ambient_dir(
            path.path(),
            asimov_core::crates::cap_std::ambient_authority(),
        )
        .unwrap();
        let native = Store::shared(keyring_core::mock::Store::new().unwrap()).unwrap();
        let selected = automatic(&root, || Ok(native.clone())).unwrap();
        assert!(Arc::ptr_eq(&selected, &native));
        assert!(matches!(
            selected
                .entry(crate::KEYRING_SERVICE, "default")
                .unwrap()
                .get_secret(),
            Err(keyring_core::Error::NoEntry)
        ));

        assert!(matches!(
            automatic(&root, || Err(KeyringError::LockPoisoned)),
            Err(KeyringError::LockPoisoned)
        ));
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert!(matches!(
            automatic(&root, || Err(keyring_core::Error::PlatformFailure(
                Box::new(secret_service::Error::Zbus(zbus::Error::InputOutput(
                    Arc::new(denied)
                )))
            )
            .into())),
            Err(KeyringError::KeyringError(
                keyring_core::Error::PlatformFailure(_)
            ))
        ));
        assert!(matches!(
            automatic(&root, || Err(keyring_core::Error::Invalid(
                "test".into(),
                "invalid configuration".into(),
            )
            .into())),
            Err(KeyringError::KeyringError(keyring_core::Error::Invalid(
                _,
                _
            )))
        ));
        assert!(!path.path().join(".keyring").exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn automatic_selection_does_not_bypass_invalid_file_storage() {
        let path = tempfile::tempdir().unwrap();
        let root = Dir::open_ambient_dir(
            path.path(),
            asimov_core::crates::cap_std::ambient_authority(),
        )
        .unwrap();
        root.write(".keyring", b"untouched").unwrap();
        assert!(matches!(
            automatic(&root, || panic!("must not fall back to native")),
            Err(KeyringError::IoError(_))
        ));
        assert_eq!(root.read(".keyring").unwrap(), b"untouched");
    }

    fn temporary_root() -> (tempfile::TempDir, Dir) {
        let path = tempfile::tempdir().unwrap();
        let root = Dir::open_ambient_dir(
            path.path(),
            asimov_core::crates::cap_std::ambient_authority(),
        )
        .unwrap();
        (path, root)
    }

    #[test]
    fn a_chosen_native_backend_is_used_even_beside_file_storage() {
        let (path, root) = temporary_root();
        // Automatic selection on Linux would reuse this file store.
        #[cfg(unix)]
        root.create_dir(".keyring").unwrap();
        let native = Store::shared(keyring_core::mock::Store::new().unwrap()).unwrap();
        let selected = Store::select(
            &root,
            crate::KEYRING_SERVICE,
            Some(KeyringBackend::Native),
            || Ok(native.clone()),
        )
        .unwrap();
        assert!(Arc::ptr_eq(&selected, &native));
        #[cfg(unix)]
        assert_eq!(
            std::fs::read_dir(path.path().join(".keyring"))
                .unwrap()
                .count(),
            0
        );
        drop(path);
    }

    #[cfg(unix)]
    #[test]
    fn a_chosen_file_backend_is_used_even_beside_a_native_one() {
        let (path, root) = temporary_root();
        let selected = Store::select(
            &root,
            crate::KEYRING_SERVICE,
            Some(KeyringBackend::File),
            || panic!("the native backend was not chosen"),
        )
        .unwrap();
        assert!(
            selected
                .backend
                .as_any()
                .is::<crate::file_store::FileStore>()
        );
        assert!(path.path().join(".keyring").is_dir());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_chosen_native_backend_never_falls_back_to_files() {
        use alloc::boxed::Box;

        let (path, root) = temporary_root();
        let unavailable = || {
            let missing = std::io::Error::from(std::io::ErrorKind::NotFound);
            Err(
                keyring_core::Error::PlatformFailure(Box::new(secret_service::Error::Zbus(
                    zbus::Error::InputOutput(Arc::new(missing)),
                )))
                .into(),
            )
        };
        assert!(matches!(
            Store::select(
                &root,
                crate::KEYRING_SERVICE,
                Some(KeyringBackend::Native),
                unavailable,
            ),
            Err(KeyringError::KeyringError(
                keyring_core::Error::PlatformFailure(_)
            ))
        ));
        assert!(!path.path().join(".keyring").exists());
    }

    #[test]
    fn overlapping_opens_initialize_once_and_release_the_backend() {
        let slot = Mutex::new(Weak::new());
        let count = AtomicUsize::new(0);
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            let tasks: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        Store::get_or_init(&slot, || {
                            count.fetch_add(1, Ordering::SeqCst);
                            Ok(keyring_core::mock::Store::new()?)
                        })
                        .unwrap()
                    })
                })
                .collect();
            let stores: Vec<_> = tasks.into_iter().map(|task| task.join().unwrap()).collect();
            assert_eq!(count.load(Ordering::SeqCst), 1);
            assert!(stores.iter().all(|store| Arc::ptr_eq(store, &stores[0])));
            let backend = Arc::downgrade(&stores[0].backend);
            drop(stores);
            assert!(backend.upgrade().is_none());
        });
        assert!(slot.lock().unwrap().upgrade().is_none());
        let reopened = Store::get_or_init(&slot, || {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(keyring_core::mock::Store::new()?)
        })
        .unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 2);
        drop(reopened);
    }

    #[test]
    fn failed_initialization_can_be_retried() {
        let slot = Mutex::new(Weak::new());
        let result = Store::get_or_init(&slot, || Err(keyring_core::Error::NoDefaultStore));
        assert!(matches!(result, Err(KeyringError::KeyringError(_))));
        assert!(slot.lock().unwrap().upgrade().is_none());
        assert!(Store::get_or_init(&slot, || Ok(keyring_core::mock::Store::new()?)).is_ok());
    }

    #[test]
    fn same_user_shares_a_lock_without_blocking_other_users() {
        let backend = keyring_core::mock::Store::new().unwrap();
        let first = Store::shared(backend.clone()).unwrap();
        let second = Store::shared(backend).unwrap();
        let alice = first.user_lock("alice").unwrap();
        let alice_again = second.user_lock("alice").unwrap();
        let bob = second.user_lock("bob").unwrap();
        assert!(Arc::ptr_eq(&alice, &alice_again));
        let _guard = alice.lock().unwrap();
        assert!(matches!(
            alice_again.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ));
        assert!(bob.try_lock().is_ok());
    }
}
