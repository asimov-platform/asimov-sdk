# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## Unreleased
### Added
- asimov-http: `body::DecodingBody` decodes a gzip response after
  `VerifyingBody` verifies it as sent, under the new `gzip` feature, which is
  enabled by default
- asimov-id: `PublicKey::to_iri` and `PublicKeyEncoding::Iri` give a key's
  IRI, `asimov://` followed by the key in Base58, to name it in RDF
- asimov-keyring: `Keyring::set_secret`, `get_secret`, and `delete_secret`
  keep named text secrets, such as passwords, beside a user's keys
- asimov-keyring: `Keyring::has_secret` tells whether a user has a named
  secret without reading it, so that the macOS keychain does not ask to
  release it
- asimov-keyring: `Keyring::builder` opens a keyring with a state directory,
  service, or backend store of the caller's choosing, under the new `builder`
  feature, which is enabled by default
- asimov-keyring: `Keyring::builder` takes a `KeyringBackend`, which
  `ASIMOV_KEYRING_BACKEND` does not override and which never falls back to
  another, so that an application can keep its secrets out of files
- asimov-social: `XId`, `GithubId`, `InstagramId`, `LinkedinId`, `LumaId`,
  and `TelegramId` name accounts by the IDs that their platforms give them,
  from `known-types` 0.2.1

### Fixed
- asimov-remote: requests accept gzip, and a gzip response is decoded after
  its verification, so that a response verifies behind a proxy that asks the
  service for gzip and decompresses it for other clients, as Cloudflare does
- asimov-social: `YoutubeHandle` accepts combining marks, as handles in
  scripts such as Hindi have, and compares handles ignoring case, as
  YouTube does
- asimov-social: `GitlabHandle` accepts the legacy usernames that GitLab
  still has, such as `_`, `.a`, and `A-`, and compares handles ignoring
  case, as GitLab does
- asimov-social: `TiktokHandle` accepts the legacy usernames that TikTok
  still has, such as `a` and `a.`, and normalizes them to lowercase, as
  TikTok does
- asimov-social: `TwitchHandle` accepts logins shorter than 4 characters,
  such as `x`, and normalizes them to lowercase, as Twitch does
- asimov-social: `RedditHandle` accepts usernames shorter than 3 characters,
  such as `pg`, and compares handles ignoring case, as Reddit does

### Changed
- asimov-social: `BlueskyHandle` rejects handles under the top-level domains
  that the AT Protocol disallows, such as `.local`, and normalizes handles
  to lowercase, as the protocol says to
- asimov-social: `SubstackHandle` takes 1–32 letters or digits, as
  Substack's handles do, and normalizes them to lowercase, as Substack does
- asimov-social: `PinterestHandle` rejects usernames of digits alone, as
  Pinterest does
- asimov-social: `ThreadsHandle` normalizes usernames to lowercase, as
  Instagram does
- asimov-social: Upgrade `known-types` to 0.2.0, whose handle types follow
  each platform's rules more closely: they accept more of the handles that
  GitHub, Telegram, WhatsApp, and Facebook have, and check those of Luma,
  local.ai, and Intro.co as those platforms do, so that a
  `SocialLink::LumaProfile` that holds a `usr-` ID no longer converts to a
  `SocialHandle`
- asimov-prompt, asimov-server: Upgrade `known-types-openai` from 0.0.8 to
  0.2.0, whose OpenAI types `asimov-prompt` converts to and from, and which
  no longer depends on bincode or rasn

## 25.9.1 - 2026-11-16
### Added
- asimov-http: `OriginProxy::client_builder` for origin-scoped reqwest
  clients with standard connect and read limits
- asimov-http: `OriginProxy::client_builder_with` and `ClientOptions` for
  other client limits and custom DNS resolvers
- asimov-http: `ProxyOptions::credentials` authenticates to the selected
  proxy without percent-encoding credentials into its URL
- asimov-http: Re-export `reqwest` (with HTTP/2, JSON, and streaming bodies)
  under the `reqwest` feature
- asimov-protocol: Relay connections use the system proxy when all default
  relays share one HTTP(S) proxy
- asimov-proxy: `ProxyOptions::header_timeout` disconnects clients that send
  request headers too slowly; previously these were never limited
- asimov-proxy: `ProxyOptions::max_concurrent_requests` (32 by default)
  rejects requests over the limit with HTTP 503
- asimov-proxy: `ProxyOptions::body_timeout` limits request uploads, which
  receive HTTP 408 on expiry
