// This is free and unencumbered software released into the public domain.

//! Parsing and formatting recognized social-platform URLs.
//!
//! [`SocialLink`] classifies profile, relationship, list, and content links by
//! their URL structure, without network access. Parsing errors are reported as
//! [`SocialLinkError`]; fallible conversions to account handles or follow
//! relationships use [`SocialLinkConversionError`].
//!
//! Link recognition is independent of the platform feature flags. Conversions
//! involving [`SocialHandle`] require the corresponding platform feature.

use crate::{FollowRelationship, SocialHandle};
use alloc::{
    borrow::Cow,
    string::{String, ToString},
};
use derive_more::Display;
use known_types::handle::ParseHandleError;
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use thiserror::Error;
use url::{ParseError, Url};

/// A URL could not be parsed or does not match a supported social link.
///
/// URL syntax is checked first, followed by the scheme, credentials, and port.
/// Host-specific parsing then checks the path, query, and fragment. Values in
/// these errors come from the parsed URL and may have been normalized by [`Url`].
#[derive(Clone, Error, Debug, Eq, PartialEq)]
pub enum SocialLinkError {
    /// The underlying URL parser rejected the input.
    #[error("failed to parse URL: {0}")]
    FailedParse(#[from] url::ParseError),

    /// The URL contains a nonempty username or a password.
    #[error("spurious URL credentials")]
    SpuriousCredentials,

    /// An unsupported nonempty fragment, excluding the leading `#`.
    #[error("spurious URL fragment: {0}")]
    SpuriousFragment(String),

    /// A non-default port. Explicit HTTP port 80 and HTTPS port 443 are accepted.
    #[error("spurious URL port: {0}")]
    SpuriousPort(u16),

    /// An unsupported query, excluding `?` and recognized tracking parameters.
    #[error("spurious URL query: {0}")]
    SpuriousQuery(String),

    /// An unsupported hostname after `www.` and host-alias normalization.
    #[error("unknown URL hostname: {0}")]
    UnknownHost(String),

    /// An unsupported normalized path, excluding its first `/`.
    #[error("unknown URL path: /{0}")]
    UnknownPath(String),

    /// A scheme other than HTTP or HTTPS. Contains the scheme without `:`.
    #[error("unsupported URL scheme: {0}")]
    UnsupportedScheme(String),
}

/// A social link or handle cannot be represented by the requested type.
#[derive(Clone, Debug, Error)]
pub enum SocialLinkConversionError {
    /// A profile's stored string failed the platform-specific handle parser.
    #[error("invalid account handle: {0}")]
    InvalidHandle(#[from] ParseHandleError),

    /// The link does not select followers, following, or mutuals.
    #[error("link does not represent a follow relationship")]
    NotRelationship,

    /// The handle's platform has no corresponding profile-link variant.
    #[error("handle has no supported social-link representation")]
    UnsupportedHandle,

    /// The link is not a plain profile on an enabled, shared platform.
    #[error("link has no supported account-handle representation")]
    UnsupportedLink,
}

/// A recognized social-platform URL, classified by the resource it selects.
///
/// # Parsing and formatting
///
/// [`core::str::FromStr`] accepts absolute HTTP and HTTPS URLs on the hosts shown
/// below, with an optional `www.` prefix and trailing slash. URL parsing
/// normalizes host casing, default ports, and dot segments according to [`Url`].
/// Known legacy/mobile hosts (such as `twitter.com`, `lu.ma`, `telegram.me`, and
/// `old.reddit.com`) and two-letter LinkedIn country subdomains (such as
/// `ae.linkedin.com`) are accepted. Paths are case-sensitive.
///
/// Common UTM, click, and platform-specific share tracking parameters are
/// discarded. Resource selectors, such as GitHub's `tab` and Luma's `e` or
/// `period`, select the corresponding variants. Non-default ports, credentials,
/// and unrecognized queries or nonempty fragments are rejected. Empty `?` and
/// `#` delimiters are treated as absent.
///
/// String payloads contain decoded UTF-8 from nonempty URL path segments (or a
/// Luma event query value). Parsing decodes each component exactly once, after
/// matching URL structure, and rejects invalid UTF-8. A literal `+` stays `+`;
/// malformed percent escapes remain literal text. Parsing does not check platform
/// username rules, IMDb ID prefixes, or whether a resource exists. X list IDs
/// must be positive decimal integers fitting in `i64`.
///
/// [`Display`] and conversion into [`String`] produce the canonical URL shown
/// on each variant: HTTPS, without `www.`, and without a trailing slash except
/// for LinkedIn and IMDb, which always have one. Host and path aliases are
/// normalized. Public variants can also be constructed directly from decoded
/// strings. Formatting escapes each payload as one URL path segment without
/// validating it, so providing already percent-encoded text (for example,
/// `"%61lice"`) will escape `%` again. Equality compares variants and decoded
/// payloads, not the original URL spelling.
/// In particular, ambiguous Luma slugs can format identically while representing
/// different variants; see [`LumaPage`](Self::LumaPage).
///
/// # Conversions
///
/// Owned and borrowed `TryFrom` conversions between this type and [`SocialHandle`]
/// support plain profiles/contact links for every [`crate::SocialPlatform`],
/// with the respective platform feature enabled. Converting a link
/// validates its string with the platform's handle parser. Other resource types
/// and disabled platforms return [`SocialLinkConversionError::UnsupportedLink`];
/// handles on other platforms return [`SocialLinkConversionError::UnsupportedHandle`].
///
/// Relationship links support fallible conversion to [`FollowRelationship`],
/// also exposed as [`follow_relationship`](Self::follow_relationship).
/// All link variants are available regardless of platform features, except the
/// experimental named X list variant, which requires `unstable`.
///
/// # Examples
///
/// ```
/// use asimov_social::{FollowRelationship, SocialLink};
///
/// let link: SocialLink = "http://www.twitter.com/alice/followers/".parse()?;
/// assert_eq!(link.to_string(), "https://x.com/alice/followers");
/// assert_eq!(link.follow_relationship(), Some(FollowRelationship::Follower));
/// assert!(SocialLink::XProfile("alice".into()).follow_relationship().is_none());
/// # Ok::<(), asimov_social::SocialLinkError>(())
/// ```
///
/// Converting a profile to a validated account handle:
///
/// ```
/// # #[cfg(feature = "github")]
/// # {
/// use asimov_social::{SocialHandle, SocialLink};
///
/// let link: SocialLink = "https://www.github.com/octocat".parse()?;
/// let handle = SocialHandle::try_from(&link)?;
/// assert_eq!(handle, SocialHandle::github("octocat")?);
/// assert_eq!(SocialLink::try_from(handle)?, link);
///
/// let followers: SocialLink = "https://github.com/octocat?tab=followers".parse()?;
/// assert!(SocialHandle::try_from(followers).is_err());
/// # }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Display, Eq, Hash, PartialEq)]
pub enum SocialLink {
    /// A Bluesky profile: `https://bsky.app/profile/:handle`.
    /// Stores a domain handle (including custom domains) or DID. Only domain
    /// handles convert to [`SocialHandle`].
    #[display("https://bsky.app/profile/{}", encoded_component(_0))]
    BlueskyProfile(String),

    /// A Discord user: `https://discord.com/users/:id`.
    /// Stores a numeric snowflake, not a username; conversion to a handle
    /// validates it as a nonzero decimal `u64` without leading zeroes.
    #[display("https://discord.com/users/{}", encoded_component(_0))]
    DiscordProfile(String),

    /// A Facebook username-based profile: `https://facebook.com/:handle`.
    /// Numeric-ID `profile.php?id=…` URLs use a different form and are not parsed.
    #[display("https://facebook.com/{}", encoded_component(_0))]
    FacebookProfile(String),

    /// A GitHub user or organization, storing its handle: `https://github.com/:handle`.
    #[display("https://github.com/{}", encoded_component(_0))]
    GithubProfile(String),

    /// Followers of the stored GitHub handle: `https://github.com/:handle?tab=followers`.
    #[display("https://github.com/{}?tab=followers", encoded_component(_0))]
    GithubProfileFollowers(String),

    /// Accounts followed by the stored GitHub handle: `https://github.com/:handle?tab=following`.
    #[display("https://github.com/{}?tab=following", encoded_component(_0))]
    GithubProfileFollowing(String),

    /// Mutual follows of the stored GitHub handle: `https://github.com/:handle?tab=mutuals`.
    #[display("https://github.com/{}?tab=mutuals", encoded_component(_0))]
    GithubProfileMutuals(String),

    /// A GitLab.com profile: `https://gitlab.com/:handle`.
    /// Self-managed GitLab hosts are not recognized.
    #[display("https://gitlab.com/{}", encoded_component(_0))]
    GitlabProfile(String),

    /// A Gravatar profile, storing its handle: `https://gravatar.com/:handle`.
    /// This is not an email-hash avatar image URL.
    #[display("https://gravatar.com/{}", encoded_component(_0))]
    GravatarProfile(String),

