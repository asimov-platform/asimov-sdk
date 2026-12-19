// This is free and unencumbered software released into the public domain.

#![cfg(feature = "gzip")]

extern crate alloc;

use alloc::{collections::VecDeque, vec, vec::Vec};
use asimov_http::{
    Component, ContentDigest, Message, SecretKey, SignatureInput, SignatureParams, Signer,
    VerificationPolicy, Verifier,
    body::{ACCEPTED_CODINGS, BodyError, CodingError, DecodingBody, DecodingError, VerifyingBody},
    key_id,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use bytes::Bytes;
use core::{
    pin::Pin,
    task::{Context, Poll},
};
use flate2::{Compression, write::GzEncoder};
use http::{HeaderMap, Response, StatusCode};
use http_body::{Body, Frame};
use http_body_util::BodyExt as _;
use std::io::Write as _;

const NOW: i64 = 100;
const CONTENT: &[u8] = b"{\"name\":\"jack\"}\n{\"name\":\"naval\"}\n";

struct Frames(VecDeque<Result<Frame<Bytes>, std::io::Error>>);

impl Body for Frames {
    type Data = Bytes;
    type Error = std::io::Error;
    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        Poll::Ready(self.get_mut().0.pop_front())
    }
}

fn gzip(content: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(content).unwrap();
    encoder.finish().unwrap()
}

/// A response in `coding`, whose digest and signature, in its headers,
/// cover `signed`, and which sends `sent` in data frames of `size` bytes.
fn signed(
    coding: Option<&str>,
    signed: &[u8],
    sent: &[u8],
    size: usize,
) -> (Response<Frames>, Verifier) {
    let key = SecretKey::from_bytes(&[7; 32]);
    let id = key_id(&key.public());
    let mut components = vec![
        Component::new("@status").unwrap(),
        Component::new("content-digest").unwrap(),
    ];
    let mut message = Message::response(StatusCode::OK, HeaderMap::new(), None).unwrap();
    if let Some(coding) = coding {
        components.push(Component::new("content-encoding").unwrap());
        message
            .headers
            .insert("content-encoding", coding.parse().unwrap());
    }
    message.headers.insert(
        "content-digest",
        ContentDigest::new(signed).to_field_value().parse().unwrap(),
    );
    message
        .headers
        .insert("content-length", sent.len().to_string().parse().unwrap());
    let params = SignatureParams {
        created: NOW,
        expires: Some(NOW + 60),
        nonce: Some(STANDARD.encode([1; 16])),
        key_id: id.clone(),
        tag: None,
    };
    let input = SignatureInput::new(components.clone(), params).unwrap();
    Signer::new(key.clone(), "s", input)
        .unwrap()
        .sign(&message)
        .unwrap()
        .append_to(&mut message.headers)
        .unwrap();
    let frames = sent
        .chunks(size)
        .map(|chunk| Ok(Frame::data(Bytes::copy_from_slice(chunk))))
        .collect();
    let mut response = Response::new(Frames(frames));
    *response.headers_mut() = message.headers;
    let policy = VerificationPolicy::new(components);
    let verifier = Verifier::new(key.public(), &id, "s", policy).unwrap();
    (response, verifier)
}

type Decoded = DecodingBody<VerifyingBody<Frames>>;

fn verify_then_decode(response: Response<Frames>, verifier: Verifier) -> Response<Decoded> {
    let response = VerifyingBody::response(response, None, Some(verifier), NOW).unwrap();
    DecodingBody::response(response).unwrap()
}

/// The decoded content, or the first failure.
async fn collect(body: &mut Decoded) -> Result<Vec<u8>, DecodingError<BodyError<std::io::Error>>> {
    let mut content = Vec::new();
    while let Some(frame) = body.frame().await {
        if let Ok(data) = frame?.into_data() {
            content.extend_from_slice(&data);
        }
    }
    Ok(content)
}

#[test]
fn clients_accept_gzip_alone() {
    assert_eq!(ACCEPTED_CODINGS, "gzip");
}

#[tokio::test]
async fn gzip_verifies_as_sent_and_decodes_after() {
    let sent = gzip(CONTENT);
    for coding in ["gzip", "x-gzip", "GZIP", "identity, gzip"] {
        for size in [1, 7, sent.len()] {
            let (response, verifier) = signed(Some(coding), &sent, &sent, size);
            let response = verify_then_decode(response, verifier);
            assert!(!response.headers().contains_key("content-encoding"));
            assert!(!response.headers().contains_key("content-length"));
            // The digest describes the content as sent, still:
            assert!(response.headers().contains_key("content-digest"));
            let mut body = response.into_body();
            assert_eq!(collect(&mut body).await.unwrap(), CONTENT, "{coding}");
            assert!(body.is_end_stream());
        }
    }
}

#[tokio::test]
async fn gzip_of_more_than_one_member_decodes_whole() {
    let mut sent = gzip(&CONTENT[..16]);
    sent.extend(gzip(&CONTENT[16..]));
    let (response, verifier) = signed(Some("gzip"), &sent, &sent, 5);
    let mut body = verify_then_decode(response, verifier).into_body();
    assert_eq!(collect(&mut body).await.unwrap(), CONTENT);
}

#[tokio::test]
async fn content_without_a_coding_passes_through() {
    for coding in [None, Some("identity")] {
        let (response, verifier) = signed(coding, CONTENT, CONTENT, 10);
        let response = verify_then_decode(response, verifier);
        assert_eq!(
            response.headers()["content-length"],
            CONTENT.len().to_string()
        );
        let mut body = response.into_body();
        assert_eq!(collect(&mut body).await.unwrap(), CONTENT);
    }
}