- asimov-proxy: `ProxyOptions::idle_timeout` aborts stalled response streams,
  which no longer delay graceful shutdown indefinitely
### Changed
- asimov-http: `proxy::ProxyOptions` is `#[non_exhaustive]`; construct it with
  `ProxyOptions::new(mode)` and `with_no_proxy`, or from the default
- asimov-proxy: `openai::ProxyOptions` is `#[non_exhaustive]`; construct it
  from `ProxyOptions::default()` and assign fields
### Fixed
- asimov-cloud: Bound account balance requests with connect and read limits
- asimov-protocol: Pkarr requests through SOCKS4 proxies keep the endpoint's
  DNS resolver
- asimov-proxy: Limit every upstream connection, including ones completed in
  the background, by the upstream timeout
- asimov-module: Read configuration values through symlinked configuration,
  profile, and module directories; value files still cannot escape theirs

## 25.9.0 - 2026-10-23
### Added
- asimov-directory: Named resource collections with asynchronous access
- asimov-remote: Named remote registry and authenticated connectivity checks
  with round-trip timing
- asimov-remote: Expose `Retry-After` delays for HTTP rate limits
- asimov-http: Shared proxy support with GNOME/KDE and macOS SOCKS discovery;
  available through SDK `http-proxy` and `http-client` features
- asimov-remote, asimov-proxy: Per-client proxy selection and bypass overrides
### Changed
- asimov-config, asimov-directory: Rename directory types to `ConfigsDirectory`,
  `ModulesDirectory`, and `ProgramsDirectory`
- asimov-http: Enable `integrity` for signing and verification when disabling
  default features
- asimov-huggingface: Download/cache APIs now require `std` (on by default);
  HTTPS uses platform certificate trust
- asimov-proxy: Proxy discovery is now automatic; use `ProxyConfig::Direct` for
  direct connections. Uppercase proxy environment variables take precedence.
- asimov-cloud, asimov-module: Reject redirects for native balance requests and
  public module-index downloads
### Fixed
- Update TLS certificate verification and trusted roots for CA security fixes
- Honor system proxies for cloud, installer, module-index, model-download,
  telemetry, and peer-discovery requests
- Fix Windows proxy bypass rules, `NO_PROXY=*` for IP addresses, and SOCKS4
  connectivity
- asimov-proxy: Prevent data loss when establishing HTTP proxy tunnels
- asimov-protocol: Prevent HTTPS downgrades during peer discovery
- asimov-huggingface: Fix cache reuse, snapshot consistency, and returned paths;
  reject incomplete downloads and keep tokens scoped to the configured Hub
- asimov-module: Return HTTP setup errors instead of panicking
- asimov-telemetry: Preserve queued events when uploads are redirected

## 25.8.0 - 2026-10-18
### Added
- asimov-patterns, asimov-remote: JSON property selection for fetch/list requests,
  applied after Jev and before jq
- asimov-remote: Cached remote public-key discovery and automatic response
  verification using the operation's HTTP connection pool
- asimov-remote: SOCKS proxy support with proxy-side DNS via `socks5h://`
- asimov-remote: Configurable connection, response-header, body-idle, discovery,
  and total-operation timeouts with timeout classification
- asimov-social: Accept a configured remote executor for transport policy
### Changed
- Upgrade HTTP clients to reqwest 0.13 and Hyper 1.12; caller-supplied reqwest
  clients must use 0.13
- Cloud, installer, module-index, and telemetry HTTP clients use platform TLS
  certificate verification
- asimov-remote: Use platform TLS certificate verification; Linux/BSD require
  system or explicitly configured CA certificates
- asimov-remote: Default to 10-second connection and 60-second header/body-idle
  limits; progressing streams have no total time limit
### Fixed
- asimov-remote: Honor macOS native proxy bypass lists and simple-hostname
  exclusions for execution and identity discovery
- asimov-remote: Verify the `asimov` response signature label used by Relay
- asimov-remote: Honor native HTTP proxy settings on macOS and Windows
- asimov-remote: Keep system DNS when other dependencies enable Hickory

## 25.7.5 - 2026-10-16
### Added
- asimov-remote: Opt-in request signing and streaming response verification
- asimov-remote: RFC 9530 SHA-256 HTTP request digests with
  configurable representation digests and response-digest preferences
- asimov-http: Shared SHA-256 digests, Ed25519 HTTP message signatures, and
  streaming header/trailer verification for HTTP/1.1 and HTTP/2