    /// An IMDb person, storing the name ID: `https://imdb.com/name/:id/`.
    /// Accepts an optional trailing slash on input, always including it on output.
    /// The ID's `nm` prefix is not validated.
    #[display("https://imdb.com/name/{}/", encoded_component(_0))]
    ImdbName(String),

    /// An IMDb title, storing the title ID: `https://imdb.com/title/:id/`.
    /// Accepts an optional trailing slash on input, always including it on output.
    /// The ID's `tt` prefix is not validated.
    #[display("https://imdb.com/title/{}/", encoded_component(_0))]
    ImdbTitle(String),

    /// An Instagram profile, storing its handle: `https://instagram.com/:handle`.
    #[display("https://instagram.com/{}", encoded_component(_0))]
    InstagramProfile(String),

    /// Followers of the stored Instagram handle: `https://instagram.com/:handle#followers`.
    #[display("https://instagram.com/{}#followers", encoded_component(_0))]
    InstagramProfileFollowers(String),

    /// Accounts followed by the stored Instagram handle: `https://instagram.com/:handle#following`.
    #[display("https://instagram.com/{}#following", encoded_component(_0))]
    InstagramProfileFollowing(String),

    /// Mutual follows of the stored Instagram handle: `https://instagram.com/:handle#mutuals`.
    #[display("https://instagram.com/{}#mutuals", encoded_component(_0))]
    InstagramProfileMutuals(String),

    /// An Intro.co profile, storing its handle: `https://intro.co/:handle`.
    /// Identifies an expert available for consultations.
    #[display("https://intro.co/{}", encoded_component(_0))]
    IntrocoProfile(String),

    /// A LinkedIn company page: `https://linkedin.com/company/:handle/`.
    /// Stores the company handle; this is not a personal account handle.
    /// Accepts country subdomains and an optional trailing slash on input.
    #[display("https://linkedin.com/company/{}/", encoded_component(_0))]
    LinkedinCompanyPage(String),

    /// A LinkedIn personal profile: `https://linkedin.com/in/:handle/`.
    /// Stores the handle; accepts country subdomains and an optional trailing
    /// slash on input, always including the trailing slash on output.
    #[display("https://linkedin.com/in/{}/", encoded_component(_0))]
    LinkedinProfile(String),

    /// A local.ai profile: `https://local.ai/:handle`.
    #[display("https://local.ai/{}", encoded_component(_0))]
    LocalaiProfile(String),

    /// A Luma calendar, storing its slug: `https://luma.com/:slug`.
    /// Parsing a bare slug selects this variant only for a `cal-` prefix.
    #[display("https://luma.com/{}", encoded_component(_0))]
    LumaCalendar(String),

    /// Future events for the stored Luma calendar slug: `https://luma.com/:calendar?period=future`.
    #[display("https://luma.com/{}?period=future", encoded_component(_0))]
    LumaCalendarEvents(String),

    /// Past events for the stored Luma calendar slug: `https://luma.com/:calendar?period=past`.
    #[display("https://luma.com/{}?period=past", encoded_component(_0))]
    LumaCalendarPastEvents(String),

    /// A Luma event, storing its slug: `https://luma.com/:slug`.
    ///
    /// Recognized from an `evt-` slug or `https://luma.com/:calendar?e=:slug`.
    /// The latter discards the calendar context when formatted. If the event slug
    /// lacks a recognized ID prefix, reparsing that URL yields [`LumaPage`](Self::LumaPage).
    #[display("https://luma.com/{}", encoded_component(_0))]
    LumaEvent(String),

    /// An unresolved Luma event or calendar slug: `https://luma.com/:slug`.
    ///
    /// Selected for bare slugs without `cal-`, `evt-`, or `usr-` prefixes.
    /// Distinguishing an event from a calendar requires external information;
    /// this crate does not resolve the slug or perform network requests.
    #[display("https://luma.com/{}", encoded_component(_0))]
    LumaPage(String),

    /// A Luma profile, storing its handle: `https://luma.com/user/:handle`.
    /// Also accepts `https://luma.com/usr-...`, retaining the entire `usr-` ID,
    /// which isn't a handle, so that such a link doesn't convert to a
    /// [`SocialHandle`].
    /// Identifies a person rather than an event or calendar; see Luma's
    /// [profile documentation](https://help.luma.com/p/managing-your-profile).
    #[display("https://luma.com/user/{}", encoded_component(_0))]
    LumaProfile(String),

    /// A Medium profile: `https://medium.com/@:handle`.
    /// Publications and custom-domain sites are not represented by this variant.
    #[display("https://medium.com/@{}", encoded_component(_0))]
    MediumProfile(String),

    /// A Pinterest profile: `https://pinterest.com/:handle`.
    #[display("https://pinterest.com/{}", encoded_component(_0))]
    PinterestProfile(String),

    /// A Reddit profile: `https://reddit.com/user/:handle`.
    /// Also accepts `/u/:handle`, canonicalized to `/user/:handle`.
    #[display("https://reddit.com/user/{}", encoded_component(_0))]
    RedditProfile(String),

    /// A Snapchat profile/add-friend link: `https://snapchat.com/add/:handle`.
    #[display("https://snapchat.com/add/{}", encoded_component(_0))]
    SnapchatProfile(String),

    /// A Substack reader/writer profile: `https://substack.com/@:handle`.
    /// Publication subdomains and custom domains are not profile handles.
    #[display("https://substack.com/@{}", encoded_component(_0))]
    SubstackProfile(String),

    /// A Telegram public account: `https://t.me/:handle`.
    /// Users, public channels, and bots share this URL form.
    #[display("https://t.me/{}", encoded_component(_0))]
    TelegramProfile(String),

    /// A Threads profile: `https://threads.net/@:handle`.
    /// Also accepts `threads.com`; retains `threads.net` as the canonical base
    /// for compatibility with [`crate::SocialPlatform`].
    #[display("https://threads.net/@{}", encoded_component(_0))]
    ThreadsProfile(String),

    /// A TikTok profile: `https://tiktok.com/@:handle`.
    #[display("https://tiktok.com/@{}", encoded_component(_0))]
    TiktokProfile(String),

    /// A Twitch profile/channel: `https://twitch.tv/:handle`.
    #[display("https://twitch.tv/{}", encoded_component(_0))]
    TwitchProfile(String),

    /// WhatsApp click-to-chat: `https://wa.me/:phone`.
    /// Stores an international phone number (digits only, no `+` or punctuation).
    /// Opens a conversation and does not convert to a username-based [`SocialHandle`].
    #[display("https://wa.me/{}", encoded_component(_0))]
    WhatsappContact(String),

    /// A WhatsApp username link: `https://wa.me/:handle`.
    /// Uses the username representation of [`SocialHandle`]; phone-number links
    /// are represented separately by [`WhatsappContact`](Self::WhatsappContact).
    #[display("https://wa.me/{}", encoded_component(_0))]
    WhatsappProfile(String),

    /// An X list, storing a positive numeric ID: `https://x.com/i/lists/:id`.
    /// Parsing rejects zero, signs, non-digits, and values exceeding `i64::MAX`.
    /// X's list IDs have been 63-bit snowflakes since 2014, and smaller
    /// integers before then, so they all fit; X's API gives them as strings.
    /// See [X IDs](https://docs.x.com/resources/fundamentals/x-ids).
    #[display("https://x.com/i/lists/{_0}")]
    XList(i64),

    /// An X profile, storing its handle: `https://x.com/:handle`.
    #[display("https://x.com/{}", encoded_component(_0))]
    XProfile(String),

    /// Followers of the stored X handle: `https://x.com/:handle/followers`.
    #[display("https://x.com/{}/followers", encoded_component(_0))]
    XProfileFollowers(String),

    /// Accounts followed by the stored X handle: `https://x.com/:handle/following`.
    #[display("https://x.com/{}/following", encoded_component(_0))]
    XProfileFollowing(String),

    /// Highlights of the stored X handle: `https://x.com/:handle/highlights`.
    #[display("https://x.com/{}/highlights", encoded_component(_0))]
    XProfileHighlights(String),

    /// An X list addressed by owner handle and list slug, in that order:
    /// `https://x.com/:handle/lists/:list`.
    ///
    /// An experimental selector available with `unstable`.
    #[cfg(feature = "unstable")]
    #[display(
        "https://x.com/{}/lists/{}",
        encoded_component(_0),
        encoded_component(_1)
    )]
    XProfileList(String, String),

    /// Mutual follows of the stored X handle: `https://x.com/:handle/mutuals`.
    #[display("https://x.com/{}/mutuals", encoded_component(_0))]
    XProfileMutuals(String),

    /// Posts by the stored X handle, formatted as `https://x.com/:handle/all`.
    /// Also accepts `https://x.com/:handle/posts` and `https://x.com/:handle#posts`.
    #[display("https://x.com/{}/all", encoded_component(_0))]
    XProfilePosts(String),

