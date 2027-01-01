// SPDX-License-Identifier: Apache-2.0
#![no_std]

use sha2::{Digest, Sha256};

pub mod config;
pub mod http;
pub mod image;
pub mod jpeg;
#[cfg(target_arch = "xtensa")]
pub mod network;
pub mod png;
pub mod retained;
pub mod schedule;
pub mod serial;
#[cfg(any(target_arch = "xtensa", test))]
mod tls;

pub const FRAME: usize = 460_800;
const MAX_TAG: usize = 128;
type Hash = [u8; 32];

/// Exact layout: magic/version, config hash, image hash, tag length,
/// zero-padded tag, SHA-256 of all preceding bytes.
const END: usize = 4 + 32 + 32 + 1 + MAX_TAG;
pub type Record = [u8; END + 32];

fn opaque(raw: &[u8]) -> &[u8] {
    raw.strip_prefix(b"W/").unwrap_or(raw)
}

fn valid_tag(raw: &[u8]) -> bool {
    let quoted = opaque(raw);
    raw.len() <= MAX_TAG
        && matches!(quoted, [b'"', inner @ .., b'"'] if inner.iter().all(|&b| b == 0x21 || (0x23..=0x7e).contains(&b) || b >= 0x80))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Status,
    Header,
    Length,
    Redirect,
    Image,
}

/// One GET, borrowing the retained record exclusively through completion.
/// Supply canonical settings including the exact URL. Only pass trusted
/// timer-wake records here. Cold boots require an empty record.
pub struct Poll<'a> {
    record: &'a mut Record,
    config: Hash,
    known: bool,
    redirected: bool,
}

impl<'a> Poll<'a> {
    pub fn new(record: &'a mut Record, settings: &[u8]) -> Self {
        let config = Sha256::digest(settings).into();
        let n = usize::from(record[68]);
        let known = &record[..4] == b"IPD1"
            && record[4..36] == config
            && n <= MAX_TAG
            && (n == 0 || valid_tag(&record[69..69 + n]))
            && Sha256::digest(&record[..END])[..] == record[END..];
        if !known {
            record.fill(0);
        }
        Self {
            record,
            config,
            known,
            redirected: false,
        }
    }

    pub fn if_none_match(&self) -> Option<&[u8]> {
        let n = usize::from(self.record[68]);
        (self.known && !self.redirected && n != 0).then(|| &self.record[69..69 + n])
    }

    /// The transport must parse an absolute URL and validate its authority.
    pub fn redirect(mut self, status: u16, scheme: &str) -> Result<Self, Error> {
        if self.redirected || !matches!(status, 301 | 302 | 303 | 307 | 308) || scheme != "https" {
            return Err(Error::Redirect);
        }
        self.redirected = true;
        Ok(self)
    }

