// This is free and unencumbered software released into the public domain.

//! HTTP/1.1 and HTTP/2 transport tests.

use super::*;
use crate::Execute;
use alloc::{vec, vec::Vec};
use asimov_http::reqwest;
use core::{convert::Infallible, time::Duration};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::oneshot,
    time::timeout,
};

/// Builds a client as executors do, without resolving a proxy policy.
fn client_builder(timeouts: TimeoutOptions) -> Result<reqwest::ClientBuilder, Error> {
    let mut builder = Client::builder();
    if let Some(connect) = timeouts.connect {
        builder = builder.connect_timeout(connect);
    }
    configure_client(builder)
}

mod check;
mod digest;
mod proxy;
mod remote_identity;
mod signature;
mod timeouts;

const DEADLINE: Duration = Duration::from_secs(5);

type Lister = super::Lister;

// Wire names come from Display; neither generic type needs FromStr or Serde.
#[derive(Clone, Debug)]
enum Property {
    Name,
    FirstName,
}

impl fmt::Display for Property {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Name => "name",
            Self::FirstName => "first-name",
        })
    }
}

#[derive(Debug)]
enum Format {
    JsonlAlias,
    Csv,
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::JsonlAlias => "jsonl",
            Self::Csv => "csv",
        })
    }
}

type Http1Server = (
    String,
    oneshot::Receiver<String>,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<()>,
);

// A response held open after its first chunk proves the caller receives batches
// before EOF. The server reads and reports the complete JSON request first.
async fn http1_server(status: u16, first: &'static [u8], last: &'static [u8]) -> Http1Server {
    http1_server_with_headers(status, "", first, last).await
}

async fn http1_server_with_headers(
    status: u16,
    headers: &str,
    first: &'static [u8],
    last: &'static [u8],
) -> Http1Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api", listener.local_addr().unwrap());
    let headers = String::from(headers);
    let (request_tx, request_rx) = oneshot::channel();
    let (resume_tx, resume_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut buffer = [0; 1024];
        loop {
            let count = socket.read(&mut buffer).await.unwrap();
            assert_ne!(count, 0);
            request.extend_from_slice(&buffer[..count]);
            if let Some(end) = request.windows(4).position(|b| b == b"\r\n\r\n") {
                let headers = core::str::from_utf8(&request[..end]).unwrap();
                let length: usize = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length: ")
                            .map(str::parse)
                    })
                    .unwrap()
                    .unwrap();
                if request.len() >= end + 4 + length {
                    break;
                }
            }
        }
        request_tx
            .send(String::from_utf8(request).unwrap())
            .unwrap();
        socket.write_all(format!(
            "HTTP/1.1 {status} Test\r\nContent-Type: application/jsonl\r\nTransfer-Encoding: chunked\r\n{headers}\r\n"
        ).as_bytes()).await.unwrap();
        if !first.is_empty() {
            socket
                .write_all(format!("{:x}\r\n", first.len()).as_bytes())
                .await
                .unwrap();
            socket.write_all(first).await.unwrap();
            socket.write_all(b"\r\n").await.unwrap();
        }
        if resume_rx.await.is_err() {
            return;
        }
        if !last.is_empty() {
            socket
                .write_all(format!("{:x}\r\n", last.len()).as_bytes())
                .await
                .unwrap();
            socket.write_all(last).await.unwrap();
            socket.write_all(b"\r\n").await.unwrap();
        }
        socket.write_all(b"0\r\n\r\n").await.unwrap();
    });
    (url, request_rx, resume_tx, server)
}