    /// A YouTube handle-based channel: `https://youtube.com/@:handle`.
    /// `channel/:id`, legacy `user/:name`, and custom `c/:name` URLs are distinct
    /// selectors and are not parsed as handles.
    #[display("https://youtube.com/@{}", encoded_component(_0))]
    YoutubeProfile(String),
}

// percent_encoding requires an explicit escape set. CONTROLS alone leaves
// URL separators and '%' unescaped; NON_ALPHANUMERIC also escapes safe handle
// characters such as '-', '_', '.', and '~'. This set preserves those characters
// and safe punctuation such as DID colons, while escaping characters that could
// change URL structure or cause a literal '%' sequence to be decoded again.
const COMPONENT_ESCAPE: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'\\')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'}');

fn encoded_component(input: &str) -> impl core::fmt::Display + '_ {
    utf8_percent_encode(input, COMPONENT_ESCAPE)
}

/// Removes tracking parameters without decoding resource selector values.
fn resource_query<'a>(host: &str, query: &'a str) -> Option<Cow<'a, str>> {
    let mut parameters = query.split('&').filter(|parameter| {
        if parameter.is_empty() {
            return false;
        }
        let name = parameter
            .split_once('=')
            .map_or(*parameter, |(name, _)| name);
        let name = percent_decode_str(name).decode_utf8_lossy();
        let tracking = name.starts_with("utm_")
            || matches!(&*name, "fbclid" | "gclid" | "dclid" | "msclkid")
            || match host {
                "facebook.com" => matches!(&*name, "mibextid" | "ref" | "refid"),
                "imdb.com" => name == "ref_",
                "instagram.com" => matches!(&*name, "igsh" | "igshid"),
                "linkedin.com" => {
                    matches!(
                        &*name,
                        "trk" | "trkInfo" | "trackingId" | "originalSubdomain"
                    )
                },
                "reddit.com" => matches!(&*name, "share_id" | "rdt" | "rdt_cid"),
                "snapchat.com" => name == "share_id",
                "substack.com" => name == "r",
                "threads.com" | "threads.net" => matches!(&*name, "igsh" | "igshid" | "xmt"),
                "tiktok.com" => matches!(
                    &*name,
                    "_t" | "_r" | "is_from_webapp" | "sender_device" | "sender_web_id"
                ),
                "x.com" => matches!(&*name, "s" | "t" | "ref_src" | "ref_url"),
                "youtube.com" => matches!(&*name, "si" | "feature"),
                _ => false,
            };
        !tracking
    });
    let mut query = Cow::Borrowed(parameters.next()?);
    for parameter in parameters {
        let query = query.to_mut();
        query.push('&');
        query.push_str(parameter);
    }
    Some(query)
}

/// Formats the link as its canonical URL, escaping its decoded payload.
impl From<SocialLink> for String {
    fn from(input: SocialLink) -> Self {
        input.to_string()
    }
}

impl SocialLink {
    /// Returns the relationship selected by a followers, following, or mutuals link.
    ///
    /// The direction is relative to the account named in the link. Other links
    /// return `None`; a plain profile does not imply any relationship.
    #[must_use]
    pub const fn follow_relationship(&self) -> Option<FollowRelationship> {
        use FollowRelationship::*;
        use SocialLink::*;
        match self {
            GithubProfileFollowers(_) | InstagramProfileFollowers(_) | XProfileFollowers(_) => {
                Some(Follower)
            },

            GithubProfileFollowing(_) | InstagramProfileFollowing(_) | XProfileFollowing(_) => {
                Some(Followee)
            },

            GithubProfileMutuals(_) | InstagramProfileMutuals(_) | XProfileMutuals(_) => {
                Some(Mutual)
            },

            _ => None,
        }
    }
}

/// Extracts a relationship, failing for links that do not select one.
impl TryFrom<&SocialLink> for FollowRelationship {
    type Error = SocialLinkConversionError;

    fn try_from(input: &SocialLink) -> Result<Self, Self::Error> {
        input
            .follow_relationship()
            .ok_or(SocialLinkConversionError::NotRelationship)
    }
}

/// The owned equivalent of converting a borrowed link to a relationship.
impl TryFrom<SocialLink> for FollowRelationship {
    type Error = SocialLinkConversionError;

    fn try_from(input: SocialLink) -> Result<Self, Self::Error> {
        Self::try_from(&input)
    }
}

/// Converts a supported account handle into its plain profile link.
impl TryFrom<&SocialHandle> for SocialLink {
    type Error = SocialLinkConversionError;

    fn try_from(input: &SocialHandle) -> Result<Self, Self::Error> {
        match input {
            #[cfg(feature = "bluesky")]
            SocialHandle::Bluesky(h) => Ok(Self::BlueskyProfile(h.as_str().to_string())),
            #[cfg(feature = "discord")]
            SocialHandle::Discord(h) => Ok(Self::DiscordProfile(h.as_str().to_string())),
            #[cfg(feature = "facebook")]
            SocialHandle::Facebook(h) => Ok(Self::FacebookProfile(h.as_str().to_string())),
            #[cfg(feature = "github")]
            SocialHandle::Github(h) => Ok(Self::GithubProfile(h.as_str().to_string())),
            #[cfg(feature = "gitlab")]
            SocialHandle::Gitlab(h) => Ok(Self::GitlabProfile(h.as_str().to_string())),
            #[cfg(feature = "gravatar")]
            SocialHandle::Gravatar(h) => Ok(Self::GravatarProfile(h.as_str().to_string())),
            #[cfg(feature = "instagram")]
            SocialHandle::Instagram(h) => Ok(Self::InstagramProfile(h.as_str().to_string())),
            #[cfg(feature = "introco")]
            SocialHandle::Introco(h) => Ok(Self::IntrocoProfile(h.as_str().to_string())),
            #[cfg(feature = "linkedin")]
            SocialHandle::Linkedin(h) => Ok(Self::LinkedinProfile(h.as_str().to_string())),
            #[cfg(feature = "localai")]
            SocialHandle::Localai(h) => Ok(Self::LocalaiProfile(h.as_str().to_string())),
            #[cfg(feature = "luma")]
            SocialHandle::Luma(h) => Ok(Self::LumaProfile(h.as_str().to_string())),
            #[cfg(feature = "medium")]
            SocialHandle::Medium(h) => Ok(Self::MediumProfile(h.as_str().to_string())),
            #[cfg(feature = "pinterest")]
            SocialHandle::Pinterest(h) => Ok(Self::PinterestProfile(h.as_str().to_string())),
            #[cfg(feature = "reddit")]
            SocialHandle::Reddit(h) => Ok(Self::RedditProfile(h.as_str().to_string())),
            #[cfg(feature = "snapchat")]
            SocialHandle::Snapchat(h) => Ok(Self::SnapchatProfile(h.as_str().to_string())),
            #[cfg(feature = "substack")]
            SocialHandle::Substack(h) => Ok(Self::SubstackProfile(h.as_str().to_string())),
            #[cfg(feature = "telegram")]
            SocialHandle::Telegram(h) => Ok(Self::TelegramProfile(h.as_str().to_string())),
            #[cfg(feature = "threads")]
            SocialHandle::Threads(h) => Ok(Self::ThreadsProfile(h.as_str().to_string())),
            #[cfg(feature = "tiktok")]
            SocialHandle::Tiktok(h) => Ok(Self::TiktokProfile(h.as_str().to_string())),
            #[cfg(feature = "twitch")]
            SocialHandle::Twitch(h) => Ok(Self::TwitchProfile(h.as_str().to_string())),
            #[cfg(feature = "whatsapp")]
            SocialHandle::Whatsapp(h) => Ok(Self::WhatsappProfile(h.as_str().to_string())),
            #[cfg(feature = "x")]
            SocialHandle::X(h) => Ok(Self::XProfile(h.as_str().to_string())),
            #[cfg(feature = "youtube")]
            SocialHandle::Youtube(h) => Ok(Self::YoutubeProfile(h.as_str().to_string())),
            #[allow(unreachable_patterns)]
            _ => Err(SocialLinkConversionError::UnsupportedHandle),
        }
    }
}

/// The owned equivalent of converting a borrowed handle to a profile link.
impl TryFrom<SocialHandle> for SocialLink {
    type Error = SocialLinkConversionError;

    fn try_from(input: SocialHandle) -> Result<Self, Self::Error> {
        Self::try_from(&input)
    }
}

/// Validates a plain profile link as a handle on an enabled platform.
///
/// Relationship and content links are rejected rather than discarding their
/// resource selection. LinkedIn company handles and Luma calendar/event slugs
/// are likewise not interpreted as personal account handles. A Luma profile
/// link that holds a `usr-` ID rather than a handle fails as an invalid handle.
impl TryFrom<&SocialLink> for SocialHandle {
    type Error = SocialLinkConversionError;