    /// Compatibility entry point for the native BIN path.
    pub fn response<'b>(
        self,
        status: u16,
        fields: &[(&str, &[u8])],
        frame: &'b mut [u8; FRAME],
    ) -> Result<Body<'a, 'b>, Error> {
        Ok(Body(self.begin(status, fields, RawSink::new(frame))?))
    }

    /// Validate HTTP metadata before forwarding any bytes to an image sink.
    pub fn begin<S: ImageSink>(
        self,
        status: u16,
        fields: &[(&str, &[u8])],
        sink: S,
    ) -> Result<Ingestion<'a, S>, Error> {
        let mut tag = None;
        let mut length = None;
        let mut encoded = false;
        for &(name, value) in fields {
            if name.eq_ignore_ascii_case("etag") {
                if !valid_tag(value) || tag.replace(value).is_some() {
                    return Err(Error::Header);
                }
            } else if name.eq_ignore_ascii_case("content-length") {
                if length.is_some() || value.is_empty() {
                    return Err(Error::Length);
                }
                let mut n = 0usize;
                for &b in value {
                    if !b.is_ascii_digit() {
                        return Err(Error::Length);
                    }
                    n = n
                        .checked_mul(10)
                        .and_then(|n| n.checked_add(usize::from(b - b'0')))
                        .ok_or(Error::Length)?;
                }
                sink.check_length(n)?;
                length = Some(n);
            } else if name.eq_ignore_ascii_case("content-encoding") {
                if encoded || !value.eq_ignore_ascii_case(b"identity") {
                    return Err(Error::Header);
                }
                encoded = true;
            } else if name.eq_ignore_ascii_case("transfer-encoding") {
                return Err(Error::Header);
            }
        }
        match status {
            200 if length.is_none() => return Err(Error::Length),
            200 => (),
            304 if self.if_none_match().is_some()
                && (tag.is_none() || tag.map(opaque) == self.if_none_match().map(opaque)) => {}
            _ => return Err(Error::Status),
        }
        let mut candidate = [0; END + 32];
        candidate[..4].copy_from_slice(b"IPD1");
        candidate[4..36].copy_from_slice(&self.config);
        if let Some(t) = tag.filter(|_| !self.redirected) {
            candidate[68] = t.len() as u8;
            candidate[69..69 + t.len()].copy_from_slice(t);
        }
        Ok(Ingestion {
            pending: Pending {
                poll: self,
                candidate,
            },
            sink,
            remaining: if status == 304 {
                0
            } else {
                length.ok_or(Error::Length)?
            },
            unchanged: status == 304,
            failed: false,
        })
    }
}

/// Caller-owned sink; length policy is format-specific. No allocation or
/// network ownership is imposed. Finish validates the complete encoded stream
/// or returns bounded staged data for decoding after radio shutdown.
pub trait ImageSink {
    type Output;
    /// Maximum encoded bytes per transport call before yielding to the network runner.
    const PUSH_LIMIT: usize = 16_384;
    fn check_length(&self, length: usize) -> Result<(), Error>;
    fn push(&mut self, data: &[u8]) -> Result<(), Error>;
    fn finish(self) -> Result<Self::Output, Error>;
}

pub struct RawSink<'b> {
    frame: &'b mut [u8; FRAME],
    count: usize,
}

impl<'b> RawSink<'b> {
    pub fn new(frame: &'b mut [u8; FRAME]) -> Self {
        Self { frame, count: 0 }
    }

    pub(crate) fn into_frame(self) -> &'b mut [u8; FRAME] {
        self.frame
    }
}

impl<'b> ImageSink for RawSink<'b> {
    type Output = &'b mut [u8; FRAME];

    fn check_length(&self, length: usize) -> Result<(), Error> {
        if length == FRAME {
            Ok(())
        } else {
            Err(Error::Length)
        }
    }

    fn push(&mut self, data: &[u8]) -> Result<(), Error> {
        let end = self.count.checked_add(data.len()).ok_or(Error::Length)?;
        self.frame
            .get_mut(self.count..end)
            .ok_or(Error::Length)?
            .copy_from_slice(data);
        self.count = end;
        Ok(())
    }

    fn finish(self) -> Result<Self::Output, Error> {
        self.check_length(self.count)?;
        Ok(self.frame)
    }
}

/// Bounded staging for a decoder that must run outside the network phase.
/// Capacity is chosen by the caller, not from untrusted headers.
pub struct StagedSink<'b> {
    bytes: &'b mut [u8],
    used: usize,
}

impl<'b> StagedSink<'b> {
    pub fn new(bytes: &'b mut [u8]) -> Self {
        Self { bytes, used: 0 }
    }
}

impl<'b> ImageSink for StagedSink<'b> {
    type Output = &'b [u8];

    fn check_length(&self, length: usize) -> Result<(), Error> {
        if length != 0 && length <= self.bytes.len() {
            Ok(())
        } else {
            Err(Error::Length)
        }
    }

