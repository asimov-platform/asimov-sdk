// This is free and unencumbered software released into the public domain.

//! Account identifiers for platforms without a `known-types` handle wrapper.
//!
//! Parsers accept percent-encoded UTF-8 and retain decoded identifiers.
//!
//! Each type checks the widest rule that the platform's known accounts fit,
//! which can be looser than what it lets a user register today: rules that
//! apply only when a handle is registered or changed, such as reserved names,
//! aren't checked. Equality, ordering, and hashing treat case as each platform
//! does, where known: some types normalize handles to lowercase, others keep
//! their spelling but ignore case, and the rest compare them exactly.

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

/// Tells whether a character is a combining mark, of the Unicode general
/// category Mark (`\p{M}`).
#[cfg(feature = "youtube")]
fn is_mark(c: char) -> bool {
    use icu_properties::{
        CodePointMapData,
        props::{GeneralCategory, GeneralCategoryGroup},
    };
    GeneralCategoryGroup::Mark.contains(CodePointMapData::<GeneralCategory>::new().get(c))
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

/// The top-level domains that the AT Protocol disallows in a handle.
#[cfg(feature = "bluesky")]
const BLUESKY_DISALLOWED_TLDS: [&str; 8] = [
    "alt",
    "arpa",
    "example",
    "internal",
    "invalid",
    "local",
    "localhost",
    "onion",
];

handle_type!(
    "bluesky",
    /// A Bluesky handle: a domain name, without its `@`. A DID, at which a
    /// profile can be found too, isn't a handle.
    ///
    /// Contains at most 253 ASCII characters, in 2 or more labels separated
    /// by `.`, each of 1–63 letters, digits, or hyphens, with no hyphen first
    /// or last, and a letter first in the last label, as the AT Protocol's
    /// handle spec requires. An internationalized domain is in its ASCII form,
    /// as in `xn--…`. The spec also disallows a handle under the top-level
    /// domains `.alt`, `.arpa`, `.example`, `.internal`, `.invalid`, `.local`,
    /// `.localhost`, and `.onion`, which this type rejects, including
    /// `handle.invalid`, which the spec uses to say that an account has no
    /// valid handle. It calls that list "initial", so it may grow. It allows
    /// `.test` only in development, which isn't checked.
    ///
    /// Parsing normalizes to lowercase, as the spec says to.
    ///
    /// See the [handle spec][spec].
    ///
    /// [spec]: https://atproto.com/specs/handle
    BlueskyHandle,
    lowercase,
    |s: &str| s.len() <= 253
        && s.contains('.')
        && s.split('.').all(|label| ascii_name(label, 1, 63, "-")
            && !label.starts_with('-')
            && !label.ends_with('-'))
        && s.rsplit('.').next().is_some_and(|tld| {
            tld.starts_with(|c: char| c.is_ascii_alphabetic())
                && !BLUESKY_DISALLOWED_TLDS.contains(&tld)
        })
);

handle_type!(
    "discord",
    /// A Discord user ID, not a username: a nonzero decimal `u64`, with no
    /// leading zeros.
    ///
    /// Discord's IDs are snowflakes of up to 64 bits, which its API always
    /// gives as decimal strings. It uses `0` not as an ID, but to page results
    /// from the beginning of time.
    ///
    /// See [snowflakes][docs].
    ///
    /// [docs]: https://docs.discord.com/developers/reference#snowflakes
    DiscordHandle,
    exact,
    |s: &str| !s.starts_with('0')
        && s.bytes().all(|b| b.is_ascii_digit())
        && s.parse::<u64>().is_ok_and(|id| id > 0)
);

handle_type!(
    "gitlab",
    /// A GitLab.com username.
    ///
    /// Contains 1–255 ASCII letters, digits, `_`, `-`, or `.`, with no `-`
    /// first, no `.` last, and no `.git` or `.atom` at the end, as GitLab's
    /// legacy rule for a namespace's path, which it still checks whenever one
    /// is saved, requires. A new or changed username must also follow a
    /// stricter rule, since 2020 and 2023: 2–255 letters or digits, joined by
    /// single `_`, `-`, or `.`. But older accounts still break it, such as
    /// [`_`], [`.a`], [`__init__`], and `A-`. GitLab's reserved names aren't
    /// checked.
    ///
    /// Spelling is preserved; equality, ordering, and hashing ignore case, as
    /// GitLab's lookups do.
    ///
    /// See GitLab's [`path_regex.rb`][path] and [`namespace.rb`][namespace].
    ///
    /// [`_`]: https://gitlab.com/api/v4/users?username=_
    /// [`.a`]: https://gitlab.com/api/v4/users?username=.a
    /// [`__init__`]: https://gitlab.com/api/v4/users?username=__init__
    /// [path]: https://gitlab.com/gitlab-org/gitlab/-/blob/master/lib/gitlab/path_regex.rb
    /// [namespace]: https://gitlab.com/gitlab-org/gitlab/-/blob/master/app/models/namespace.rb
    GitlabHandle,
    ignore_case,
    |s: &str| ascii_name(s, 1, 255, "_-.")
        && !s.starts_with('-')
        && !s.ends_with('.')
        && !s.ends_with(".git")
        && !s.ends_with(".atom")
);

handle_type!(
    "medium",
    /// A Medium username, without its `@`.
    ///
    /// Contains 1–255 ASCII letters, digits, `_`, `-`, or `.`, other than `.`
    /// or `..`, which are path segments of their own. Medium publishes no
    /// rules for a username, so these bounds are generous. The usernames that
    /// Wikidata lists, such as `Joy.Buolamwini`, take these characters in
    /// mixed case, and none is longer than 30, the maximum that Wikidata's
    /// format constraint sets, though that constraint may itself have kept out
    /// longer ones. A publication, at `medium.com/{name}`, has a separate name.
    ///
    /// Comparisons are exact, as Medium doesn't say whether it ignores case.
    ///
    /// See Wikidata's [Medium username][wikidata] property.
    ///
    /// [wikidata]: https://www.wikidata.org/wiki/Property:P3899
    MediumHandle,
    exact,
    |s: &str| ascii_name(s, 1, 255, "_-.") && s != "." && s != ".."
);

handle_type!(
    "pinterest",
    /// A Pinterest username.
    ///
    /// Contains 3–30 ASCII letters, digits, or underscores, not all digits, as
    /// Pinterest's help center says. Third parties claim some usernames of 2
    /// characters or with periods, but none has been confirmed.
    ///
    /// Comparisons are exact, as Pinterest doesn't say whether it ignores
    /// case.
    ///
    /// See [editing your profile][help].
    ///
    /// [help]: https://help.pinterest.com/en/article/edit-your-profile
    PinterestHandle,
    exact,
    |s: &str| ascii_name(s, 3, 30, "_") && !s.bytes().all(|b| b.is_ascii_digit())
);

handle_type!(
    "reddit",
    /// A Reddit username, without its `u/`.
    ///
    /// Contains 1–20 ASCII letters, digits, `_`, or `-`, in any position.
    /// Reddit's open-source code checked a new username for 3–20 of these
    /// characters from 2008 to 2017, but older accounts can be shorter, such
    /// as [`pg`], which has existed since 2005.
    ///
    /// Spelling is preserved; equality, ordering, and hashing ignore case, as
    /// Reddit's code does when it looks up a username.
    ///
    /// See Reddit's [`validator.py`][validator] and [`account.py`][account].
    ///
    /// [`pg`]: https://www.reddit.com/user/pg/
    /// [validator]: https://github.com/reddit-archive/reddit/blob/753b17407e9a9dca09558526805922de24133d53/r2/r2/lib/validator/validator.py#L1567-L1606
    /// [account]: https://github.com/reddit-archive/reddit/blob/753b17407e9a9dca09558526805922de24133d53/r2/r2/models/account.py#L370-L400
    RedditHandle,
    ignore_case,
    |s: &str| ascii_name(s, 1, 20, "_-")
);

handle_type!(
    "snapchat",
    /// A Snapchat username.
    ///
    /// Contains 3–15 ASCII letters, digits, `-`, `_`, or `.`, with a letter
    /// first and a letter or digit last, as Snapchat's support page says. It
    /// allows "one of -, _, or .", which this type reads as the symbols that a
    /// username may take, any number of times. A guide of 2016 stated no rule
    /// for the last character, so older usernames might end in a symbol, but
    /// none has been found.
    ///
    /// Comparisons are exact, as Snapchat doesn't say whether it ignores case,
    /// though its URLs show usernames in lowercase.
    ///
    /// See [changing your username][help].
    ///
    /// [help]: https://help.snapchat.com/hc/en-us/articles/7012349845140-How-do-I-change-my-Snapchat-username
    SnapchatHandle,
    exact,
    |s: &str| ascii_name(s, 3, 15, "_-.")
        && s.starts_with(|c: char| c.is_ascii_alphabetic())
        && s.ends_with(|c: char| c.is_ascii_alphanumeric())
);

handle_type!(
    "substack",
    /// A Substack handle of a reader or a writer, without its `@`.
    ///
    /// Contains 1–32 ASCII letters or digits. Substack's help center says
    /// that a handle has 4–32 letters or numbers, and every handle observed
    /// takes only those, but older ones can be shorter, such as [`ev`]. None
    /// of 1 character has been found, though not every one was tried. A
    /// publication's subdomain is a separate name.
    ///
    /// Parsing normalizes to lowercase, as Substack stores a handle, and as its
    /// API finds one only in lowercase.
    ///
    /// See [Substack handles][help].
    ///
    /// [`ev`]: https://substack.com/@ev
    /// [help]: https://support.substack.com/hc/en-us/articles/15574565677204-What-are-Substack-Handles
    SubstackHandle,
    lowercase,
    |s: &str| ascii_name(s, 1, 32, "")
);

handle_type!(
    "threads",
    /// A Threads username, without its `@`.
    ///
    /// Contains 1–30 ASCII letters, digits, `_`, or `.`, with no period first,
    /// last, or next to another, as an Instagram username does. Meta documents
    /// no separate rule for Threads, where a profile created with Instagram
    /// takes its username. Since 2025, a profile can also be created with an
    /// email address or a phone number, with a new username, and the two can
    /// differ, so the same username on Threads and on Instagram may belong to
    /// different people.
    ///
    /// Parsing normalizes to lowercase, as Instagram does.
    ///
    /// See [creating a profile][create] and [username changes][changes].
    ///
    /// [create]: https://help.threads.com/1747515265645443/
    /// [changes]: https://help.threads.com/1748374355831404/
    ThreadsHandle,
    lowercase,
    |s: &str| ascii_name(s, 1, 30, "_.")
        && !s.starts_with('.')
        && !s.ends_with('.')
        && !s.contains("..")
);

handle_type!(
    "tiktok",
    /// A TikTok username, without its `@`.
    ///
    /// Contains 1–24 ASCII letters, digits, `_`, or `.`, in any position.
    /// TikTok's help page says that a username has 2–24 of these characters,
    /// with no period at the end, but older accounts break both rules, such as
    /// [`@a`] and [`@a.`], and others start with a period or have two in a
    /// row, such as [`@.jake`] and [`@a..b`].
    ///
    /// Parsing normalizes to lowercase, as TikTok resolves a username in any
    /// case to its lowercase form.
    ///
    /// See [changing your username][help].
    ///
    /// [`@a`]: https://www.tiktok.com/@a
    /// [`@a.`]: https://www.tiktok.com/@a.
    /// [`@.jake`]: https://www.tiktok.com/@.jake
    /// [`@a..b`]: https://www.tiktok.com/@a..b
    /// [help]: https://support.tiktok.com/en/getting-started/setting-up-your-profile/changing-your-username
    TiktokHandle,
    lowercase,
    |s: &str| ascii_name(s, 1, 24, "_.")
);

handle_type!(
    "twitch",
    /// A Twitch username (aka login).
    ///
    /// Contains 1–25 ASCII letters, digits, or underscores. Twitch's help
    /// pages say that a username has 4–25 characters, and name no character
    /// set, but older or staff accounts are shorter, such as [`x`] and
    /// [`orb`], and every login observed takes only these characters. A new
    /// username can't start with `_`, according to Twitch's developer forums,
    /// but this isn't checked.
    ///
    /// Parsing normalizes to lowercase, as Twitch's logins are, and its
    /// display names differ from them only in case, unless localized.
    ///
    /// See [creating an account][help] and [display names][names].
    ///
    /// [`x`]: https://www.twitch.tv/x/about
    /// [`orb`]: https://www.twitch.tv/orb/about
    /// [help]: https://help.twitch.tv/s/article/creating-an-account-with-twitch
    /// [names]: https://help.twitch.tv/s/article/display-names-on-twitch
    TwitchHandle,
    lowercase,
    |s: &str| ascii_name(s, 1, 25, "_")
);

handle_type!(
    "youtube",
    /// A YouTube handle, without its `@`.
    ///
    /// Contains 1–30 Unicode letters, numbers, or marks, as
    /// [`char::is_alphanumeric`] and the Mark category tell them, or `_`, `-`,
    /// `.`, or `·`, with a letter or number first and no separator last.
    /// YouTube takes "alphabet letters or numbers" of 75 languages, with
    /// separators inside but not at either end. Many of those languages, such
    /// as Hindi and Thai, write vowel signs as combining marks, and a handle
    /// may end in one, as that of the channel at [`youtube.com/@x`] does: `X`
    /// and three marks. Handles aren't normalized, as YouTube stores some
    /// decomposed.
    ///
    /// YouTube allows 3–30 characters in most scripts, but 1–10 in Han or
    /// Hangul, as in [`@中`], and 2–20 in Ethiopic, Hiragana, or Katakana. It
    /// doesn't say how it counts them, so this type counts Unicode scalar
    /// values, and doesn't check the limits of each script. Nor does it check
    /// YouTube's other rules for a new handle, such as that it mustn't look
    /// like a URL or a phone number, or mix left-to-right and right-to-left
    /// scripts.
    ///
    /// Spelling is preserved; equality, ordering, and hashing ignore case, as
    /// YouTube's handles "aren't case-sensitive".
    ///
    /// See [YouTube handles][help].
    ///
    /// [`youtube.com/@x`]: https://www.youtube.com/@x
    /// [`@中`]: https://www.youtube.com/@%E4%B8%AD
    /// [help]: https://support.google.com/youtube/answer/11585688
    YoutubeHandle,
    ignore_case,
    |s: &str| (1..=30).contains(&s.chars().count())
        && s.starts_with(char::is_alphanumeric)
        && s.ends_with(|c: char| c.is_alphanumeric() || is_mark(c))
        && s.chars()
            .all(|c| c.is_alphanumeric() || is_mark(c) || "_-.·".contains(c))
);