    fn try_from(input: &SocialLink) -> Result<Self, Self::Error> {
        // Parsers that accept URL escapes need encoded input, even though the
        // link already stores decoded text. This prevents a second decode.
        match input {
            #[cfg(feature = "bluesky")]
            SocialLink::BlueskyProfile(h) => {
                Self::bluesky(encoded_component(h).to_string()).map_err(Into::into)
            },
            #[cfg(feature = "discord")]
            SocialLink::DiscordProfile(h) => {
                Self::discord(encoded_component(h).to_string()).map_err(Into::into)
            },
            #[cfg(feature = "facebook")]
            SocialLink::FacebookProfile(h) => Self::facebook(h).map_err(Into::into),
            #[cfg(feature = "github")]
            SocialLink::GithubProfile(h) => Self::github(h).map_err(Into::into),
            #[cfg(feature = "gitlab")]
            SocialLink::GitlabProfile(h) => {
                Self::gitlab(encoded_component(h).to_string()).map_err(Into::into)
            },
            #[cfg(feature = "gravatar")]
            SocialLink::GravatarProfile(h) => Self::gravatar(h).map_err(Into::into),
            #[cfg(feature = "instagram")]
            SocialLink::InstagramProfile(h) => Self::instagram(h).map_err(Into::into),
            #[cfg(feature = "introco")]
            SocialLink::IntrocoProfile(h) => Self::introco(h).map_err(Into::into),
            #[cfg(feature = "linkedin")]
            SocialLink::LinkedinProfile(h) => {
                Self::linkedin(encoded_component(h).to_string()).map_err(Into::into)
            },
            #[cfg(feature = "localai")]
            SocialLink::LocalaiProfile(h) => Self::localai(h).map_err(Into::into),
            #[cfg(feature = "luma")]
            SocialLink::LumaProfile(h) => Self::luma(h).map_err(Into::into),
            #[cfg(feature = "medium")]
            SocialLink::MediumProfile(h) => {
                Self::medium(encoded_component(h).to_string()).map_err(Into::into)
            },
            #[cfg(feature = "pinterest")]
            SocialLink::PinterestProfile(h) => {
                Self::pinterest(encoded_component(h).to_string()).map_err(Into::into)
            },
            #[cfg(feature = "reddit")]
            SocialLink::RedditProfile(h) => {
                Self::reddit(encoded_component(h).to_string()).map_err(Into::into)
            },
            #[cfg(feature = "snapchat")]
            SocialLink::SnapchatProfile(h) => {
                Self::snapchat(encoded_component(h).to_string()).map_err(Into::into)
            },
            #[cfg(feature = "substack")]
            SocialLink::SubstackProfile(h) => {
                Self::substack(encoded_component(h).to_string()).map_err(Into::into)
            },
            #[cfg(feature = "telegram")]
            SocialLink::TelegramProfile(h) => Self::telegram(h).map_err(Into::into),
            #[cfg(feature = "threads")]
            SocialLink::ThreadsProfile(h) => {
                Self::threads(encoded_component(h).to_string()).map_err(Into::into)
            },
            #[cfg(feature = "tiktok")]
            SocialLink::TiktokProfile(h) => {
                Self::tiktok(encoded_component(h).to_string()).map_err(Into::into)
            },
            #[cfg(feature = "twitch")]
            SocialLink::TwitchProfile(h) => {
                Self::twitch(encoded_component(h).to_string()).map_err(Into::into)
            },
            #[cfg(feature = "whatsapp")]
            SocialLink::WhatsappProfile(h) => Self::whatsapp(h).map_err(Into::into),
            #[cfg(feature = "x")]
            SocialLink::XProfile(h) => Self::x(h).map_err(Into::into),
            #[cfg(feature = "youtube")]
            SocialLink::YoutubeProfile(h) => {
                Self::youtube(encoded_component(h).to_string()).map_err(Into::into)
            },
            _ => Err(SocialLinkConversionError::UnsupportedLink),
        }
    }
}

/// The owned equivalent of converting a borrowed profile link to a handle.
impl TryFrom<SocialLink> for SocialHandle {
    type Error = SocialLinkConversionError;

    fn try_from(input: SocialLink) -> Result<Self, Self::Error> {
        Self::try_from(&input)
    }
}

/// Parses an owned URL string using the same rules as `str::parse`.
impl TryFrom<String> for SocialLink {
    type Error = SocialLinkError;

    fn try_from(input: String) -> Result<Self, Self::Error> {
        input.parse()
    }
}

impl core::str::FromStr for SocialLink {
    type Err = SocialLinkError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        fn handle(path: &str) -> Option<String> {
            if path.is_empty() || path.contains('/') || path.contains('?') || path.contains('#') {
                None
            } else {
                percent_decode_str(path)
                    .decode_utf8()
                    .ok()
                    .map(|s| s.into_owned())
            }
        }

        let url = crate::social_url::parse(input)?;
        let host = url.host_str().ok_or(ParseError::EmptyHost)?;
        let path = url.path().strip_prefix('/').unwrap_or_default();
        // Remove only the structural slash, before decoding any payload. Extra
        // slashes and empty resource identifiers still fail path matching.
        let path = path.strip_suffix('/').unwrap_or(path);
        let query = url.query().and_then(|query| resource_query(host, query));
        let query = query.as_deref();
        let fragment = url.fragment().filter(|fragment| !fragment.is_empty());