#[tokio::test]
async fn empty_gzip_content_decodes_as_empty() {
    // As a response to `HEAD`, or a `304`, has:
    let (response, verifier) = signed(Some("gzip"), b"", b"", 1);
    let mut body = verify_then_decode(response, verifier).into_body();
    assert_eq!(collect(&mut body).await.unwrap(), b"");
}

#[tokio::test]
async fn content_that_a_proxy_changed_never_verifies() {
    let sent = gzip(CONTENT);
    // Decompressed on the way, as Cloudflare does for a client that doesn't
    // accept gzip, which also drops the `Content-Encoding`:
    let (mut response, verifier) = signed(Some("gzip"), &sent, CONTENT, 8);
    response.headers_mut().remove("content-encoding");
    let mut body = verify_then_decode(response, verifier).into_body();
    assert!(matches!(
        collect(&mut body).await,
        Err(DecodingError::Inner(BodyError::Integrity(_)))
    ));
    // Compressed again on the way, to other gzip:
    let mut other = sent.clone();
    other[9] ^= 0xff; // The OS byte of the gzip header.
    let (response, verifier) = signed(Some("gzip"), &sent, &other, 8);
    let mut body = verify_then_decode(response, verifier).into_body();
    assert!(matches!(
        collect(&mut body).await,
        Err(DecodingError::Inner(BodyError::Integrity(_)))
    ));
}

#[tokio::test]
async fn gzip_that_is_truncated_corrupt_or_followed_by_more_fails() {
    let whole = gzip(CONTENT);
    let truncated = whole[..whole.len() - 4].to_vec();
    let mut corrupt = whole.clone();
    let last = corrupt.len() - 8;
    corrupt[last] ^= 0xff; // The CRC-32 of the content.
    let mut followed = whole.clone();
    followed.extend_from_slice(b"more");
    for sent in [truncated, corrupt, followed] {
        // Signed as sent, so that it verifies, and fails only to decode:
        let (response, verifier) = signed(Some("gzip"), &sent, &sent, 9);
        let mut body = verify_then_decode(response, verifier).into_body();
        assert!(matches!(
            collect(&mut body).await,
            Err(DecodingError::Coding(CodingError::Gzip(_)))
        ));
        assert!(body.frame().await.is_none());
    }
}

#[test]
fn other_codings_are_unsupported() {
    for coding in ["br", "zstd", "deflate", "gzip, gzip", "br, gzip"] {
        let (response, _) = signed(Some(coding), b"", b"", 1);
        match DecodingBody::response(response) {
            Err(CodingError::Unsupported(codings)) => {
                assert_eq!(codings, coding.to_ascii_lowercase());
            },
            _ => panic!("{coding} decoded"),
        }
    }
}

#[tokio::test]
async fn trailers_follow_the_last_decoded_data() {
    let sent = gzip(CONTENT);
    let mut trailers = HeaderMap::new();
    trailers.insert("x-trailer", "1".parse().unwrap());
    let mut frames: VecDeque<_> = sent
        .chunks(6)
        .map(|chunk| Ok(Frame::data(Bytes::copy_from_slice(chunk))))
        .collect();
    frames.push_back(Ok(Frame::trailers(trailers.clone())));
    let response = Response::builder()
        .header("content-encoding", "gzip")
        .body(Frames(frames))
        .unwrap();
    let mut body = DecodingBody::response(response).unwrap().into_body();
    let mut content = Vec::new();
    let mut last = None;
    while let Some(frame) = body.frame().await {
        let frame = frame.unwrap();
        assert!(last.is_none(), "a frame followed the trailers");
        match frame.into_data() {
            Ok(data) => content.extend_from_slice(&data),
            Err(frame) => last = frame.into_trailers().ok(),
        }
    }
    assert_eq!(content, CONTENT);
    assert_eq!(last, Some(trailers));
    // Data after the trailers isn't content:
    let mut frames: VecDeque<_> = [Ok(Frame::data(Bytes::from(sent.clone())))].into();
    frames.push_back(Ok(Frame::trailers(HeaderMap::new())));
    frames.push_back(Ok(Frame::data(Bytes::from(sent))));
    let response = Response::builder()
        .header("content-encoding", "gzip")
        .body(Frames(frames))
        .unwrap();
    let mut body = DecodingBody::response(response).unwrap().into_body();
    assert!(body.frame().await.unwrap().unwrap().is_data());
    assert!(body.frame().await.unwrap().unwrap().is_trailers());
    assert!(matches!(
        body.frame().await,
        Some(Err(DecodingError::Coding(CodingError::Gzip(_))))
    ));
}

#[tokio::test]
async fn failures_of_the_wrapped_body_pass_through() {
    let frames = [
        Ok(Frame::data(Bytes::from(gzip(CONTENT)))),
        Err(std::io::Error::other("reset")),
    ];
    let response = Response::builder()
        .header("content-encoding", "gzip")
        .body(Frames(frames.into()))
        .unwrap();
    let mut body = DecodingBody::response(response).unwrap().into_body();
    assert!(body.frame().await.unwrap().unwrap().is_data());
    assert!(matches!(
        body.frame().await,
        Some(Err(DecodingError::Inner(error))) if error.to_string() == "reset"
    ));
    assert!(body.frame().await.is_none());
}