- asimov-http: Runnable signed client/server examples for HTTP/1.1 and HTTP/2
### Changed
- asimov-remote: Report HTTP redirects as errors to preserve request integrity
### Fixed
- asimov-installer: Bump the zip dependency due to security advisories

## 25.7.4 - 2026-10-13
### Added
- asimov-remote: Standalone `FetcherRequest` and `ListerRequest` with JSON
  serialization and parsing through the `serde` feature
- asimov-remote, asimov-sdk: Canonical JSON request serialization (RFC 8785)
  through the opt-in `jcs` feature
- asimov-runner: `Fetcher::with_env` and `Lister::with_env` for setting
  subprocess environment variables
### Changed
- asimov-remote: Construct HTTP fetchers and listers from request values; configure
  caching, filtering, and timing on the requests
- asimov-remote: Forward explicit fetcher `jsonl` output and support multiple URLs
- asimov-social: Share remote fetch/list requests and options, with full option
  forwarding and typed listings; use Serde APIs instead of the former JSON helpers

## 25.7.3 - 2026-10-12
### Changed
- asimov-remote: Use the user's Base58 public key as the bearer token when
  `Executor::new` receives `None`
- asimov-remote: Set the HTTP User-Agent from the detected caller name
- Use dogma-uuid for UUID generation; KB UUID conversions now return
  `dogma_uuid::Uuid`
### Fixed
- asimov-keyring: Read existing public keys without accessing the system keyring

## 25.7.2 - 2026-10-07
### Changed
- asimov-remote: Make HTTP bearer tokens optional; pass `Some(token)` or `None`
  to `Executor::new`
### Fixed
- asimov-patterns, asimov-remote: Serialize the cache option as `max-age`,
  accepting `max_age` and `maxAge` as input aliases
- asimov-registry, asimov-installer: Reject executable collisions and invalid
  binary entries, roll back failed registration/uninstall, and preserve links
  reassigned to other modules during uninstall
- asimov-module: Read and resolve installed module directories while retaining
  legacy manifest lookup, and support lookup from an explicit state root
- asimov-installer: Stage upgrades before replacing working installations,
  roll back publication failures, and recover interrupted upgrades on retry

## 25.7.1 - 2026-10-06
### Added
- asimov-patterns: Serialize fetch/list and shared options for HTTP clients
- asimov-runner: Support command prefixes such as `asimov fetch` and `asimov list`
- asimov-runner: Add opt-in subprocess-tree cancellation for hosted fetch/list
- asimov-keyring: Automatically use private files in `~/.asimov/.keyring` when
  Linux kernel keyrings are unavailable, including in Docker containers
- asimov-keyring: Allow explicit backend selection with `ASIMOV_KEYRING_BACKEND`

## 25.7.0 - 2026-10-05
### Added
- asimov-proxy: Streaming OpenAI-compatible OpenRouter proxy with HTTP(S)/SOCKS5
  upstream support, configurable limits, optional body logging, and SDK export
- asimov-sdk: Expose directory APIs, including filesystem support with `std`
- asimov-core: Add portable filename-component validation
- asimov-keyring: Add `with_store` for explicit backend and cache-directory use
### Changed
- Bump RDF.rs to 0.5.0, Dogma.rs to 0.3.0, and Clientele.rs to 0.5.0
- asimov-keyring: Make `close` consume only its handle; release stores on drop
- asimov-id, asimov-kb: Require `TryFrom` for variable-length byte inputs and
  conversions from ASIMOV public keys to Iroh keys and endpoint addresses
- asimov-protocol: Require the `random` feature for `resolve_random`
- asimov-social: Include client and serialization support in the `all` feature
### Fixed
- asimov-module: Preserve all manifest dependency fields and ordered model
  choices when serializing, including during registry migration
- asimov-module: Deduplicate resolver results at their best rank, match compound
  file suffixes longest first, and leave indexes unchanged on invalid manifests
- asimov-module, asimov-keyring: Reject unsafe filename components and confine
  configuration, manifest, and public-key file access against symlink escapes
- asimov-module-kit: Apply consistent module-name validation in creation and
  linting, rejecting leading digits and names longer than 64 characters
- asimov-installer: Use GitHub release tags (`tag_name`) instead of display titles
- asimov-registry, asimov-installer, asimov-module-kit: Build without tracing
- asimov-kb, asimov-snapshot: Keep UUID and hex dependencies optional in
  `std`-only builds
- asimov-kb: Reject trailing text in ID classes and mismatched classes in typed
  ID deserialization; correct blob ID length bounds and validation pattern
