// This is free and unencumbered software released into the public domain.

#![cfg(all(feature = "std", unix))]

use asimov_keyring::{Keyring, KeyringError};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

// Re-execute the test binary so HOME and backend selection are isolated from
// the test runner, and persistence is checked across actual process lifetimes.
fn child(home: &Path, output: &Path, backend: Option<&str>) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "file_backend_child", "--nocapture"])
        .env("HOME", home)
        .env_remove("ASIMOV_KEYRING_BACKEND")
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
        .env("ASIMOV_KEYRING_TEST_OUTPUT", output)
        .env("ASIMOV_KEYRING_TEST_MODE", "ensure")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(backend) = backend {
        command.env("ASIMOV_KEYRING_BACKEND", backend);
    }
    command
}

// An embedding application: a state directory and service of its own, and
// perhaps a backend.
#[cfg(feature = "builder")]
fn builder_child(user: &str, backend: Option<asimov_keyring::KeyringBackend>) {
    let directory = std::env::var_os("ASIMOV_KEYRING_TEST_DIRECTORY").unwrap();
    let mut keyring = Keyring::builder()
        .directory(directory)
        .service("com.example")
        .maybe_backend(backend)
        .build()
        .unwrap();
    keyring.set_secret(user, "token", "hunter2").unwrap();
    keyring.ensure_public_key(user).unwrap();
}

#[test]
fn file_backend_child() {
    let Ok(mode) = std::env::var("ASIMOV_KEYRING_TEST_MODE") else {
        return;
    };
    let user = whoami::username().unwrap_or_else(|_| "default".into());
    if mode == "secret" {
        use secrecy::ExposeSecret;
        // The first process stores the secret; the next finds and deletes it.
        let mut keyring = Keyring::open().unwrap();
        match keyring.get_secret(&user, "token").unwrap() {
            None => keyring.set_secret(&user, "token", "hunter2").unwrap(),
            Some(secret) => {
                assert_eq!(secret.expose_secret(), "hunter2");
                assert!(keyring.delete_secret(&user, "token").unwrap());
            },
        }
        return;
    }
    if mode == "builder" {
        #[cfg(feature = "builder")]
        builder_child(&user, None);
        return;
    }
    if mode == "builder-file" {
        #[cfg(feature = "builder")]
        builder_child(&user, Some(asimov_keyring::KeyringBackend::File));
        return;
    }
    if mode == "public" {
        let mut keyring = Keyring::open().unwrap();
        let public = keyring.get_public_key(&user).unwrap().unwrap();
        assert_eq!(keyring.ensure_public_key(&user).unwrap(), public);
        assert_eq!(Keyring::my_public_key().unwrap(), public);
        assert!(keyring.get_public_key("absent").unwrap().is_none());
    }
    if mode == "invalid" || mode == "public" {
        assert!(matches!(
            Keyring::open().unwrap().get_secret_key(&user),
            Err(KeyringError::KeyringError(keyring_core::Error::Invalid(
                _,
                _
            )))
        ));
        return;
    }
    let mut start = [0];
    std::io::stdin().read_exact(&mut start).unwrap();
    let key = Keyring::my_public_key().unwrap();
    fs::write(
        std::env::var_os("ASIMOV_KEYRING_TEST_OUTPUT").unwrap(),
        key.to_string(),
    )
    .unwrap();
}

#[test]
fn cached_public_keys_do_not_initialize_the_secret_backend() {
    let home = tempfile::tempdir().unwrap();
    let directory = home.path().join(".asimov/keyring");
    fs::create_dir_all(&directory).unwrap();
    let user = whoami::username().unwrap_or_else(|_| "default".into());
    let public: asimov_id::PublicKey = iroh_base::SecretKey::from_bytes(&[42; 32]).public().into();
    fs::write(directory.join(user), public.to_string()).unwrap();

    // An invalid backend makes even attempting to initialize storage fail.
    let output = child(home.path(), &home.path().join("unused"), Some("invalid"))
        .env("ASIMOV_KEYRING_TEST_MODE", "public")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!home.path().join(".asimov/.keyring").exists());
}