#[tokio::test]
#[cfg(any(unix, windows))]
async fn default_authorization_uses_the_local_public_key() {
    const CHILD_HOME: &str = "ASIMOV_REMOTE_TEST_HOME";
    const PUBLIC_KEY: &str = "3qbR1eZRqXUWroWKKYhbDmR3FfqTHfqSU8zZSxtANzYh";

    // Isolate identity lookup from the developer's home and native keyring.
    let Some(home) = std::env::var_os(CHILD_HOME) else {
        let home = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "http::tests::default_authorization_uses_the_local_public_key",
                "--nocapture",
            ])
            .env(CHILD_HOME, home.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("ASIMOV_KEYRING_BACKEND", "invalid")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!home.path().join(".asimov/.keyring").exists());
        return;
    };
    let home = std::path::PathBuf::from(home);
    assert_eq!(std::env::home_dir().unwrap(), home);
    let directory = home.join(".asimov/keyring");
    std::fs::create_dir_all(&directory).unwrap();
    let user = whoami::username().unwrap_or_else(|_| "default".into());
    let path = directory.join(user);
    std::fs::write(&path, format!("ⒶY{PUBLIC_KEY}\n")).unwrap();

    for endpoint in ["fetch", "list"] {
        let (url, request, resume, server) = http1_server(200, b"", b"").await;
        let executor = Executor::new(url, None).unwrap();
        let mut stream = timeout(DEADLINE, executor.post_jsonl(endpoint, &json!({})))
            .await
            .unwrap()
            .unwrap();
        let request = timeout(DEADLINE, request).await.unwrap().unwrap();
        let (headers, _) = request.split_once("\r\n\r\n").unwrap();
        let authorization = headers.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("authorization")
                .then_some(value.trim())
        });
        assert_eq!(authorization, Some(format!("Bearer {PUBLIC_KEY}").as_str()));
        resume.send(()).unwrap();
        assert!(timeout(DEADLINE, stream.next()).await.unwrap().is_none());
        server.await.unwrap();
    }

    // A malformed cache or unavailable backend must not produce an anonymous
    // executor, while explicit tokens must not require a local identity.
    std::fs::write(&path, "invalid public key").unwrap();
    assert!(matches!(
        Executor::new("http://127.0.0.1:1", None),
        Err(Error::Keyring(asimov_keyring::KeyringError::KeyError(_)))
    ));
    assert!(Executor::new("http://127.0.0.1:1", Some("explicit-token")).is_ok());
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(
        Executor::new("http://127.0.0.1:1", None),
        Err(Error::Keyring(asimov_keyring::KeyringError::KeyringError(
            _
        )))
    ));
    assert!(Executor::new("http://127.0.0.1:1", Some("explicit-token")).is_ok());
}

