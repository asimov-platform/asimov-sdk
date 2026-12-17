// This is free and unencumbered software released into the public domain.

//! Account identifiers for platforms without a `known-types` handle wrapper.
//!
//! Parsers accept percent-encoded UTF-8 and retain decoded identifiers.

use alloc::string::{String, ToString};
use core::str::FromStr;
use derive_more::Display;
use known_types::handle::ParseHandleError;

// Keep identifiers private so conversions cannot bypass the parser.
//
// The case mode says how a type treats case, as its platform does: `exact`
// compares spelling as is; `lowercase` normalizes ASCII letters to lowercase
// before validating; `ignore_case` preserves spelling but compares, orders,
// and hashes by its lowercase form, as `char::to_lowercase` gives it.
macro_rules! handle_type {
    (@normalize lowercase, $input:expr) => {
        $input.to_ascii_lowercase()
    };
    (@normalize $case:ident, $input:expr) => {
        $input.to_string()
    };
    (@compare $feature:literal, $name:ident, ignore_case) => {
        #[cfg(feature = $feature)]
        impl $name {
            fn folded(&self) -> impl Iterator<Item = char> + '_ {
                self.0.chars().flat_map(char::to_lowercase)
            }
        }

        #[cfg(feature = $feature)]
        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                self.folded().eq(other.folded())
            }
        }

        #[cfg(feature = $feature)]
        impl Ord for $name {
            fn cmp(&self, other: &Self) -> core::cmp::Ordering {
                self.folded().cmp(other.folded())
            }
        }

        #[cfg(feature = $feature)]
        impl core::hash::Hash for $name {
            fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
                self.folded().for_each(|c| c.hash(state));
                state.write_u8(0xff);
            }
        }

        handle_type!(@ordered $feature, $name);
    };
    (@compare $feature:literal, $name:ident, $case:ident) => {
        #[cfg(feature = $feature)]
        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                self.0 == other.0
            }
        }

        #[cfg(feature = $feature)]
        impl Ord for $name {
            fn cmp(&self, other: &Self) -> core::cmp::Ordering {
                self.0.cmp(&other.0)
            }
        }

        #[cfg(feature = $feature)]
        impl core::hash::Hash for $name {
            fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
                self.0.hash(state);
            }
        }

        handle_type!(@ordered $feature, $name);
    };
    (@ordered $feature:literal, $name:ident) => {
        #[cfg(feature = $feature)]
        impl Eq for $name {}

        #[cfg(feature = $feature)]
        impl PartialOrd for $name {
            fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
                Some(self.cmp(other))
            }
        }
    };
    ($feature:literal, $(#[$attr:meta])* $name:ident, $case:ident, $validate:expr $(,)?) => {
        $(#[$attr])*
        #[cfg(feature = $feature)]
        #[derive(Clone, Debug, Display)]
        #[display("{_0}")]
        pub struct $name(String);

        #[cfg(feature = $feature)]
        impl $name {
            /// Borrows the identifier without a URL prefix or display-name `@`.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        #[cfg(feature = $feature)]
        impl FromStr for $name {
            type Err = ParseHandleError;

            fn from_str(input: &str) -> Result<Self, Self::Err> {
                let input = percent_encoding::percent_decode_str(input)
                    .decode_utf8()
                    .map_err(|_| ParseHandleError::InvalidUtf8)?;
                let input: String = handle_type!(@normalize $case, input.as_ref());
                if !($validate)(input.as_str()) {
                    return Err(ParseHandleError::InvalidFormat);
                }
                Ok(Self(input))
            }
        }

        handle_type!(@compare $feature, $name, $case);
    };
}

/// Encodes a handle for use as a single URL path segment.
#[cfg(feature = "youtube")]
pub(crate) fn encoded_handle(input: &str) -> impl core::fmt::Display + '_ {
    percent_encoding::utf8_percent_encode(input, percent_encoding::CONTROLS)
}

#[cfg(any(
    feature = "bluesky",
    feature = "gitlab",
    feature = "medium",
    feature = "pinterest",
    feature = "reddit",
    feature = "snapchat",
    feature = "substack",
    feature = "threads",
    feature = "tiktok",
    feature = "twitch"
))]
fn ascii_name(input: &str, min: usize, max: usize, punctuation: &str) -> bool {
    (min..=max).contains(&input.len())
        && input
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || punctuation.contains(c))
}