    fn push(&mut self, data: &[u8]) -> Result<(), Error> {
        let end = self.used.checked_add(data.len()).ok_or(Error::Length)?;
        self.bytes
            .get_mut(self.used..end)
            .ok_or(Error::Length)?
            .copy_from_slice(data);
        self.used = end;
        Ok(())
    }

    fn finish(self) -> Result<Self::Output, Error> {
        self.check_length(self.used)?;
        Ok(&self.bytes[..self.used])
    }
}

/// Exact HTTP message length, independent of decoded image size.
pub struct Ingestion<'a, S> {
    pending: Pending<'a>,
    sink: S,
    remaining: usize,
    unchanged: bool,
    failed: bool,
}

// Keep the bounded pending record inline; boxing would require an allocator.
#[allow(clippy::large_enum_variant)]
pub enum Received<'a, T> {
    NotModified,
    Image(Pending<'a>, T),
}

impl<'a, S: ImageSink> Ingestion<'a, S> {
    pub fn push(&mut self, data: &[u8]) -> Result<(), Error> {
        if self.failed || data.len() > self.remaining {
            self.failed = true;
            return Err(Error::Length);
        }
        if !data.is_empty() {
            if let Err(error) = self.sink.push(data) {
                self.failed = true;
                return Err(error);
            }
            self.remaining -= data.len();
        }
        Ok(())
    }

    /// Only call at clean message end. Drop on TLS/transport failure.
    pub fn finish(self) -> Result<Received<'a, S::Output>, Error> {
        if self.failed || self.remaining != 0 {
            return Err(Error::Length);
        }
        if self.unchanged {
            return Ok(Received::NotModified);
        }
        Ok(Received::Image(self.pending, self.sink.finish()?))
    }
}

/// No validator becomes eligible until the fully decoded frame is supplied.
/// A staged decoder must drop this on any decoding or radio teardown failure.
#[must_use]
pub struct Pending<'a> {
    poll: Poll<'a>,
    candidate: Record,
}

impl<'a> Pending<'a> {
    pub fn complete<'b>(mut self, frame: &'b [u8; FRAME]) -> Option<Refresh<'a, 'b>> {
        let digest = Sha256::digest(frame);
        self.candidate[36..68].copy_from_slice(&digest);
        let checksum = Sha256::digest(&self.candidate[..END]);
        self.candidate[END..].copy_from_slice(&checksum);
        if self.poll.known && self.poll.record[36..68] == digest[..] {
            *self.poll.record = self.candidate;
            return None;
        }
        Some(Refresh {
            record: self.poll.record,
            candidate: self.candidate,
            frame,
        })
    }
}

pub struct Body<'a, 'b>(Ingestion<'a, RawSink<'b>>);

impl<'a, 'b> Body<'a, 'b> {
    pub fn push(&mut self, data: &[u8]) -> Result<(), Error> {
        self.0.push(data)
    }

    pub fn finish(self) -> Result<Option<Refresh<'a, 'b>>, Error> {
        match self.0.finish()? {
            Received::NotModified => Ok(None),
            Received::Image(pending, frame) => Ok(pending.complete(frame)),
        }
    }
}

#[must_use]
pub struct Refresh<'a, 'b> {
    record: &'a mut Record,
    candidate: Record,
    frame: &'b [u8; FRAME],
}

impl Refresh<'_, '_> {
    /// After radio shutdown, persist invalidation before invoking the BSP.
    /// The operation must return Ok only after verified shutdown. On error
    /// retain the BSP owner and fault report for explicit containment.
    pub fn run<E>(
        self,
        mut persist: impl FnMut(&Record) -> Result<(), E>,
        operation: impl FnOnce(&[u8; FRAME]) -> Result<(), E>,
    ) -> Result<(), E> {
        self.record.fill(0);
        persist(self.record)?;
        operation(self.frame)?;
        persist(&self.candidate)?;
        *self.record = self.candidate;
        Ok(())
    }
}

pub const fn empty_record() -> Record {
    [0; END + 32]
}
