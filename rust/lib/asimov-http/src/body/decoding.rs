// This is free and unencumbered software released into the public domain.

//! Content decoding after verification, for clients.

use alloc::{boxed::Box, string::String, vec::Vec};
use bytes::Bytes;
use core::{
    mem,
    pin::Pin,
    task::{Context, Poll},
};
use flate2::write::MultiGzDecoder;
use http::{
    HeaderMap, HeaderValue, Response,
    header::{CONTENT_ENCODING, CONTENT_LENGTH},
};
use http_body::{Body, Frame, SizeHint};
use std::io::{self, Write as _};

/// The `Accept-Encoding` of a client that decodes with [`DecodingBody`]:
/// gzip alone.
///
/// A proxy may change the content coding of a response that a client accepts
/// in another coding or none: Cloudflare, for one, asks every origin for
/// gzip and decompresses it for a client that doesn't accept that. A client
/// that verifies a digest of the content as sent, which such a change
/// breaks, can ask for gzip instead and decode it after verification. The
/// server must then compress the content itself, before it digests it.
pub const ACCEPTED_CODINGS: HeaderValue = HeaderValue::from_static("gzip");

/// A frame-preserving body that decodes gzip content as its data arrives.
///
/// Wrap a [`VerifyingBody`](super::VerifyingBody) in it to verify the content
/// as sent, which the digest covers, and decode it after: decoded data is as
/// provisional as the data it comes from, until the wrapped body ends without
/// failure. Content without a content coding passes through as it is.
/// Trailers follow the last decoded data.
pub struct DecodingBody<B> {
    inner: Pin<Box<B>>,
    gzip: Option<Gzip>,
    trailers: Option<HeaderMap>,
    done: bool,
}

impl<B> DecodingBody<B> {
    /// Wraps a response to decode its content as its `Content-Encoding` says.
    ///
    /// Content in gzip, or `x-gzip`, loses its `Content-Encoding` and
    /// `Content-Length`, which describe it as sent. Empty content decodes as
    /// empty, as a response to `HEAD` has. Content in any other coding, or in
    /// more than one, is [`CodingError::Unsupported`]. `identity` counts as no
    /// coding.
    pub fn response(mut response: Response<B>) -> Result<Response<Self>, CodingError> {
        let mut codings = Vec::new();
        for value in response.headers().get_all(CONTENT_ENCODING) {
            let value = String::from_utf8_lossy(value.as_bytes());
            codings.extend(
                value
                    .split(',')
                    .map(|coding| coding.trim().to_ascii_lowercase())
                    .filter(|coding| !coding.is_empty() && coding != "identity"),
            );
        }
        let gzip = match codings.as_slice() {
            [] => None,
            [coding] if coding == "gzip" || coding == "x-gzip" => Some(Gzip::default()),
            _ => return Err(CodingError::Unsupported(codings.join(", "))),
        };
        if gzip.is_some() {
            response.headers_mut().remove(CONTENT_ENCODING);
            response.headers_mut().remove(CONTENT_LENGTH);
        }
        Ok(response.map(|inner| Self {
            inner: Box::pin(inner),
            gzip,
            trailers: None,
            done: false,
        }))
    }
}

impl<B: Body<Data = Bytes>> Body for DecodingBody<B> {
    type Data = Bytes;
    type Error = DecodingError<B::Error>;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let this = self.get_mut();
        if let Some(trailers) = this.trailers.take() {
            return Poll::Ready(Some(Ok(Frame::trailers(trailers))));
        }
        if this.done {
            return Poll::Ready(None);
        }
        loop {
            let frame = match this.inner.as_mut().poll_frame(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Some(Ok(frame))) => frame,
                Poll::Ready(Some(Err(error))) => {
                    this.done = true;
                    return Poll::Ready(Some(Err(DecodingError::Inner(error))));
                },
                Poll::Ready(None) => {
                    this.done = true;
                    let rest = this.gzip.as_mut().map_or(Ok(Bytes::new()), Gzip::finish);
                    return Poll::Ready(match rest {
                        Ok(rest) if rest.is_empty() => None,
                        Ok(rest) => Some(Ok(Frame::data(rest))),
                        Err(error) => Some(Err(CodingError::Gzip(error).into())),
                    });
                },
            };
            let Some(gzip) = &mut this.gzip else {
                return Poll::Ready(Some(Ok(frame)));
            };
            let decoded = match frame.into_data() {
                Ok(data) => gzip.decode(&data),
                Err(frame) => match frame.into_trailers() {
                    // The content ends where its trailers begin.
                    Ok(trailers) => {
                        this.trailers = Some(trailers);
                        gzip.finish()
                    },
                    Err(frame) => return Poll::Ready(Some(Ok(frame))),
                },
            };
            match decoded {
                Ok(data) if !data.is_empty() => return Poll::Ready(Some(Ok(Frame::data(data)))),
                Ok(_) => {
                    if let Some(trailers) = this.trailers.take() {
                        return Poll::Ready(Some(Ok(Frame::trailers(trailers))));
                    }
                },
                Err(error) => {
                    this.done = true;
                    this.trailers = None;
                    return Poll::Ready(Some(Err(CodingError::Gzip(error).into())));
                },
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.done && self.trailers.is_none()
    }

    fn size_hint(&self) -> SizeHint {
        match self.gzip {
            None => self.inner.size_hint(),
            Some(_) => SizeHint::default(),
        }
    }
}

/// A gzip decoder of content that arrives in pieces, which may hold more
/// than one gzip member, as RFC 1952 allows.
struct Gzip {
    decoder: MultiGzDecoder<Vec<u8>>,
    started: bool,
    finished: bool,
}

impl Default for Gzip {
    fn default() -> Self {
        Self {
            decoder: MultiGzDecoder::new(Vec::new()),
            started: false,
            finished: false,
        }
    }
}

impl Gzip {
    /// Decodes another piece of the content, giving what it yields so far.
    fn decode(&mut self, data: &[u8]) -> io::Result<Bytes> {
        if data.is_empty() {
            return Ok(Bytes::new());
        }
        if self.finished {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "data after the end of the content",
            ));
        }
        self.started = true;
        self.decoder.write_all(data)?;
        self.decoder.flush()?;
        Ok(mem::take(self.decoder.get_mut()).into())
    }

    /// Ends the content, giving what remains of it, if it is whole.
    fn finish(&mut self) -> io::Result<Bytes> {
        if mem::replace(&mut self.finished, true) || !self.started {
            return Ok(Bytes::new());
        }
        self.decoder.try_finish()?;
        Ok(mem::take(self.decoder.get_mut()).into())
    }
}

/// Content that [`DecodingBody`] can't decode.
#[derive(Debug, thiserror::Error)]
pub enum CodingError {
    /// The content coding, or more than one, is other than gzip.
    #[error("unsupported content coding: {0}")]
    Unsupported(String),
    /// The content isn't whole gzip, or other data follows it.
    #[error("invalid gzip content: {0}")]
    Gzip(io::Error),
}

/// A failure of a [`DecodingBody`], or of the body that it decodes.
#[derive(Debug, thiserror::Error)]
pub enum DecodingError<E> {
    /// The wrapped body failed, such as in its transport or verification.
    #[error(transparent)]
    Inner(E),
    /// The content couldn't be decoded.
    #[error(transparent)]
    Coding(#[from] CodingError),
}