- asimov-keyring: Share backend lifetimes and serialize same-user operations
  without changing the process-default keyring store
- asimov-keyring: Preserve existing identities when repairing public-key caches
  and restore prior secrets after failed rekey publication
- asimov-keyring: Report corrupt secret lengths without panicking and zeroize
  temporary secret buffers on every exit path
- asimov-prompt: Preserve system roles when converting owned OpenAI messages
- asimov-protocol: Enforce a shared 1 KiB message-body limit on send and receive,
  returning errors for oversized messages instead of panicking
- asimov-protocol: Return errors for unexpected ping responses and unsupported
  or out-of-order peer messages instead of panicking or echoing them
- asimov-protocol: Handle empty random peer selection safely, propagate CSV
  read errors, and compare owned and borrowed feature sets by their contents
- asimov-nexus: Validate exact search-vector dimensions, finite values, and
  optional score and result-count bounds
- asimov-server: Omit inbound headers from HTTP request spans to avoid leaking
  credentials
- asimov-server: Return HTTP 501 with structured errors for unsupported OpenAI
  Responses endpoints
- Fix Iroh RPC feature compatibility in workspace builds and mDNS example
  compatibility with non-exhaustive events

## 25.6.1 - 2026-10-02
### Added
- New crate: asimov-telemetry (#105)
### Changed
- asimov-patterns: Update `FetcherOptions` for recent changes
- asimov-social: Accept noncanonical inputs for `SocialLink`

## 25.6.0 - 2026-09-30
### Added
- asimov-patterns: Define `{Caching,Filtering,Timing}Options`
- asimov-patterns: Derive `clap::Args` for all options
### Changed
- asimov-social: Make `SocialLink` encode & decode URL components like handles (#95)
### Fixed
- asimov-runner: Fix Windows runner pipeline test (#94)

## 25.5.0 - 2026-09-21
### Added
- New crates: asimov-keyring, asimov-remote, asimov-social
### Changed
- API enhancements for asimov-runner and asimov-patterns

## 25.4.0 - 2026-09-10
### Added
- Add the Matcher program pattern and runner (@SamuelSarle)
### Changed
- Rename the `catalog` operation to `list` (@SamuelSarle)

## 25.3.6 - 2026-09-07
### Fixed
- Fix a Windows compile error

## 25.3.5 - 2026-09-05
### Changed
- Tighten up `BoxError` constraints (@artob)
- Add more options to `CatalogerOptions` (@artob)

## 25.3.4 - 2026-08-10
### Changed
- Distinguish an uninstalled module in `Registry::read_readme` (@SamuelSarle)

## 25.3.3 - 2026-08-07
### Changed
- Add `secret` and `optional` to module configuration variables (@SamuelSarle)

## 25.3.2 - 2026-08-06
### Changed
- Install modules as directories (@SamuelSarle)
- Bump the MSRV to Rust 1.97 (@SamuelSarle)

## 25.3.1 - 2026-08-04
### Added
- `asimov_module::Index` (@SamuelSarle)

## 25.3.0 - 2026-07-28
### Added
- `asimov_module_kit` (@oleksandrvoyager)
- `asimov_protocol::CsvHandleResolver` (@artob)
- `asimov_protocol::HandleResolver` (@artob)
- `asimov_protocol::PeerProtocol` (@artob)
- `asimov_protocol::GossipProtocol` (@artob)
### Changed
- Redefine `asimov_id::Id` (@artob)
- Rename `asimov_id::Key` to `PublicKey` (@artob)
- Rename `asimov_id::Id` to `Handle` (@artob)
- Bump many dependencies to their latest releases (@artob)

## 25.2.0 - 2026-07-03
### Added
- `asimov_config::ConfigProfile` (@artob)
- `asimov_core::ModuleName` (@artob)
- `asimov_directory::ConfigDirectory` (@artob)
- `asimov_directory::ModuleDirectory` (@artob)
- `asimov_directory::ProgramDirectory` (@artob)
- `asimov_directory::StateDirectory` (@artob)
- `asimov_directory::fs::ConfigDirectory` (@artob)
- `asimov_directory::fs::ModuleDirectory` (@artob)
- `asimov_directory::fs::ModuleManifestIterator` (@SamuelSarle)
- `asimov_directory::fs::ProgramDirectory` (@artob)
- `asimov_directory::fs::StateDirectory` (@artob)
- `asimov_kb::OrganizationId` (@artob)
- `asimov_protocol::PingProtocol` (@artob)
### Changed
- Bump the RDF.rb dependency to 0.4.4 (@artob)
- Bump the Iroh dependency to 1.0.1 (@artob)
- Bump all dependencies to their latest patch releases (@artob)
- Improve interoperability with async_graphql (@artob)

## 25.1.0 - 2026-01-30
### Added
- Export all packages from the top-level crate (@artob)
- Define types for public keys and blob IDs (@artob)
### Fixed
- Fix builds with `--no-default-features` (@artob)
- Fix builds on WebAssembly targets (@artob)
### Removed
- Houseclean obsolete code overcome by events (@artob)

## 25.0.3 - 2026-01-04
### Added
- New crates: asimov-cloud, asimov-credit, asimov-id, asimov-kb, asimov-nexus (by @artob)
### Fixed
- Update module manifest metadata to match the spec (by @artob)

## 25.0.2 - 2025-11-12
### Changed
- Switch `asimov-installer` away from using `api.github.com` endpoints (#43 by @SamuelSarle)

## 25.0.1 - 2025-11-12
### Fixed
- Fix `asimov-installer` having wrong path on Windows (@imunproductive)

## 25.0.0 - 2025-11-05
### Added
- General availability

## 25.0.0-dev.25 - 2025-11-05

### Added

- Add support for model dependencies. (#40 by @SamuelSarle)

## 25.0.0-dev.24 - 2025-10-22

### Added

- Add support for MIME types in resolver (#39 by @SamuelSarle)
- Define a `Pipeline` struct (@artob)
- Add ability to specify module registry path (#36 by @imunproductive)
- Add `asimov-huggingface` with functionality to download models and files (#38 by @oleksandrvoyager)
- Add a `normalize_module_name` helper (#35 by @SamuelSarle)

### Fixed

- Fix module manifest parsing failing if an array is empty. (#37 by @imunproductive)

## 25.0.0-dev.23 - 2025-09-23

### Changed

- Make module resolver return longer matches first (#34 by @SamuelSarle)
- Make snapshot service run cataloger when fetcher fails (#33 by @SamuelSarle)

## 25.0.0-dev.22 - 2025-09-04

### Added

- Implement a `normalize_url` helper (#32 by @SamuelSarle)

### Changed

- Update the snapshot filesystem layout (#30 by @SamuelSarle)

### Fixed

- Fix installer timeout (#31 by @SamuelSarle)
- Fix issue with leading dot in module resolver

## 25.0.0-dev.21 - 2025-08-06

### Added

- Implement time-to-live (TTL) options for snapshots (#28 by @SamuelSarle)

### Changed

- Split installer to installer and registry (#29 by @SamuelSarle)

### Fixed

- Set 0444 file permissions for snapshot files (#27 by @SamuelSarle)
- Ensure JSON manifests are newline-terminated (by @artob)

## 25.0.0-dev.20 - 2025-08-02

### Changed

- Make enabled module symlinks relative (#26 by @SamuelSarle)
- Support module manifests in both YAML and JSON format (#25 by @SamuelSarle)

### Fixed

- Use serde_yaml_ng instead of serde_yml (#24 by @imunproductive)

## 25.0.0-dev.19 - 2025-07-29

### Changed

- asimov-runner: Use `$HOME/.asimov/libexec/` binaries (#23 by @SamuelSarle)

### Added

- Add a `SkipNulls` adapter for serde_json (by @artob)

## 25.0.0-dev.18 - 2025-07-26

### Added

- asimov-installer: Implement a module installer (#22 by @SamuelSarle)

### Changed

- Disable default features in dependencies by default (by @artob)

## 25.0.0-dev.17 - 2025-07-22

### Added

- Add read methods to the snapshotter. (#21 by @SamuelSarle)

### Fixed

- Fix asimov-snapshot on Windows (by @imunproductive)

## 25.0.0-dev.16 - 2025-07-21

### Added

- Implement a snapshot service (#20 by @SamuelSarle)

### Changed

- Improve builder usability (by @artob)
- Pass program options through the executor (by @artob)

## 25.0.0-dev.15 - 2025-07-18

### Changed

- Enhance the module resolver (#18 by @SamuelSarle)
- Convert to `SysexitsError` from asimov-module errors (#19 by @SamuelSarle)
- Overhaul of asimov-patterns (by @artob)
- Overhaul of asimov-runner (by @artob)

## 25.0.0-dev.14 - 2025-07-14

### Added

- No-op tracing macros when tracing is disabled (by @artob)
- Support module configuration in manifests (#16 by @SamuelSarle)
- Support for environment variables in module configuration (#17 by @SamuelSarle)

### Fixed

- `asimov_root()` on Windows (#15 by @imunproductive)
- Build error when building without default features (by @artob)

## 25.0.0-dev.13 - 2025-07-01

### Added

- `asimov_module::init_tracing_subscriber` (#13)

## 25.0.0-dev.12 - 2025-06-27

### Changed

- Bump the Clientele.rs dependency

### Added

- Resolve file extensions as well (#11)

### Fixed

- Prefixes mangling patterns (#12)

## 25.0.0-dev.11 - 2025-06-19

### Changed

- Update project links

### Added

- `asimov_module::ModuleManifest` (#10)

## 25.0.0-dev.10 - 2025-06-18

### Changed

- Implement a module resolver (#8)

### Added

- Implement an MCP server (#6)

### Fixed

- Fix `PythonEnv::initialize` (#9)

## 25.0.0-dev.9 - 2025-05-30

## 25.0.0-dev.8 - 2025-05-23

## 25.0.0-dev.7 - 2025-05-19

## 25.0.0-dev.6 - 2025-05-15

## 25.0.0-dev.5 - 2025-04-25

## 25.0.0-dev.4 - 2025-04-25

## 25.0.0-dev.3 - 2025-04-21

## 25.0.0-dev.2 - 2025-04-21

## 25.0.0-dev.1 - 2025-04-14

## 25.0.0-dev.0 - 2025-01-01

## 24.0.0-dev.22 - 2024-10-17

## 24.0.0-dev.21 - 2024-10-09

### Changed

- Flow: Upgrade to Protoflow 0.4.1

## 24.0.0-dev.20 - 2024-10-01

### Changed

- Flow: Upgrade to Protoflow 0.4.0

## 24.0.0-dev.19 - 2024-09-25

### Changed

- Flow: Upgrade to Protoflow 0.3.1

## 24.0.0-dev.18 - 2024-09-20

## 24.0.0-dev.17 - 2024-09-19

## 24.0.0-dev.16 - 2024-09-17

## 24.0.0-dev.15 - 2024-09-12

## 24.0.0-dev.14 - 2024-09-09

### Changed

- Flow: Upgrade to Protoflow 0.3.0

## 24.0.0-dev.13 - 2024-09-07

## 24.0.0-dev.12 - 2024-09-06

## 24.0.0-dev.11 - 2024-09-06

## 24.0.0-dev.10 - 2024-09-05

## 24.0.0-dev.9 - 2024-09-05

### Changed

- Flow: Upgrade to Protoflow 0.2.1

## 24.0.0-dev.8 - 2024-08-21

### Changed

- Flow: Upgrade to Protoflow 0.2.0

## 24.0.0-dev.7 - 2024-08-09

### Added

- Flow: `MpscTransport` transport implementation
- Flow: `#[derive(Block)]` now implements `sysml_model` traits

## 24.0.0-dev.6 - 2024-08-02

### Changed

- Flow: Blocks now return a `BlockResult` (a typedef for `Result<(), BlockError>`)
- Flow: `InputPort#receive()` now renamed to `InputPort#recv()`

### Added

- Flow: `BlockError::Panic` error
- Flow: `Buffer` block type
- Flow: `Message` trait, combining `prost::Message`, `Clone`, and `Default`
- Flow: `System::build()` DSL
- Flow: `Transport` interface, and `MockTransport` implementation

## 24.0.0-dev.5 - 2024-07-29

## 24.0.0-dev.4 - 2024-07-26

### Changed

- Flow: `Block#execute` parameters have changed

## 24.0.0-dev.3 - 2024-07-25

### Fixed

- Flow: fix build issues due to the `alloc` crate

### Added

- Flow: mock transport for testing
- Flow: `Const` and `Random` blocks

## 24.0.0-dev.2 - 2024-07-24

### Added

- Flow: `derive` feature
- Flow: `#[derive(Block)]` macro
- Flow: `#[derive(FunctionBlock)]` macro
- Flow: `BlockDescriptor` trait
- Flow: `BlockError` enum
- Flow: `PortError` enum

### Changed

- Flow: scheduler methods now return a `Result`

## 24.0.0-dev.1 - 2024-07-23

### Changed

- Flow: `Block#execute` now returns a `Result`
- Flow: `Block#execute` now takes a parameter

## 24.0.0-dev.0 - 2024-06-29