#[test]
fn named_secrets_persist_across_processes_without_an_identity() {
    let home = tempfile::tempdir().unwrap();
    let user = whoami::username().unwrap_or_else(|_| "default".into());
    let secrets = home.path().join(".asimov/.keyring").join(&user);
    let token = secrets.join("secrets/token");
    for stored in [true, false] {
        let output = child(home.path(), &home.path().join("unused"), Some("file"))
            .env("ASIMOV_KEYRING_TEST_MODE", "secret")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(token.exists(), stored);
    }
    assert!(!secrets.join("secret").exists());
    assert!(!home.path().join(".asimov/keyring").join(user).exists());
}

#[cfg(feature = "builder")]
#[test]
fn builder_keeps_keys_and_secrets_in_the_given_directory() {
    let home = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let directory = state.path().join("nested/state");
    let user = whoami::username().unwrap_or_else(|_| "default".into());
    let output = child(home.path(), &home.path().join("unused"), Some("file"))
        .env("ASIMOV_KEYRING_TEST_MODE", "builder")
        .env("ASIMOV_KEYRING_TEST_DIRECTORY", &directory)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(directory.join("keyring").join(&user).is_file());
    let secrets = directory.join(".keyring").join(&user);
    assert_eq!(fs::read(secrets.join("secret")).unwrap().len(), 32);
    assert_eq!(fs::read(secrets.join("secrets/token")).unwrap(), b"hunter2");
    // The home state directory is not so much as created.
    assert!(!home.path().join(".asimov").exists());
}

#[cfg(feature = "builder")]
#[test]
fn builder_backend_is_used_whatever_the_environment_says() {
    let home = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let directory = state.path().join("state");
    let user = whoami::username().unwrap_or_else(|_| "default".into());
    // A keyring that consulted this would fail at its first secret.
    let output = child(home.path(), &home.path().join("unused"), Some("typo"))
        .env("ASIMOV_KEYRING_TEST_MODE", "builder-file")
        .env("ASIMOV_KEYRING_TEST_DIRECTORY", &directory)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let secrets = directory.join(".keyring").join(&user);
    assert_eq!(fs::read(secrets.join("secrets/token")).unwrap(), b"hunter2");
}

#[test]
fn concurrent_first_use_and_later_processes_share_one_identity() {
    check_concurrent_identity(Some("file"));
}

#[cfg(target_os = "linux")]
#[test]
fn default_backend_without_secret_service_uses_files() {
    check_concurrent_identity(None);
}

fn check_concurrent_identity(backend: Option<&str>) {
    let home = tempfile::tempdir().unwrap();
    let mut children: Vec<_> = (0..8)
        .map(|index| {
            child(home.path(), &home.path().join(index.to_string()), backend)
                .spawn()
                .unwrap()
        })
        .collect();
    for child in &mut children {
        child.stdin.take().unwrap().write_all(b"!").unwrap();
    }
    let outputs: Vec<_> = children
        .into_iter()
        .map(|child| child.wait_with_output().unwrap())
        .collect();
    for output in outputs {
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let first = fs::read(home.path().join("0")).unwrap();
    for index in 1..8 {
        assert_eq!(
            fs::read(home.path().join(index.to_string())).unwrap(),
            first
        );
    }
    let mut later = child(home.path(), &home.path().join("later"), backend)
        .spawn()
        .unwrap();
    later.stdin.take().unwrap().write_all(b"!").unwrap();
    let output = later.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(home.path().join("later")).unwrap(), first);
    assert!(home.path().join(".asimov/.keyring").is_dir());
}

#[cfg(target_os = "linux")]
#[test]
fn automatic_selection_reuses_file_identity_without_configuration() {
    let home = tempfile::tempdir().unwrap();
    for (name, backend) in [("explicit", Some("file")), ("automatic", None)] {
        let mut process = child(home.path(), &home.path().join(name), backend)
            .spawn()
            .unwrap();
        process.stdin.take().unwrap().write_all(b"!").unwrap();
        let output = process.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert_eq!(
        fs::read(home.path().join("explicit")).unwrap(),
        fs::read(home.path().join("automatic")).unwrap()
    );
}

#[test]
fn invalid_backend_names_fail_without_falling_back() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    for backend in [
        OsString::from(""),
        OsString::from("typo"),
        OsString::from_vec(vec![255]),
    ] {
        let home = tempfile::tempdir().unwrap();
        let output = child(home.path(), &home.path().join("unused"), None)
            .env("ASIMOV_KEYRING_BACKEND", backend)
            .env("ASIMOV_KEYRING_TEST_MODE", "invalid")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!home.path().join(".asimov/.keyring").exists());
    }
}
