// SPDX-License-Identifier: Apache-2.0
use crate::{Body, Error, FRAME, Poll, Refresh, config::Url};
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

/// Bounded HTTP/1 response parser. The scratch buffer belongs to the
/// transport and can be reused after a redirect.
pub struct Response<'a, 'b, 'c> {
    scratch: &'c mut [u8; 4096],
    used: usize,
    pending: Option<(Poll<'a>, &'b mut [u8; FRAME])>,
    body: Option<Body<'a, 'b>>,
}

impl<'a, 'b, 'c> Response<'a, 'b, 'c> {
    pub fn new(poll: Poll<'a>, frame: &'b mut [u8; FRAME], scratch: &'c mut [u8; 4096]) -> Self {
        Self {
            scratch,
            used: 0,
            pending: Some((poll, frame)),
            body: None,
        }
    }

    /// Drop on error. A redirect ends this connection immediately.
    pub fn push(&mut self, mut data: &[u8]) -> Result<Option<Outcome<'a, 'b>>, Error> {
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
                let (poll, frame) = self.pending.take().ok_or(Error::Status)?;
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
                    return Ok(Some(Outcome::Redirect(
                        target.try_into().map_err(|_| Error::Redirect)?,
                        poll.redirect(status, "https")?,
                        frame,
                    )));
                }
                self.body = Some(poll.response(status, &fields, frame)?);
                break;
            }
        }
        if let Some(body) = self.body.as_mut() {
            body.push(data)?;
        }
        Ok(None)
    }

    pub fn finish(self) -> Result<Outcome<'a, 'b>, Error> {
        Ok(Outcome::Image(self.body.ok_or(Error::Header)?.finish()?))
    }
}