handle_type!(
    "bluesky",
    /// A Bluesky domain handle: ASCII DNS labels, at most 253 bytes, with an
    /// alphabetic TLD start. DIDs are profile selectors, not handles.
    BlueskyHandle,
    exact,
    |s: &str| s.len() <= 253
        && s.contains('.')
        && s.split('.').all(|label| ascii_name(label, 1, 63, "-")
            && !label.starts_with('-')
            && !label.ends_with('-'))
        && s.rsplit('.')
            .next()
            .unwrap_or("")
            .starts_with(|c: char| c.is_ascii_alphabetic())
);

handle_type!(
    "discord",
    /// A Discord profile identifier: a nonzero decimal `u64` snowflake, not a
    /// username. Leading zeroes are rejected.
    DiscordHandle,
    exact,
    |s: &str| !s.starts_with('0')
        && s.bytes().all(|b| b.is_ascii_digit())
        && s.parse::<u64>().is_ok_and(|id| id > 0)
);

handle_type!(
    "gitlab",
    /// A GitLab.com username: 2–255 ASCII letters, digits, `_`, `-`, or `.`; no
    /// leading punctuation, trailing dot, repeated dots, or `.git`/`.atom`
    /// suffix. Reserved names are not checked.
    GitlabHandle,
    exact,
    |s: &str| ascii_name(s, 2, 255, "_-.")
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !s.ends_with('.')
        && !s.contains("..")
        && !s.ends_with(".git")
        && !s.ends_with(".atom")
);

handle_type!(
    "medium",
    /// A Medium profile identifier. Accepts a nonempty ASCII alphanumeric, `_`,
    /// `-`, or `.` path segment; account availability and registration rules
    /// are not checked.
    MediumHandle,
    exact,
    |s: &str| ascii_name(s, 1, 255, "_-.") && s != "." && s != ".."
);

handle_type!(
    "pinterest",
    /// A Pinterest username: 3–30 ASCII letters, digits, or underscores.
    PinterestHandle,
    exact,
    |s: &str| ascii_name(s, 3, 30, "_")
);

handle_type!(
    "reddit",
    /// A Reddit username: 3–20 ASCII letters, digits, underscores, or hyphens.
    RedditHandle,
    exact,
    |s: &str| ascii_name(s, 3, 20, "_-")
);

handle_type!(
    "snapchat",
    /// A Snapchat username: 3–15 ASCII letters, digits, `_`, `-`, or `.`;
    /// starts with a letter and ends with a letter or digit.
    SnapchatHandle,
    exact,
    |s: &str| ascii_name(s, 3, 15, "_-.")
        && s.starts_with(|c: char| c.is_ascii_alphabetic())
        && s.ends_with(|c: char| c.is_ascii_alphanumeric())
);

handle_type!(
    "substack",
    /// A Substack profile identifier. Accepts a nonempty ASCII alphanumeric,
    /// `_`, or `-` path segment; publication names and account availability are
    /// not checked.
    SubstackHandle,
    exact,
    |s: &str| ascii_name(s, 1, 255, "_-")
);

handle_type!(
    "threads",
    /// A Threads username: 1–30 ASCII letters, digits, underscores, or dots; no
    /// leading, trailing, or consecutive dots.
    ThreadsHandle,
    exact,
    |s: &str| ascii_name(s, 1, 30, "_.")
        && !s.starts_with('.')
        && !s.ends_with('.')
        && !s.contains("..")
);

handle_type!(
    "tiktok",
    /// A TikTok username: 2–24 ASCII letters, digits, underscores, or dots,
    /// with no trailing dot.
    TiktokHandle,
    exact,
    |s: &str| ascii_name(s, 2, 24, "_.") && !s.ends_with('.')
);

handle_type!(
    "twitch",
    /// A Twitch username: 4–25 ASCII letters, digits, or underscores.
    TwitchHandle,
    exact,
    |s: &str| ascii_name(s, 4, 25, "_")
);

handle_type!(
    "youtube",
    /// A YouTube handle without `@`. Accepts 1–30 Unicode letters/digits with
    /// internal `_`, `-`, `.`, or `·`; language-specific length and script
    /// restrictions are not checked.
    YoutubeHandle,
    exact,
    |s: &str| (1..=30).contains(&s.chars().count())
        && s.starts_with(char::is_alphanumeric)
        && s.ends_with(char::is_alphanumeric)
        && s.chars().all(|c| c.is_alphanumeric() || "_-.·".contains(c))
);