#[test]
#[cfg(all(
    unix,
    not(target_vendor = "apple"),
    not(target_os = "android"),
    not(target_arch = "wasm32")
))]
fn empty_or_missing_system_roots_are_setup_errors() {
    const CHILD: &str = "ASIMOV_REMOTE_TEST_EMPTY_ROOTS";
    if std::env::var_os(CHILD).is_some() {
        assert!(matches!(
            Executor::new("https://example.invalid", Some("token")),
            Err(Error::Tls(_))
        ));
        return;
    }

    // Isolate CA environment overrides from concurrently running tests.
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("empty.pem"), b"").unwrap();
    for file in ["empty.pem", "missing.pem"] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "http::tests::empty_or_missing_system_roots_are_setup_errors",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("SSL_CERT_FILE", directory.path().join(file))
            .env("SSL_CERT_DIR", directory.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[tokio::test]
async fn patterns_post_authenticated_json_and_stream_raw_batches_before_eof() {
    async fn fetch(
        operation: &mut impl asimov_patterns::Fetcher<JsonlStream, Error = Error>,
    ) -> JsonlStream {
        operation.execute().await.unwrap()
    }
    async fn list(
        operation: &mut impl asimov_patterns::Lister<JsonlStream, Error = Error>,
    ) -> JsonlStream {
        operation.execute().await.unwrap()
    }
    for endpoint in ["fetch", "list"] {
        let (base_url, request, resume, server) = http1_server(200, b"\n{}\r\n", b"\xfftail").await;
        let executor = Executor::new(format!("{base_url}/"), Some("test-token")).unwrap();
        let expected = if endpoint == "fetch" {
            json!({
                "urls": ["https://example.com/alice", "https://example.com/bob"],
                "options": {"output": "jsonl"},
            })
        } else {
            json!({"url": "https://example.com/profile", "options": {"offset": 2, "limit": 3}})
        };
        let mut records = timeout(DEADLINE, async {
            if endpoint == "fetch" {
                fetch(&mut Fetcher::new(
                    executor,
                    serde_json::from_value(expected.clone()).unwrap(),
                ))
                .await
            } else {
                list(&mut Lister::new(
                    executor,
                    serde_json::from_value(expected.clone()).unwrap(),
                ))
                .await
            }
        })
        .await
        .unwrap();
        let request = timeout(DEADLINE, request).await.unwrap().unwrap();
        let (headers, body) = request.split_once("\r\n\r\n").unwrap();
        digest::assert_default_digest(headers, body.as_bytes());
        let headers = headers.to_ascii_lowercase();
        assert!(headers.starts_with(&format!("post /api/{endpoint} http/1.1\r\n")));
        assert!(headers.contains("\r\nauthorization: bearer test-token"));
        assert!(headers.contains("\r\naccept: application/jsonl"));
        assert!(headers.contains("\r\naccept-encoding: gzip\r\n"));
        assert!(headers.contains("\r\ncontent-type: application/json"));
        assert_eq!(serde_json::from_str::<Value>(body).unwrap(), expected);

        let batch = timeout(DEADLINE, records.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            batch.lines().collect::<Vec<_>>(),
            vec![b"\n".as_slice(), b"{}\r\n"]
        );
        resume.send(()).unwrap();
        let batch = timeout(DEADLINE, records.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            batch.lines().collect::<Vec<_>>(),
            vec![b"\xfftail".as_slice()]
        );
        assert!(records.next().await.is_none());
        server.await.unwrap();
    }
}

/// `content` in gzip, split in two, to send as a response's two chunks.
fn gzip(content: &[u8]) -> (&'static [u8], &'static [u8]) {
    use std::io::Write as _;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(content).unwrap();
    let gzip = Vec::leak(encoder.finish().unwrap());
    gzip.split_at(gzip.len() / 2)
}

#[tokio::test]
async fn gzip_responses_are_decoded_and_other_codings_are_startup_errors() {
    let (first, last) = gzip(b"{}\n[]\n");
    let (url, _request, resume, server) =
        http1_server_with_headers(200, "Content-Encoding: gzip\r\n", first, last).await;
    let executor = Executor::new(url, Some("token")).unwrap();
    let mut records = timeout(DEADLINE, executor.post_jsonl("fetch", &json!({})))
        .await
        .unwrap()
        .unwrap();
    resume.send(()).unwrap();
    let mut lines = Vec::new();
    while let Some(batch) = timeout(DEADLINE, records.next()).await.unwrap() {
        lines.extend(batch.unwrap().lines().map(<[u8]>::to_vec));
    }
    assert_eq!(lines, [b"{}\n".to_vec(), b"[]\n".to_vec()]);
    server.await.unwrap();

    // Truncated gzip fails at its end:
    let (url, _request, resume, server) =
        http1_server_with_headers(200, "Content-Encoding: gzip\r\n", first, b"").await;
    let executor = Executor::new(url, Some("token")).unwrap();
    let mut records = timeout(DEADLINE, executor.post_jsonl("fetch", &json!({})))
        .await
        .unwrap()
        .unwrap();
    resume.send(()).unwrap();
    let mut failure = None;
    while let Some(batch) = timeout(DEADLINE, records.next()).await.unwrap() {
        if let Err(error) = batch {
            failure = Some(error);
        }
    }
    assert!(matches!(
        failure,
        Some(Error::Decoding(asimov_http::body::CodingError::Gzip(_)))
    ));
    server.await.unwrap();

    for coding in ["br", "zstd", "gzip, gzip"] {
        let (url, _request, resume, server) =
            http1_server_with_headers(200, &format!("Content-Encoding: {coding}\r\n"), b"x", b"")
                .await;
        let executor = Executor::new(url, Some("token")).unwrap();
        let result = timeout(DEADLINE, executor.post_jsonl("fetch", &json!({})))
            .await
            .unwrap();
        assert!(
            matches!(
                result,
                Err(Error::Decoding(
                    asimov_http::body::CodingError::Unsupported(_)
                ))
            ),
            "{coding}"
        );
        drop(resume);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn http_status_failure_is_a_startup_error() {
    let (url, request, resume, server) = http1_server(401, b"", b"").await;
    let executor = Executor::new(url, Some("token")).unwrap();
    let error = timeout(DEADLINE, executor.post_jsonl("fetch", &json!({})))
        .await
        .unwrap()
        .err()
        .unwrap();
    assert!(
        matches!(error, Error::Http(ref error) if error.status() == Some(reqwest::StatusCode::UNAUTHORIZED))
    );
    request.await.unwrap();
    drop(resume);
    server.await.unwrap();
}

#[tokio::test]
async fn rate_limits_preserve_retry_after_without_retrying() {
    for (status, headers, delay) in [
        (429, "Retry-After: 120\r\n", Some(Duration::from_secs(120))),
        (429, "Retry-After: 0\r\n", Some(Duration::ZERO)),
        (
            429,
            "Retry-After: Sun, 06 Nov 1994 08:49:37 GMT\r\n",
            Some(Duration::ZERO),
        ),
        (429, "Retry-After: invalid\r\n", None),
        (429, "Retry-After: 1\r\nRetry-After: 2\r\n", None),
        (429, "", None),
        (503, "Retry-After: 120\r\n", None),
    ] {
        let (url, request, resume, server) =
            http1_server_with_headers(status, headers, b"", b"").await;
        let executor = Executor::new(url, Some("token")).unwrap();
        let error = timeout(DEADLINE, executor.post_jsonl("fetch", &json!({})))
            .await
            .unwrap()
            .err()
            .unwrap();
        assert_eq!(error.retry_after(), delay, "{headers}");
        if status == 429 {
            assert!(matches!(error, Error::RateLimited { .. }));
        } else {
            assert!(matches!(error, Error::Http(_)));
        }
        request.await.unwrap();
        drop(resume);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn truncated_body_flushes_complete_records_then_reports_failure() {
    let (url, request, resume, server) = http1_server(200, b"{}\npartial", b"").await;
    let executor = Executor::new(url, Some("token")).unwrap();
    let mut batches = executor.post_jsonl("fetch", &json!({})).await.unwrap();
    request.await.unwrap();
    drop(resume); // Close without the terminating HTTP chunk.
    server.await.unwrap();
    let batch = timeout(DEADLINE, batches.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(batch.lines().collect::<Vec<_>>(), vec![b"{}\n".as_slice()]);
    assert!(matches!(batches.next().await, Some(Err(Error::Http(_)))));
    assert!(batches.next().await.is_none());
}

#[tokio::test]
async fn unsupported_fetcher_options_do_not_start_requests() {
    let executor = Executor::new("http://127.0.0.1:1", Some("token")).unwrap();
    for (options, expected) in [
        (FetcherOptions::builder().output("turtle").build(), "output"),
        (FetcherOptions::builder().other("--custom").build(), "other"),
    ] {
        let request = FetcherRequest::new("https://example.com", options);
        let mut operation = Fetcher::new(executor.clone(), request);
        assert!(matches!(
            operation.execute().await,
            Err(Error::UnsupportedOption(actual)) if actual == expected
        ));
    }
}

#[tokio::test]
async fn fetcher_forwards_flattened_options_and_omits_unset_fields() {
    for (max_age, jev, jq, deadline, expected) in [
        (None, None, None, None, json!({"urls": ["example:"]})),
        (
            Some(Duration::ZERO),
            None,
            None,
            None,
            json!({"urls": ["example:"], "options": {"max-age": "0s"}}),
        ),
        (
            None,
            Some(""),
            None,
            None,
            json!({"urls": ["example:"], "options": {"jev": ""}}),
        ),
        (
            None,
            None,
            Some(""),
            None,
            json!({"urls": ["example:"], "options": {"jq": ""}}),
        ),
        (
            None,
            None,
            None,
            Some(Duration::ZERO),
            json!({"urls": ["example:"], "options": {"deadline": "0s"}}),
        ),
        (
            Some(Duration::new(90, 123_456_789)),
            Some("The name is \"Українське\""),
            Some("select(.name == \"Ada Lovelace\")"),
            Some(Duration::from_nanos(1)),
            json!({
                "urls": ["example:"],
                "options": {
                    "max-age": "1m 30s 123ms 456us 789ns",
                    "jev": "The name is \"Українське\"",
                    "jq": "select(.name == \"Ada Lovelace\")",
                    "deadline": "1ns",
                },
            }),
        ),
    ] {
        let (url, request, resume, server) = http1_server(200, b"", b"").await;
        let body = FetcherRequest::new("example:", FetcherOptions::default())
            .with_caching(CachingOptions::builder().maybe_max_age(max_age).build())
            .with_filtering(
                FilteringOptions::builder()
                    .maybe_jev(jev)
                    .maybe_jq(jq)
                    .build(),
            )
            .with_timing(TimingOptions::builder().maybe_deadline(deadline).build());
        let mut operation = Fetcher::new(Executor::new(url, Some("token")).unwrap(), body);
        let mut stream = timeout(DEADLINE, operation.execute())
            .await
            .unwrap()
            .unwrap();
        let request = timeout(DEADLINE, request).await.unwrap().unwrap();
        let (headers, body) = request.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("POST /api/fetch HTTP/1.1"));
        assert_eq!(serde_json::from_str::<Value>(body).unwrap(), expected);
        resume.send(()).unwrap();
        assert!(timeout(DEADLINE, stream.next()).await.unwrap().is_none());
        server.await.unwrap();
    }
}

#[test]
fn configuration_supports_prefixes_and_redacts_token() {
    let executor = Executor::new(
        "https://example.com/api?ignored=1#ignored",
        Some("secret-token"),
    )
    .unwrap();
    assert_eq!(executor.base_url().as_str(), "https://example.com/api/");
    assert!(!format!("{executor:?}").contains("secret-token"));
    for url in ["invalid", "file:///tmp/example", "mailto:me@example.com"] {
        assert!(Executor::new(url, Some("token")).is_err());
    }
}

#[tokio::test]
async fn json_selection_is_forwarded_for_fetch_and_list() {
    for listing in [false, true] {
        let response = b"{\"name\":\"remote\",\"extra\":true}\n";
        let (url, request, resume, server) = http1_server(200, response, b"").await;
        let executor = Executor::new(url, Some("token")).unwrap();
        let filtering = FilteringOptions::builder()
            .json(vec!["name".into(), "@id".into()])
            .build();
        let mut stream = timeout(DEADLINE, async {
            if listing {
                let body = ListerRequest::<String>::new("example:", Default::default())
                    .with_filtering(filtering);
                super::Lister::new(executor, body).execute().await
            } else {
                let body =
                    FetcherRequest::new("example:", Default::default()).with_filtering(filtering);
                Fetcher::new(executor, body).execute().await
            }
        })
        .await
        .unwrap()
        .unwrap();
        let request = timeout(DEADLINE, request).await.unwrap().unwrap();
        let (headers, body) = request.split_once("\r\n\r\n").unwrap();
        let expected = if listing {
            assert!(headers.starts_with("POST /api/list HTTP/1.1"));
            json!({"url": "example:", "options": {"json": ["name", "@id"]}})
        } else {
            assert!(headers.starts_with("POST /api/fetch HTTP/1.1"));
            json!({"urls": ["example:"], "options": {"json": ["name", "@id"]}})
        };
        assert_eq!(serde_json::from_str::<Value>(body).unwrap(), expected);
        resume.send(()).unwrap();
        let mut bytes = Vec::new();
        while let Some(batch) = timeout(DEADLINE, stream.next()).await.unwrap() {
            for line in batch.unwrap().lines() {
                bytes.extend_from_slice(line);
            }
        }
        // Selection belongs to the endpoint; the transport preserves its bytes.
        assert_eq!(bytes, response);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn typed_lister_forwards_all_options_and_preserves_response_bytes() {
    async fn execute(
        operation: &mut impl asimov_patterns::Lister<JsonlStream, Error = Error>,
    ) -> JsonlStream {
        operation.execute().await.unwrap()
    }

    for (output, name) in [
        (OutputFormat::Jsonl, "jsonl"),
        (OutputFormat::Other(Format::JsonlAlias), "jsonl"),
        (OutputFormat::Url, "url"),
        (OutputFormat::Other(Format::Csv), "csv"),
    ] {
        let (url, request, resume, server) = http1_server(200, b"{}\r\n", b"\xfftail").await;
        let body = ListerRequest::new(
            "https://example.com/collection",
            ListerOptions::<Property, Format>::builder()
                .sort(
                    vec![
                        (Property::Name, true).into(),
                        (Property::FirstName, false).into(),
                    ]
                    .into(),
                )
                .before("urn:entry:9")
                .after("urn:entry:1")
                .offset(0)
                .limit(0)
                .output(output)
                .other("--custom")
                .other("literal argument")
                .other("")
                .build(),
        )
        .with_caching(
            CachingOptions::builder()
                .max_age(Duration::from_secs(3600))
                .build(),
        )
        .with_filtering(
            FilteringOptions::builder()
                .jev("The name is Ukrainian")
                .json(vec!["name".into()])
                .jq("select(.name)")
                .build(),
        )
        .with_timing(TimingOptions::builder().deadline(Duration::ZERO).build());
        let mut lister = super::Lister::new(Executor::new(url, Some("token")).unwrap(), body);
        assert_eq!(
            lister.capabilities(),
            ListerCapabilities {
                sort: OptionSupport::Supported,
                before: OptionSupport::Supported,
                after: OptionSupport::Supported,
                offset: OptionSupport::Supported,
                limit: OptionSupport::Supported,
            }
        );
        let mut stream = timeout(DEADLINE, execute(&mut lister)).await.unwrap();
        let request = timeout(DEADLINE, request).await.unwrap().unwrap();
        let (headers, body) = request.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("POST /api/list HTTP/1.1"));
        assert_eq!(
            serde_json::from_str::<Value>(body).unwrap(),
            json!({
                "url": "https://example.com/collection",
                "options": {
                    "sort": "-name,first-name",
                    "before": "urn:entry:9",
                    "after": "urn:entry:1",
                    "offset": 0,
                    "limit": 0,
                    "output": name,
                    "other": ["--custom", "literal argument", ""],
                    "max-age": "1h",
                    "jev": "The name is Ukrainian",
                    "json": ["name"],
                    "jq": "select(.name)",
                    "deadline": "0s",
                },
            })
        );
        let batch = timeout(DEADLINE, stream.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(batch.lines().collect::<Vec<_>>(), [b"{}\r\n".as_slice()]);
        resume.send(()).unwrap();
        let batch = timeout(DEADLINE, stream.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(batch.lines().collect::<Vec<_>>(), [b"\xfftail".as_slice()]);
        assert!(stream.next().await.is_none());
        server.await.unwrap();
    }
}

#[tokio::test]
async fn absent_options_are_omitted_but_explicit_values_are_forwarded() {
    let cases: Vec<(ListerOptions, Value)> = vec![
        (ListerOptions::default(), json!({"url": "example:"})),
        (
            ListerOptions::builder()
                .sort("-name,+first-name".parse().unwrap())
                .build(),
            json!({"url": "example:", "options": {"sort": "-name,first-name"}}),
        ),
        (
            ListerOptions::builder().sort(Vec::new().into()).build(),
            json!({"url": "example:", "options": {"sort": ""}}),
        ),
        (
            ListerOptions::builder().before("urn:entry:2").build(),
            json!({"url": "example:", "options": {"before": "urn:entry:2"}}),
        ),
        (
            ListerOptions::builder().after("urn:entry:1").build(),
            json!({"url": "example:", "options": {"after": "urn:entry:1"}}),
        ),
        (
            ListerOptions::builder().offset(0).build(),
            json!({"url": "example:", "options": {"offset": 0}}),
        ),
        (
            ListerOptions::builder().limit(0).build(),
            json!({"url": "example:", "options": {"limit": 0}}),
        ),
        (
            ListerOptions::builder().output("turtle").build(),
            json!({"url": "example:", "options": {"output": "turtle"}}),
        ),
        (
            ListerOptions::builder().other("").build(),
            json!({"url": "example:", "options": {"other": [""]}}),
        ),
    ];
    for (options, expected) in cases {
        let (url, request, resume, server) = http1_server(200, b"", b"").await;
        let mut operation = Lister::new(
            Executor::new(url, Some("token")).unwrap(),
            ListerRequest::new("example:", options),
        );
        let mut stream = timeout(DEADLINE, operation.execute())
            .await
            .unwrap()
            .unwrap();
        let request = timeout(DEADLINE, request).await.unwrap().unwrap();
        let (_, body) = request.split_once("\r\n\r\n").unwrap();
        assert_eq!(serde_json::from_str::<Value>(body).unwrap(), expected);
        resume.send(()).unwrap();
        assert!(timeout(DEADLINE, stream.next()).await.unwrap().is_none());
        server.await.unwrap();
    }
}

#[tokio::test]
async fn lister_forwards_shared_options_without_pattern_options() {
    for (max_age, jev, jq, deadline, expected) in [
        (
            Some(Duration::ZERO),
            None,
            None,
            None,
            json!({"max-age": "0s"}),
        ),
        (None, Some(""), None, None, json!({"jev": ""})),
        (None, None, Some(""), None, json!({"jq": ""})),
        (
            None,
            None,
            None,
            Some(Duration::ZERO),
            json!({"deadline": "0s"}),
        ),
        (
            Some(Duration::from_nanos(1)),
            Some("The name is \"Українське\""),
            Some("select(.name == \"Ada Lovelace\")"),
            Some(Duration::new(90, 123_456_789)),
            json!({
                "max-age": "1ns",
                "jev": "The name is \"Українське\"",
                "jq": "select(.name == \"Ada Lovelace\")",
                "deadline": "1m 30s 123ms 456us 789ns",
            }),
        ),
    ] {
        let (url, request, resume, server) = http1_server(200, b"", b"").await;
        let body = ListerRequest::new("example:", ListerOptions::default())
            .with_caching(CachingOptions::builder().maybe_max_age(max_age).build())
            .with_filtering(
                FilteringOptions::builder()
                    .maybe_jev(jev)
                    .maybe_jq(jq)
                    .build(),
            )
            .with_timing(TimingOptions::builder().maybe_deadline(deadline).build());
        let mut operation = Lister::new(Executor::new(url, Some("token")).unwrap(), body);
        let mut stream = timeout(DEADLINE, operation.execute())
            .await
            .unwrap()
            .unwrap();
        let request = timeout(DEADLINE, request).await.unwrap().unwrap();
        let (headers, body) = request.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("POST /api/list HTTP/1.1"));
        assert_eq!(
            serde_json::from_str::<Value>(body).unwrap(),
            json!({"url": "example:", "options": expected})
        );
        resume.send(()).unwrap();
        assert!(timeout(DEADLINE, stream.next()).await.unwrap().is_none());
        server.await.unwrap();
    }
}

#[tokio::test]
async fn endpoint_option_rejections_are_reported_as_http_errors() {
    let (url, request, resume, server) = http1_server(400, b"", b"").await;
    let mut operation = Lister::new(
        Executor::new(url, Some("token")).unwrap(),
        ListerRequest::new(
            "example:",
            ListerOptions::builder()
                .limit(0)
                .output("turtle")
                .other("--custom")
                .build(),
        ),
    );
    let error = timeout(DEADLINE, operation.execute())
        .await
        .unwrap()
        .err()
        .unwrap();
    assert!(matches!(error, Error::Http(ref error)
        if error.status() == Some(reqwest::StatusCode::BAD_REQUEST)));
    let request = timeout(DEADLINE, request).await.unwrap().unwrap();
    let (_, body) = request.split_once("\r\n\r\n").unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(body).unwrap(),
        json!({
            "url": "example:",
            "options": {"limit": 0, "output": "turtle", "other": ["--custom"]},
        })
    );
    drop(resume);
    server.await.unwrap();
}

#[tokio::test]
async fn http2_requests_can_reuse_the_same_operation() {
    // Reuse the same configured operation against two requests on one service.
    use asimov_flow::Bytes;
    use http_body_util::{BodyExt, Full};
    use hyper::{Response, service::service_fn};
    use hyper_util::rt::{TokioExecutor, TokioIo};

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut executor = Executor::new(
        format!("http://{}", listener.local_addr().unwrap()),
        Some("token"),
    )
    .unwrap();
    // h2c isolates HTTP/2 framing from TLS certificate provisioning in this test.
    // Production uses the executor's rustls/ALPN configuration above.
    executor.client = Client::builder().http2_prior_knowledge().build().unwrap();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        hyper::server::conn::http2::Builder::new(TokioExecutor::new())
            .serve_connection(
                TokioIo::new(socket),
                service_fn(
                    |request: hyper::Request<hyper::body::Incoming>| async move {
                        assert_eq!(request.version(), hyper::Version::HTTP_2);
                        assert_eq!(request.uri().path(), "/fetch");
                        assert_eq!(request.headers()["authorization"], "Bearer token");
                        assert_eq!(
                            request.headers().get_all("content-digest").iter().count(),
                            1
                        );
                        let digest = request.headers()["content-digest"].clone();
                        let bytes = request.into_body().collect().await.unwrap().to_bytes();
                        assert_eq!(digest, digest::sha256_field(&bytes));
                        assert_eq!(
                            serde_json::from_slice::<Value>(&bytes).unwrap(),
                            json!({
                                "urls": ["https://example.com"],
                                "options": {"max-age": "1h", "jq": ".", "deadline": "30s"},
                            })
                        );
                        Ok::<_, Infallible>(
                            Response::builder()
                                .header("content-type", "application/jsonl")
                                .body(Full::new(Bytes::from_static(b"{}\n[]\n")))
                                .unwrap(),
                        )
                    },
                ),
            )
            .await
            .unwrap();
    });
    let request = FetcherRequest::new("https://example.com", Default::default())
        .with_caching(
            CachingOptions::builder()
                .max_age(Duration::from_secs(3600))
                .build(),
        )
        .with_filtering(FilteringOptions::builder().jq(".").build())
        .with_timing(
            TimingOptions::builder()
                .deadline(Duration::from_secs(30))
                .build(),
        );
    let mut operation = Fetcher::new(executor, request);
    for _ in 0..2 {
        let mut stream = timeout(DEADLINE, operation.execute())
            .await
            .unwrap()
            .unwrap();
        let mut bytes = Vec::new();
        while let Some(batch) = timeout(DEADLINE, stream.next()).await.unwrap() {
            for line in batch.unwrap().lines() {
                bytes.extend_from_slice(line);
            }
        }
        assert_eq!(bytes, b"{}\n[]\n");
    }
    drop(operation);
    server.abort();
    let _ = server.await;
}