        match host {
            "bsky.app" | "discord.com" | "facebook.com" | "gitlab.com" | "local.ai"
            | "medium.com" | "pinterest.com" | "reddit.com" | "snapchat.com" | "substack.com"
            | "t.me" | "threads.com" | "threads.net" | "tiktok.com" | "twitch.tv" | "wa.me"
            | "youtube.com" => {
                if let Some(query) = query {
                    return Err(SocialLinkError::SpuriousQuery(query.to_string()));
                }
                if let Some(fragment) = fragment {
                    return Err(SocialLinkError::SpuriousFragment(fragment.to_string()));
                }
                let (prefix, variant): (&str, fn(String) -> Self) = match host {
                    "bsky.app" => ("profile/", Self::BlueskyProfile),
                    "discord.com" => ("users/", Self::DiscordProfile),
                    "facebook.com" => ("", Self::FacebookProfile),
                    "gitlab.com" => ("", Self::GitlabProfile),
                    "local.ai" => ("", Self::LocalaiProfile),
                    "medium.com" => ("@", Self::MediumProfile),
                    "pinterest.com" => ("", Self::PinterestProfile),
                    "reddit.com" if path.starts_with("u/") => ("u/", Self::RedditProfile),
                    "reddit.com" => ("user/", Self::RedditProfile),
                    "snapchat.com" => ("add/", Self::SnapchatProfile),
                    "substack.com" => ("@", Self::SubstackProfile),
                    "t.me" => ("", Self::TelegramProfile),
                    "threads.com" | "threads.net" => ("@", Self::ThreadsProfile),
                    "tiktok.com" => ("@", Self::TiktokProfile),
                    "twitch.tv" => ("", Self::TwitchProfile),
                    "wa.me"
                        if handle(path).is_some_and(|h| h.bytes().all(|b| b.is_ascii_digit())) =>
                    {
                        ("", Self::WhatsappContact)
                    },
                    "wa.me" => ("", Self::WhatsappProfile),
                    "youtube.com" => ("@", Self::YoutubeProfile),
                    _ => unreachable!(),
                };
                path.strip_prefix(prefix)
                    .and_then(handle)
                    .map(variant)
                    .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string()))
            },
            "github.com" => {
                if fragment.is_some() {
                    return Err(SocialLinkError::SpuriousFragment(
                        fragment.unwrap().to_string(),
                    ));
                }
                match query {
                    Some("tab=mutuals") => handle(path)
                        .map(Self::GithubProfileMutuals)
                        .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string())),
                    Some("tab=followers") => handle(path)
                        .map(Self::GithubProfileFollowers)
                        .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string())),
                    Some("tab=following") => handle(path)
                        .map(Self::GithubProfileFollowing)
                        .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string())),
                    None => handle(path)
                        .map(Self::GithubProfile)
                        .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string())),
                    Some(q) => Err(SocialLinkError::SpuriousQuery(q.to_string())),
                }
            },
            "gravatar.com" => {
                if query.is_some() {
                    return Err(SocialLinkError::SpuriousQuery(query.unwrap().to_string()));
                }
                if fragment.is_some() {
                    return Err(SocialLinkError::SpuriousFragment(
                        fragment.unwrap().to_string(),
                    ));
                }
                handle(path)
                    .map(Self::GravatarProfile)
                    .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string()))
            },
            "imdb.com" => {
                if query.is_some() {
                    return Err(SocialLinkError::SpuriousQuery(query.unwrap().to_string()));
                }
                if fragment.is_some() {
                    return Err(SocialLinkError::SpuriousFragment(
                        fragment.unwrap().to_string(),
                    ));
                }
                if let Some(id) = path.strip_prefix("name/").and_then(handle) {
                    return Ok(Self::ImdbName(id));
                }
                if let Some(id) = path.strip_prefix("title/").and_then(handle) {
                    return Ok(Self::ImdbTitle(id));
                }
                Err(SocialLinkError::UnknownPath(path.to_string()))
            },
            "instagram.com" => {
                if query.is_some() {
                    return Err(SocialLinkError::SpuriousQuery(query.unwrap().to_string()));
                }
                match fragment {
                    Some("mutuals") => handle(path)
                        .map(Self::InstagramProfileMutuals)
                        .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string())),
                    Some("followers") => handle(path)
                        .map(Self::InstagramProfileFollowers)
                        .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string())),
                    Some("following") => handle(path)
                        .map(Self::InstagramProfileFollowing)
                        .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string())),
                    None => handle(path)
                        .map(Self::InstagramProfile)
                        .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string())),
                    Some(_) => Err(SocialLinkError::SpuriousFragment(
                        fragment.unwrap().to_string(),
                    )),
                }
            },
            "intro.co" => {
                if query.is_some() {
                    return Err(SocialLinkError::SpuriousQuery(query.unwrap().to_string()));
                }
                if fragment.is_some() {
                    return Err(SocialLinkError::SpuriousFragment(
                        fragment.unwrap().to_string(),
                    ));
                }
                handle(path)
                    .map(Self::IntrocoProfile)
                    .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string()))
            },
            "linkedin.com" => {
                if query.is_some() {
                    return Err(SocialLinkError::SpuriousQuery(query.unwrap().to_string()));
                }
                if fragment.is_some() {
                    return Err(SocialLinkError::SpuriousFragment(
                        fragment.unwrap().to_string(),
                    ));
                }
                if let Some(handle) = path.strip_prefix("in/").and_then(handle) {
                    return Ok(Self::LinkedinProfile(handle));
                }
                if let Some(handle) = path.strip_prefix("company/").and_then(handle) {
                    return Ok(Self::LinkedinCompanyPage(handle));
                }
                Err(SocialLinkError::UnknownPath(path.to_string()))
            },
            "luma.com" => {
                if fragment.is_some() {
                    return Err(SocialLinkError::SpuriousFragment(
                        fragment.unwrap().to_string(),
                    ));
                }
                // `/user/` selects the profile route but lacks an identifier.
                // Do not reinterpret it as a bare event/calendar slug.
                if path == "user" {
                    return Err(SocialLinkError::UnknownPath(path.to_string()));
                }
                if let Some(value) = query.and_then(|q| q.strip_prefix("e=")) {
                    if handle(path).is_none() {
                        return Err(SocialLinkError::UnknownPath(path.to_string()));
                    }
                    let event = handle(value)
                        .filter(|_| !value.contains('&') && !value.contains('='))
                        .ok_or_else(|| {
                            SocialLinkError::SpuriousQuery(query.unwrap().to_string())
                        })?;
                    return Ok(Self::LumaEvent(event));
                }
                match query {
                    None => {},
                    Some("period=future") => {
                        return handle(path)
                            .map(Self::LumaCalendarEvents)
                            .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string()));
                    },
                    Some("period=past") => {
                        return handle(path)
                            .map(Self::LumaCalendarPastEvents)
                            .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string()));
                    },
                    Some(q) => return Err(SocialLinkError::SpuriousQuery(q.to_string())),
                }
                if let Some(handle) = path.strip_prefix("user/").and_then(handle) {
                    return Ok(Self::LumaProfile(handle));
                }
                match handle(path) {
                    Some(slug) if slug.starts_with("cal-") => Ok(Self::LumaCalendar(slug)),
                    Some(slug) if slug.starts_with("evt-") => Ok(Self::LumaEvent(slug)),
                    Some(slug) if slug.starts_with("usr-") => Ok(Self::LumaProfile(slug)),
                    Some(slug) => Ok(Self::LumaPage(slug)),
                    None => Err(SocialLinkError::UnknownPath(path.to_string())),
                }
            },
            "x.com" => {
                if query.is_some() {
                    return Err(SocialLinkError::SpuriousQuery(query.unwrap().to_string()));
                }
                if fragment == Some("posts") {
                    return handle(path)
                        .map(Self::XProfilePosts)
                        .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string()));
                }
                if fragment.is_some() {
                    return Err(SocialLinkError::SpuriousFragment(
                        fragment.unwrap().to_string(),
                    ));
                }
                if let Some(id) = path.strip_prefix("i/lists/") {
                    return id
                        .parse::<i64>()
                        .ok()
                        .filter(|id| *id > 0)
                        .filter(|_| id.bytes().all(|b| b.is_ascii_digit()))
                        .map(Self::XList)
                        .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string()));
                }
                if let Some(handle) = path.strip_suffix("/followers").and_then(handle) {
                    return Ok(Self::XProfileFollowers(handle));
                }
                if let Some(handle) = path.strip_suffix("/following").and_then(handle) {
                    return Ok(Self::XProfileFollowing(handle));
                }

                if let Some(handle) = path.strip_suffix("/mutuals").and_then(handle) {
                    return Ok(Self::XProfileMutuals(handle));
                }
                #[cfg(feature = "unstable")]
                if let Some((owner, list)) = path.split_once("/lists/") {
                    if let (Some(owner), Some(list)) = (handle(owner), handle(list)) {
                        return Ok(Self::XProfileList(owner, list));
                    }
                    return Err(SocialLinkError::UnknownPath(path.to_string()));
                }
                if let Some(handle) = path.strip_suffix("/highlights").and_then(handle) {
                    return Ok(Self::XProfileHighlights(handle));
                }
                if let Some(handle) = path.strip_suffix("/all").and_then(handle) {
                    return Ok(Self::XProfilePosts(handle));
                }
                if let Some(handle) = path.strip_suffix("/posts").and_then(handle) {
                    return Ok(Self::XProfilePosts(handle));
                }
                handle(path)
                    .map(Self::XProfile)
                    .ok_or_else(|| SocialLinkError::UnknownPath(path.to_string()))
            },
            _ => Err(SocialLinkError::UnknownHost(host.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SocialLink, SocialLinkConversionError, SocialLinkError};
    use crate::{FollowRelationship, SocialHandle};
    use alloc::{
        format,
        string::{String, ToString},
    };

    #[test]
    fn decoded_components_round_trip_in_profile_and_content_variants() {
        let constructors: &[fn(String) -> SocialLink] = &[
            SocialLink::BlueskyProfile,
            SocialLink::DiscordProfile,
            SocialLink::FacebookProfile,
            SocialLink::GithubProfile,
            SocialLink::GithubProfileFollowers,
            SocialLink::GithubProfileFollowing,
            SocialLink::GithubProfileMutuals,
            SocialLink::GitlabProfile,
            SocialLink::GravatarProfile,
            SocialLink::ImdbName,
            SocialLink::ImdbTitle,
            SocialLink::InstagramProfile,
            SocialLink::InstagramProfileFollowers,
            SocialLink::InstagramProfileFollowing,
            SocialLink::InstagramProfileMutuals,
            SocialLink::IntrocoProfile,
            SocialLink::LinkedinCompanyPage,
            SocialLink::LinkedinProfile,
            SocialLink::LocalaiProfile,
            SocialLink::LumaCalendar,
            SocialLink::LumaCalendarEvents,
            SocialLink::LumaCalendarPastEvents,
            SocialLink::LumaEvent,
            SocialLink::LumaPage,
            SocialLink::LumaProfile,
            SocialLink::MediumProfile,
            SocialLink::PinterestProfile,
            SocialLink::RedditProfile,
            SocialLink::SnapchatProfile,
            SocialLink::SubstackProfile,
            SocialLink::TelegramProfile,
            SocialLink::ThreadsProfile,
            SocialLink::TiktokProfile,
            SocialLink::TwitchProfile,
            SocialLink::WhatsappProfile,
            SocialLink::XProfile,
            SocialLink::XProfileFollowers,
            SocialLink::XProfileFollowing,
            SocialLink::XProfileHighlights,
            SocialLink::XProfileMutuals,
            SocialLink::XProfilePosts,
            SocialLink::YoutubeProfile,
        ];
        for constructor in constructors {
            // The prefix preserves Luma's calendar/event/profile classification.
            let prefix = match constructor(String::new()) {
                SocialLink::LumaCalendar(_) => "cal-",
                SocialLink::LumaEvent(_) => "evt-",
                SocialLink::LumaProfile(_) => "usr-",
                _ => "alice-",
            };
            let link = constructor(format!("{prefix}bj\u{f6}rn /?#%2F+\\"));
            let url = link.to_string();
            assert!(url.contains("bj%C3%B6rn%20%2F%3F%23%252F+%5C"), "{url}");
            assert_eq!(url.parse::<SocialLink>().unwrap(), link, "{url}");
        }
    }

    #[test]
    fn parsing_decodes_components_once_after_matching_structure() {
        for (url, expected) in [
            (
                "https://github.com/%61lice",
                SocialLink::GithubProfile("alice".into()),
            ),
            (
                "https://linkedin.com/in/bj%C3%B6rn/",
                SocialLink::LinkedinProfile("bj\u{f6}rn".into()),
            ),
            (
                "https://x.com/alice%2Ffollowers",
                SocialLink::XProfile("alice/followers".into()),
            ),
            (
                "https://luma.com/cal-abc?e=evt-a%26b%3Dc+%252F",
                SocialLink::LumaEvent("evt-a&b=c+%2F".into()),
            ),
            (
                "https://wa.me/%31%32%33",
                SocialLink::WhatsappContact("123".into()),
            ),
            (
                "https://github.com/a%25GG",
                SocialLink::GithubProfile("a%GG".into()),
            ),
            (
                "https://github.com/a%GG",
                SocialLink::GithubProfile("a%GG".into()),
            ),
        ] {
            let link = url.parse::<SocialLink>().unwrap();
            assert_eq!(link, expected, "{url}");
            assert_eq!(link.to_string().parse::<SocialLink>().unwrap(), expected);
        }
        for url in [
            "https://github.com/%FF",
            "https://linkedin.com/in/%C3%28/",
            "https://luma.com/cal-abc?e=%FF",
        ] {
            assert!(url.parse::<SocialLink>().is_err(), "{url}");
        }
    }

    #[cfg(feature = "unstable")]
    #[test]
    fn named_list_escapes_both_components() {
        let link = SocialLink::XProfileList("a/b".into(), "c%2F?#".into());
        let url = "https://x.com/a%2Fb/lists/c%252F%3F%23";
        assert_eq!(link.to_string(), url);
        assert_eq!(url.parse::<SocialLink>().unwrap(), link);
    }

    #[test]
    fn handle_conversion_does_not_decode_a_literal_escape() {
        let links: &[SocialLink] = &[
            #[cfg(feature = "linkedin")]
            SocialLink::LinkedinProfile("%61lice".into()),
            #[cfg(feature = "gitlab")]
            SocialLink::GitlabProfile("%61lice".into()),
            #[cfg(feature = "youtube")]
            SocialLink::YoutubeProfile("%61lice".into()),
        ];
        for link in links {
            assert!(matches!(
                SocialHandle::try_from(link),
                Err(SocialLinkConversionError::InvalidHandle(_))
            ));
        }
    }

    #[test]
    fn canonical_urls_and_input_spellings_round_trip() {
        for canonical in [
            "https://bsky.app/profile/alice.bsky.social",
            "https://discord.com/users/123456789012345678",
            "https://facebook.com/alice",
            "https://github.com/alice",
            "https://github.com/alice?tab=followers",
            "https://github.com/alice?tab=following",
            "https://github.com/alice?tab=mutuals",
            "https://gitlab.com/alice",
            "https://gravatar.com/alice",
            "https://imdb.com/name/nm123/",
            "https://imdb.com/title/tt123/",
            "https://instagram.com/alice",
            "https://instagram.com/alice#followers",
            "https://instagram.com/alice#following",
            "https://instagram.com/alice#mutuals",
            "https://intro.co/alice",
            "https://linkedin.com/in/alice/",
            "https://linkedin.com/company/acme/",
            "https://local.ai/alice",
            "https://luma.com/cal-abc",
            "https://luma.com/claw?period=future",
            "https://luma.com/claw?period=past",
            "https://luma.com/evt-abc",
            "https://luma.com/claw",
            "https://luma.com/user/alice",
            "https://medium.com/@alice",
            "https://pinterest.com/alice",
            "https://reddit.com/user/alice",
            "https://snapchat.com/add/alice",
            "https://substack.com/@alice",
            "https://t.me/alice",
            "https://threads.net/@alice",
            "https://tiktok.com/@alice",
            "https://twitch.tv/alice",
            "https://wa.me/alice",
            "https://wa.me/14155552671",
            "https://x.com/i/lists/9223372036854775807",
            "https://x.com/alice",
            "https://x.com/alice/followers",
            "https://x.com/alice/following",
            "https://x.com/alice/highlights",
            "https://x.com/alice/mutuals",
            "https://x.com/alice/all",
            #[cfg(feature = "unstable")]
            "https://x.com/alice/lists/friends",
            "https://youtube.com/@alice",
        ] {
            let link: SocialLink = canonical.parse().unwrap();
            assert_eq!(link.to_string(), canonical);
            assert_eq!(
                SocialLink::try_from(String::from(link.clone())).unwrap(),
                link
            );

            let (host, resource) = canonical
                .strip_prefix("https://")
                .unwrap()
                .split_once('/')
                .unwrap();
            let (path, selector) =
                resource.split_at(resource.find(['?', '#']).unwrap_or(resource.len()));
            let path = path.strip_suffix('/').unwrap_or(path);
            for (scheme, default_port) in [("http", ":80"), ("https", ":443")] {
                for www in ["", "www."] {
                    for port in ["", default_port] {
                        for slash in ["", "/"] {
                            let input =
                                format!("{scheme}://{www}{host}{port}/{path}{slash}{selector}");
                            let parsed: SocialLink = input.parse().unwrap();
                            assert_eq!(parsed, link, "{input}");
                            assert_eq!(parsed.to_string(), canonical, "{input}");
                            assert_eq!(SocialLink::try_from(input).unwrap(), link);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn aliases_and_url_normalization() {
        for (input, canonical) in [
            (
                "https://WWW.GITHUB.COM:443/alice",
                "https://github.com/alice",
            ),
            (
                "HTTP://WWW.GITHUB.COM:80/unused/../alice/",
                "https://github.com/alice",
            ),
            ("https://github.com/alice/?#", "https://github.com/alice"),
            (
                "http://www.github.com/alice%2F/",
                "https://github.com/alice%2F",
            ),
            (
                "http://ae.linkedin.com/in/alice%2F",
                "https://linkedin.com/in/alice%2F/",
            ),
            ("https://x.com/alice/posts", "https://x.com/alice/all"),
            ("https://x.com/alice#posts", "https://x.com/alice/all"),
            ("https://x.com/i/lists/001", "https://x.com/i/lists/1"),
            ("https://luma.com/usr-abc", "https://luma.com/user/usr-abc"),
        ] {
            let link: SocialLink = input.parse().unwrap();
            assert_eq!(link.to_string(), canonical);
            assert_eq!(canonical.parse::<SocialLink>().unwrap(), link);
        }

        let event: SocialLink = "http://www.lu.ma/claw/?e=custom-event".parse().unwrap();
        assert_eq!(event, SocialLink::LumaEvent("custom-event".into()));
        assert_eq!(event.to_string(), "https://luma.com/custom-event");
        assert_eq!(
            event.to_string().parse::<SocialLink>().unwrap(),
            SocialLink::LumaPage("custom-event".into())
        );
    }

    #[test]
    fn linkedin_country_hosts_normalize_profiles_and_companies() {
        for country in ["ae", "uk", "de", "fi", "us", "in", "br", "cn", "jp", "za"] {
            for (path, expected) in [
                ("in/arto", SocialLink::LinkedinProfile("arto".into())),
                (
                    "company/acme",
                    SocialLink::LinkedinCompanyPage("acme".into()),
                ),
            ] {
                for www in ["", "www."] {
                    for slash in ["", "/"] {
                        let input = format!("http://{www}{country}.linkedin.com/{path}{slash}");
                        let link: SocialLink = input.parse().unwrap();
                        assert_eq!(link, expected, "{input}");
                        assert_eq!(link.to_string(), format!("https://linkedin.com/{path}/"));
                    }
                }
            }
        }
        for input in [
            "https://ae.linkedin.com/in/arto/",
            "HTTPS://WWW.AE.LINKEDIN.COM:443/in/arto/",
        ] {
            assert_eq!(
                input.parse::<SocialLink>().unwrap().to_string(),
                "https://linkedin.com/in/arto/"
            );
        }
        for host in [
            "notlinkedin.com",
            "ae.linkedin.com.example.org",
            "ae.linkedin.example.org",
            "foo.linkedin.com",
            "a.linkedin.com",
            "a1.linkedin.com",
            "ae.www.linkedin.com",
            "www.www.linkedin.com",
            "evil.ae.linkedin.com",
        ] {
            assert!(
                matches!(
                    format!("https://{host}/in/arto/").parse::<SocialLink>(),
                    Err(SocialLinkError::UnknownHost(_))
                ),
                "{host}"
            );
        }
    }

    #[test]
    fn share_tracking_normalizes_without_losing_resource_selectors() {
        for (input, canonical) in [
            (
                "https://www.facebook.com/alice/?mibextid=abc&fbclid=def",
                "https://facebook.com/alice",
            ),
            (
                "https://www.imdb.com/name/nm123?ref_=nv_sr_srsg_0",
                "https://imdb.com/name/nm123/",
            ),
            (
                "https://www.instagram.com/alice/?igsh=abc&igshid=def#followers",
                "https://instagram.com/alice#followers",
            ),
            (
                "https://ae.linkedin.com/in/arto?utm_source=share&utm_campaign=share_via&trk=public_profile",
                "https://linkedin.com/in/arto/",
            ),
            (
                "https://www.reddit.com/u/alice/?share_id=abc&utm_medium=web",
                "https://reddit.com/user/alice",
            ),
            (
                "https://www.snapchat.com/add/alice/?share_id=abc",
                "https://snapchat.com/add/alice",
            ),
            (
                "https://substack.com/@alice/?r=abc&utm_campaign=profile",
                "https://substack.com/@alice",
            ),
            (
                "https://www.threads.com/@alice/?xmt=abc",
                "https://threads.net/@alice",
            ),
            (
                "https://www.tiktok.com/@alice/?_t=abc&_r=1&is_from_webapp=1&sender_device=pc",
                "https://tiktok.com/@alice",
            ),
            (
                "http://mobile.twitter.com/alice/followers/?s=21&t=abc",
                "https://x.com/alice/followers",
            ),
            (
                "https://m.youtube.com/@alice/?si=abc&feature=shared",
                "https://youtube.com/@alice",
            ),
            (
                "https://github.com/alice/?utm_source=share&tab=followers&utm_medium=web",
                "https://github.com/alice?tab=followers",
            ),
            (
                "https://github.com/alice/?%75tm_source=share&tab=following&",
                "https://github.com/alice?tab=following",
            ),
            (
                "https://lu.ma/calendar/?utm_source=share&e=evt-a%26b%3Dc+%252F",
                "https://luma.com/evt-a&b=c+%252F",
            ),
            (
                "https://lu.ma/calendar/?period=past&utm_source=share",
                "https://luma.com/calendar?period=past",
            ),
        ] {
            let link: SocialLink = input.parse().unwrap();
            assert_eq!(link.to_string(), canonical, "{input}");
            assert_eq!(canonical.parse::<SocialLink>().unwrap(), link, "{input}");
        }
        for input in [
            "https://github.com/alice?utm_source=share&tab=unknown",
            "https://github.com/alice?tab=followers&utm_source=share&tab=following",
            "https://luma.com/calendar?e=evt-1&utm_source=share&e=evt-2",
            "https://luma.com/calendar?e=&utm_source=share",
            "https://luma.com/calendar?e=evt-1&utm_source=share&period=past",
            "https://instagram.com/alice?igsh=abc&unexpected=1",
            "https://github.com/alice?si=abc",
            "https://x.com/alice?s=21#unknown",
            "https://wa.me/14155552671?text=hello",
        ] {
            assert!(input.parse::<SocialLink>().is_err(), "{input}");
        }
    }

    #[test]
    fn rejects_malformed_luma_event_queries() {
        for query in [
            "e=",
            "e=event&extra=1",
            "e=event&e=other",
            "e=event=other",
            "e=a/b",
        ] {
            assert!(matches!(
                format!("https://luma.com/calendar?{query}").parse::<SocialLink>(),
                Err(SocialLinkError::SpuriousQuery(_))
            ));
        }
        for path in ["", "calendar/extra", "user/alice"] {
            assert!(matches!(
                format!("https://luma.com/{path}?e=event").parse::<SocialLink>(),
                Err(SocialLinkError::UnknownPath(_))
            ));
        }
    }

    #[test]
    fn rejects_credentials_and_non_default_ports() {
        for (input, port) in [
            ("https://github.com:8443/alice", 8443),
            ("http://github.com:8080/alice", 8080),
            ("http://github.com:443/alice", 443),
            ("https://github.com:80/alice", 80),
        ] {
            assert_eq!(
                input.parse::<SocialLink>(),
                Err(SocialLinkError::SpuriousPort(port))
            );
        }
        for input in [
            "https://:secret@github.com/alice",
            "http://:secret@github.com/alice",
            "http://user@github.com/alice",
        ] {
            assert_eq!(
                input.parse::<SocialLink>(),
                Err(SocialLinkError::SpuriousCredentials)
            );
        }
    }

    #[test]
    fn relationship_conversion_is_fallible() {
        for link in [
            SocialLink::GithubProfileFollowers("alice".into()),
            SocialLink::InstagramProfileFollowers("alice".into()),
            SocialLink::XProfileFollowers("alice".into()),
        ] {
            assert_eq!(
                link.follow_relationship(),
                Some(FollowRelationship::Follower)
            );
            assert_eq!(
                FollowRelationship::try_from(&link).unwrap(),
                FollowRelationship::Follower
            );
            assert_eq!(
                FollowRelationship::try_from(link).unwrap(),
                FollowRelationship::Follower
            );
        }
        for link in [
            SocialLink::GithubProfileFollowing("alice".into()),
            SocialLink::InstagramProfileFollowing("alice".into()),
            SocialLink::XProfileFollowing("alice".into()),
        ] {
            assert_eq!(
                FollowRelationship::try_from(&link).unwrap(),
                FollowRelationship::Followee
            );
        }
        for link in [
            SocialLink::XProfile("alice".into()),
            SocialLink::XList(1),
            SocialLink::XProfilePosts("alice".into()),
        ] {
            assert_eq!(link.follow_relationship(), None);
            assert!(matches!(
                FollowRelationship::try_from(&link),
                Err(SocialLinkConversionError::NotRelationship)
            ));
        }
    }

    macro_rules! profile_conversion_test {
        ($feature:literal, $constructor:ident, $variant:ident) => {
            #[cfg(feature = $feature)]
            #[test]
            fn $constructor() {
                let handle = SocialHandle::$constructor("alice").unwrap();
                let expected = SocialLink::$variant(handle.as_str().into());
                assert_eq!(SocialLink::try_from(&handle).unwrap(), expected);
                assert_eq!(SocialLink::try_from(handle.clone()).unwrap(), expected);
                assert_eq!(SocialHandle::try_from(&expected).unwrap(), handle);
                assert_eq!(SocialHandle::try_from(expected.clone()).unwrap(), handle);
                assert_eq!(
                    SocialHandle::try_from(expected.to_string().parse::<SocialLink>().unwrap())
                        .unwrap(),
                    handle
                );
                assert!(matches!(
                    SocialHandle::try_from(SocialLink::$variant("".into())),
                    Err(SocialLinkConversionError::InvalidHandle(_))
                ));
            }
        };
    }

    profile_conversion_test!("facebook", facebook, FacebookProfile);
    profile_conversion_test!("github", github, GithubProfile);
    profile_conversion_test!("gitlab", gitlab, GitlabProfile);
    profile_conversion_test!("gravatar", gravatar, GravatarProfile);
    profile_conversion_test!("instagram", instagram, InstagramProfile);
    profile_conversion_test!("introco", introco, IntrocoProfile);
    profile_conversion_test!("linkedin", linkedin, LinkedinProfile);
    profile_conversion_test!("localai", localai, LocalaiProfile);
    profile_conversion_test!("luma", luma, LumaProfile);
    profile_conversion_test!("medium", medium, MediumProfile);
    profile_conversion_test!("pinterest", pinterest, PinterestProfile);
    profile_conversion_test!("reddit", reddit, RedditProfile);
    profile_conversion_test!("snapchat", snapchat, SnapchatProfile);
    profile_conversion_test!("substack", substack, SubstackProfile);
    profile_conversion_test!("telegram", telegram, TelegramProfile);
    profile_conversion_test!("threads", threads, ThreadsProfile);
    profile_conversion_test!("tiktok", tiktok, TiktokProfile);
    profile_conversion_test!("twitch", twitch, TwitchProfile);
    profile_conversion_test!("x", x, XProfile);
    profile_conversion_test!("youtube", youtube, YoutubeProfile);

    #[cfg(feature = "github")]
    #[test]
    fn parsed_profile_still_requires_handle_validation() {
        let link: SocialLink = "https://github.com/not%20a%20handle".parse().unwrap();
        assert_eq!(link, SocialLink::GithubProfile("not a handle".into()));
        assert!(matches!(
            SocialHandle::try_from(link),
            Err(SocialLinkConversionError::InvalidHandle(_))
        ));
    }

    #[cfg(feature = "luma")]
    #[test]
    fn luma_user_id_is_not_a_handle() {
        let link: SocialLink = "https://luma.com/usr-abc".parse().unwrap();
        assert_eq!(link, SocialLink::LumaProfile("usr-abc".into()));
        assert!(matches!(
            SocialHandle::try_from(link),
            Err(SocialLinkConversionError::InvalidHandle(_))
        ));
    }

    #[test]
    fn non_profile_links_do_not_convert_to_handles() {
        for link in [
            SocialLink::GithubProfileFollowers("alice".into()),
            SocialLink::GithubProfileFollowing("alice".into()),
            SocialLink::InstagramProfileFollowers("alice".into()),
            SocialLink::InstagramProfileFollowing("alice".into()),
            SocialLink::XProfileFollowers("alice".into()),
            SocialLink::XProfileFollowing("alice".into()),
            SocialLink::XProfileHighlights("alice".into()),
            SocialLink::XProfilePosts("alice".into()),
            SocialLink::XList(1),
            SocialLink::LinkedinCompanyPage("acme".into()),
            SocialLink::ImdbName("nm123".into()),
            SocialLink::ImdbTitle("tt123".into()),
            SocialLink::LumaCalendar("cal-abc".into()),
            SocialLink::LumaCalendarEvents("calendar".into()),
            SocialLink::LumaCalendarPastEvents("calendar".into()),
            SocialLink::LumaEvent("evt-abc".into()),
            SocialLink::LumaPage("alice".into()),
        ] {
            assert!(matches!(
                SocialHandle::try_from(&link),
                Err(SocialLinkConversionError::UnsupportedLink)
            ));
            assert!(matches!(
                SocialHandle::try_from(link),
                Err(SocialLinkConversionError::UnsupportedLink)
            ));
        }
    }

    #[cfg(not(feature = "github"))]
    #[test]
    fn disabled_platform_still_parses_links() {
        let link: SocialLink = "https://github.com/alice".parse().unwrap();
        assert_eq!(link, SocialLink::GithubProfile("alice".into()));
        assert!(matches!(
            SocialHandle::try_from(link),
            Err(SocialLinkConversionError::UnsupportedLink)
        ));
    }

    #[test]
    fn mutual_links_round_trip() {
        for (input, expected) in [
            (
                "https://github.com/alice?tab=mutuals",
                SocialLink::GithubProfileMutuals("alice".into()),
            ),
            (
                "https://instagram.com/alice#mutuals",
                SocialLink::InstagramProfileMutuals("alice".into()),
            ),
            (
                "https://x.com/alice/mutuals",
                SocialLink::XProfileMutuals("alice".into()),
            ),
        ] {
            let link: SocialLink = input.parse().unwrap();
            assert_eq!(link, expected);
            assert_eq!(link.to_string(), input);
            assert_eq!(link.follow_relationship(), Some(FollowRelationship::Mutual));
            assert!(matches!(
                SocialHandle::try_from(link),
                Err(SocialLinkConversionError::UnsupportedLink)
            ));
        }
    }

    #[cfg(feature = "unstable")]
    #[test]
    fn named_x_lists_round_trip() {
        let input = "https://x.com/alice/lists/friends";
        let link: SocialLink = input.parse().unwrap();
        assert_eq!(
            link,
            SocialLink::XProfileList("alice".into(), "friends".into())
        );
        assert_eq!(link.to_string(), input);
        for input in [
            "https://x.com/alice/lists/",
            "https://x.com/alice/lists/a/b",
        ] {
            assert!(input.parse::<SocialLink>().is_err());
        }
    }

    #[cfg(not(feature = "unstable"))]
    #[test]
    fn experimental_links_require_feature() {
        assert!(
            "https://x.com/alice/lists/friends"
                .parse::<SocialLink>()
                .is_err()
        );
    }

    #[test]
    fn x_lists() {
        let url = "https://x.com/i/lists/1234567890123456789";
        let parsed = url.parse::<SocialLink>().unwrap();
        assert!(matches!(parsed, SocialLink::XList(1234567890123456789)));
        assert_eq!(parsed.to_string(), url);
        for id in [
            "",
            "abc",
            "0",
            "-1",
            "+1",
            "9223372036854775808",
            "123/members",
        ] {
            assert!(
                format!("https://x.com/i/lists/{id}")
                    .parse::<SocialLink>()
                    .is_err()
            );
        }
    }

    macro_rules! assert_parses_as {
        ($input:literal, $variant:ident, $expected:literal) => {
            match $input.parse::<SocialLink>() {
                Ok(SocialLink::$variant(handle)) => {
                    assert_eq!(handle, $expected, "unexpected handle for {}", $input)
                },
                Ok(_) => panic!("unexpected variant for {}", $input),
                Err(_) => panic!("failed to parse {}", $input),
            }
        };
    }

    #[test]
    fn parses_documented_links() {
        assert_parses_as!("https://github.com/alice", GithubProfile, "alice");
        assert_parses_as!(
            "https://github.com/alice?tab=followers",
            GithubProfileFollowers,
            "alice"
        );
        assert_parses_as!(
            "https://github.com/alice?tab=following",
            GithubProfileFollowing,
            "alice"
        );

        assert_parses_as!("https://gravatar.com/alice", GravatarProfile, "alice");

        assert_parses_as!("https://imdb.com/name/nm1234567/", ImdbName, "nm1234567");
        assert_parses_as!("https://imdb.com/title/tt1234567/", ImdbTitle, "tt1234567");

        assert_parses_as!("https://instagram.com/alice", InstagramProfile, "alice");
        assert_parses_as!(
            "https://instagram.com/alice#followers",
            InstagramProfileFollowers,
            "alice"
        );
        assert_parses_as!(
            "https://instagram.com/alice#following",
            InstagramProfileFollowing,
            "alice"
        );

        assert_parses_as!("https://intro.co/alice", IntrocoProfile, "alice");

        assert_parses_as!("https://linkedin.com/in/alice/", LinkedinProfile, "alice");
        assert_parses_as!(
            "https://linkedin.com/company/acme/",
            LinkedinCompanyPage,
            "acme"
        );
        assert_parses_as!(
            "https://www.linkedin.com/in/alice/",
            LinkedinProfile,
            "alice"
        );

        assert_parses_as!("https://luma.com/user/alice", LumaProfile, "alice");
        assert_parses_as!("https://luma.com/usr-abc", LumaProfile, "usr-abc");
        assert_parses_as!("https://luma.com/cal-abc", LumaCalendar, "cal-abc");
        assert_parses_as!("https://luma.com/evt-abc", LumaEvent, "evt-abc");
        assert_parses_as!("https://luma.com/claw?e=y1eszitt", LumaEvent, "y1eszitt");
        assert_parses_as!("https://luma.com/y1eszitt", LumaPage, "y1eszitt");
        assert_parses_as!(
            "https://luma.com/claw?period=future",
            LumaCalendarEvents,
            "claw"
        );
        assert_parses_as!(
            "https://luma.com/cal-abc?period=past",
            LumaCalendarPastEvents,
            "cal-abc"
        );

        assert_parses_as!("https://x.com/alice", XProfile, "alice");
        assert_parses_as!("https://x.com/alice/followers", XProfileFollowers, "alice");
        assert_parses_as!("https://x.com/alice/following", XProfileFollowing, "alice");
        assert_parses_as!(
            "https://x.com/alice/highlights",
            XProfileHighlights,
            "alice"
        );
        assert_parses_as!("https://x.com/alice/all", XProfilePosts, "alice");
        assert_parses_as!("https://x.com/alice/posts", XProfilePosts, "alice");
        assert_parses_as!("https://x.com/alice#posts", XProfilePosts, "alice");
    }

    #[test]
    fn rejects_unsupported_or_malformed_links() {
        for input in [
            "",
            "ftp://github.com/alice",
            "javascript:alice",
            "//github.com/alice",
            "github.com/alice",
            "https://github.com/",
            "https://github.com/alice/extra",
            "https://github.com/alice//",
            "https://github.com/alice?tab=unknown",
            "https://gravatar.com/",
            "https://imdb.com/name/",
            "https://imdb.com/title/",
            "https://imdb.com/name/nm1234567//",
            "https://instagram.com/alice#unknown",
            "https://intro.co/alice/extra",
            "https://linkedin.com/in/",
            "https://linkedin.com/company/",
            "https://linkedin.com/in/alice//",
            "https://linkedin.com/company/acme//",
            "https://luma.com/",
            "https://luma.com/user",
            "https://luma.com/user/",
            "https://luma.com/user//",
            "https://luma.com/alice/extra",
            "https://luma.com/alice?k=c",
            "https://luma.com/alice?period=now",
            "https://luma.com/?period=past",
            "https://luma.com/alice#guests",
            "https://x.com/",
            "https://x.com/alice/unknown",
            "https://x.com/alice/followers//",
            "https://x.com/i/lists/1//",
        ] {
            assert!(input.parse::<SocialLink>().is_err(), "accepted {}", input);
        }
    }

    #[test]
    fn reports_specific_errors() {
        assert!(matches!(
            "".parse::<SocialLink>(),
            Err(SocialLinkError::FailedParse(_))
        ));
        assert!(matches!(
            "ftp://github.com/alice".parse::<SocialLink>(),
            Err(SocialLinkError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            "https://example.com/alice".parse::<SocialLink>(),
            Err(SocialLinkError::UnknownHost(_))
        ));
        assert!(matches!(
            "https://user@github.com/alice".parse::<SocialLink>(),
            Err(SocialLinkError::SpuriousCredentials)
        ));
        assert!(matches!(
            "https://github.com/alice?tab=unknown".parse::<SocialLink>(),
            Err(SocialLinkError::SpuriousQuery(_))
        ));
        assert!(matches!(
            "https://github.com/alice#unknown".parse::<SocialLink>(),
            Err(SocialLinkError::SpuriousFragment(_))
        ));
        assert!(matches!(
            "https://github.com/".parse::<SocialLink>(),
            Err(SocialLinkError::UnknownPath(_))
        ));
    }
}
