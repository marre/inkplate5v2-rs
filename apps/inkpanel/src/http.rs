// SPDX-License-Identifier: Apache-2.0
use crate::{Error, FRAME, ImageSink, Ingestion, Poll, RawSink, Received, Refresh, config::Url};
use core::fmt::Write;
use heapless::{String, Vec};

pub fn request(url: &Url<'_>, poll: &Poll<'_>) -> Result<Vec<u8, 512>, Error> {
    let mut line = String::<360>::new();
    write!(line, "GET {} HTTP/1.1\r\nHost: {}", url.path, url.host).map_err(|_| Error::Length)?;
    if url.port != 443 {
        write!(line, ":{}", url.port).map_err(|_| Error::Length)?;
    }
    let mut bytes = Vec::new();
    let mut add = |s: &[u8]| bytes.extend_from_slice(s).map_err(|_| Error::Length);
    add(line.as_bytes())?;
    add(b"\r\nAccept-Encoding: identity\r\nConnection: close\r\n")?;
    if let Some(tag) = poll.if_none_match() {
        add(b"If-None-Match: ")?;
        add(tag)?;
        add(b"\r\n")?;
    }
    add(b"\r\n")?;
    Ok(bytes)
}

pub enum Outcome<'a, 'b> {
    Image(Option<Refresh<'a, 'b>>),
    Redirect(String<160>, Poll<'a>, &'b mut [u8; FRAME]),
}

/// A redirect carries the unused sink to the next connection.
pub type Redirect<'a, S> = (String<160>, Poll<'a>, S);

/// Bounded HTTP/1 response parser independent of the source image format.
pub struct Transport<'a, 'c, S: ImageSink> {
    scratch: &'c mut [u8; 4096],
    used: usize,
    pending: Option<(Poll<'a>, S)>,
    body: Option<Ingestion<'a, S>>,
    failed: bool,
}

impl<'a, 'c, S: ImageSink> Transport<'a, 'c, S> {
    pub fn new(poll: Poll<'a>, sink: S, scratch: &'c mut [u8; 4096]) -> Self {
        Self {
            scratch,
            used: 0,
            pending: Some((poll, sink)),
            body: None,
            failed: false,
        }
    }

    /// Errors are sticky; redirects terminate this connection immediately.
    pub fn push(&mut self, data: &[u8]) -> Result<Option<Redirect<'a, S>>, Error> {
        if self.failed || (self.pending.is_none() && self.body.is_none()) {
            return Err(Error::Status);
        }
        let result = self.push_inner(data);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn push_inner(&mut self, mut data: &[u8]) -> Result<Option<Redirect<'a, S>>, Error> {
        if self.body.is_none() {
            while let Some((&byte, rest)) = data.split_first() {
                data = rest;
                if byte == b'\n' && !self.scratch[..self.used].ends_with(b"\r") {
                    return Err(Error::Header);
                }
                *self.scratch.get_mut(self.used).ok_or(Error::Header)? = byte;
                self.used += 1;
                let head = &self.scratch[..self.used];
                if !head.ends_with(b"\r\n\r\n") {
                    continue;
                }
                let mut headers = [httparse::EMPTY_HEADER; 40];
                let mut response = httparse::Response::new(&mut headers);
                if response.parse(head).map_err(|_| Error::Header)?
                    != httparse::Status::Complete(self.used)
                {
                    return Err(Error::Header);
                }
                let status = response.code.ok_or(Error::Status)?;
                let (poll, sink) = self.pending.take().ok_or(Error::Status)?;
                let mut fields = Vec::<_, 40>::new();
                let mut location = None;
                for h in response.headers {
                    if h.name.eq_ignore_ascii_case("location")
                        && location.replace(h.value).is_some()
                    {
                        return Err(Error::Redirect);
                    }
                    fields.push((h.name, h.value)).map_err(|_| Error::Header)?;
                }
                if matches!(status, 301 | 302 | 303 | 307 | 308) {
                    let target = core::str::from_utf8(location.ok_or(Error::Redirect)?)
                        .map_err(|_| Error::Redirect)?;
                    Url::parse(target).map_err(|_| Error::Redirect)?;
                    return Ok(Some((
                        target.try_into().map_err(|_| Error::Redirect)?,
                        poll.redirect(status, "https")?,
                        sink,
                    )));
                }
                self.body = Some(poll.begin(status, &fields, sink)?);
                break;
            }
        }
        if let Some(body) = self.body.as_mut() {
            body.push(data)?;
        }
        Ok(None)
    }

    pub fn finish(self) -> Result<Received<'a, S::Output>, Error> {
        if self.failed {
            return Err(Error::Header);
        }
        self.body.ok_or(Error::Header)?.finish()
    }
}

/// Native BIN adapter preserving the existing network and TLS interface.
pub struct Response<'a, 'b, 'c>(Transport<'a, 'c, RawSink<'b>>);

impl<'a, 'b, 'c> Response<'a, 'b, 'c> {
    pub fn new(poll: Poll<'a>, frame: &'b mut [u8; FRAME], scratch: &'c mut [u8; 4096]) -> Self {
        Self(Transport::new(poll, RawSink::new(frame), scratch))
    }

    pub fn push(&mut self, data: &[u8]) -> Result<Option<Outcome<'a, 'b>>, Error> {
        Ok(self
            .0
            .push(data)?
            .map(|(target, poll, sink)| Outcome::Redirect(target, poll, sink.into_frame())))
    }

    pub fn finish(self) -> Result<Outcome<'a, 'b>, Error> {
        Ok(Outcome::Image(match self.0.finish()? {
            Received::NotModified => None,
            Received::Image(pending, frame) => pending.complete(frame),
        }))
    }
}
