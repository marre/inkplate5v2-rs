// SPDX-License-Identifier: Apache-2.0
#![no_std]

use sha2::{Digest, Sha256};

pub mod config;
pub mod http;
#[cfg(target_arch = "xtensa")]
pub mod network;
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

    /// Parsed fields after HTTP syntax validation and OWS removal.
    /// Require Content-Length on 200. No transfer coding.
    pub fn response<'b>(
        self,
        status: u16,
        fields: &[(&str, &[u8])],
        frame: &'b mut [u8; FRAME],
    ) -> Result<Body<'a, 'b>, Error> {
        let mut tag = None;
        let mut length = None;
        let mut encoded = false;
        for &(name, value) in fields {
            if name.eq_ignore_ascii_case("etag") {
                if !valid_tag(value) || tag.replace(value).is_some() {
                    return Err(Error::Header);
                }
            } else if name.eq_ignore_ascii_case("content-length") {
                if length.replace(value).is_some()
                    || value
                        .iter()
                        .skip_while(|&&b| b == b'0')
                        .copied()
                        .ne(b"460800".iter().copied())
                {
                    return Err(Error::Length);
                }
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
        Ok(Body {
            poll: self,
            frame,
            candidate,
            hash: Sha256::new(),
            count: 0,
            unchanged: status == 304,
            failed: false,
        })
    }
}

pub struct Body<'a, 'b> {
    poll: Poll<'a>,
    frame: &'b mut [u8; FRAME],
    candidate: Record,
    hash: Sha256,
    count: usize,
    unchanged: bool,
    failed: bool,
}

impl<'a, 'b> Body<'a, 'b> {
    pub fn push(&mut self, data: &[u8]) -> Result<(), Error> {
        if self.failed || data.len() > FRAME - self.count || (self.unchanged && !data.is_empty()) {
            self.failed = true;
            return Err(Error::Length);
        }
        let end = self.count + data.len();
        self.frame[self.count..end].copy_from_slice(data);
        self.hash.update(data);
        self.count = end;
        Ok(())
    }

    /// Only call at clean message end. Drop on TLS, timeout or transport failure.
    pub fn finish(mut self) -> Result<Option<Refresh<'a, 'b>>, Error> {
        if self.failed || (!self.unchanged && self.count != FRAME) {
            return Err(Error::Length);
        }
        if self.unchanged {
            return Ok(None);
        }
        let digest = self.hash.finalize();
        self.candidate[36..68].copy_from_slice(&digest);
        let checksum = Sha256::digest(&self.candidate[..END]);
        self.candidate[END..].copy_from_slice(&checksum);
        if self.poll.known && self.poll.record[36..68] == digest[..] {
            *self.poll.record = self.candidate;
            return Ok(None);
        }
        Ok(Some(Refresh {
            record: self.poll.record,
            candidate: self.candidate,
            frame: self.frame,
        }))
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
