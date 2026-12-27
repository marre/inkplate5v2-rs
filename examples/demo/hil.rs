// SPDX-License-Identifier: Apache-2.0
//! Private opt-in diagnostic session; no board or UART ownership.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Case {
    Normal,
    Invert,
    Fixture,
}

impl Case {
    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "logic-normal",
            Self::Invert => "logic-invert",
            Self::Fixture => "pgood-fixture",
        }
    }

    pub fn command(self) -> &'static [u8] {
        match self {
            Self::Normal => b"ARM LOGIC NORMAL",
            Self::Invert => b"ARM LOGIC INVERT",
            Self::Fixture => b"ARM PGOOD FIXTURE",
        }
    }
}

fn lower_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Identity {
    pub source: &'static str,
    pub lock: &'static str,
    pub build: &'static str,
}

impl Identity {
    pub fn from_values(
        source: &'static str,
        lock: &'static str,
        build: &'static str,
    ) -> Option<Self> {
        (lower_hex(source, 40) && lower_hex(lock, 64) && lower_hex(build, 32)).then_some(Self {
            source,
            lock,
            build,
        })
    }

    pub fn from_env() -> Option<Self> {
        Self::from_values(
            option_env!("INKPLATE_HIL_SOURCE")?,
            option_env!("INKPLATE_HIL_LOCK")?,
            option_env!("INKPLATE_HIL_BUILD")?,
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Challenge {
    pub case: Case,
    nonce: [u8; 32],
}

impl Challenge {
    pub fn nonce(&self) -> &str {
        // Constructed only from validated lowercase ASCII hexadecimal text.
        core::str::from_utf8(&self.nonce).unwrap_or("")
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum Outcome {
    Ready(Challenge),
    Run(Challenge),
    Reject,
}

#[derive(Default)]
pub struct Session {
    pending: Option<(Challenge, u64)>,
}

impl Session {
    pub fn invalidate(&mut self) {
        self.pending = None;
    }

    /// Consumes any previous challenge even if the request is malformed.
    /// The caller must pass false for missing build identity or non-Idle.
    pub fn accept(&mut self, input: &[u8], ready: bool, now_ms: u64) -> Outcome {
        let previous = self.pending.take();
        if !ready {
            return Outcome::Reject;
        }
        let Ok(line) = core::str::from_utf8(input) else {
            return Outcome::Reject;
        };
        let mut words = line.split(' ');
        if words.next() != Some("HIL") {
            return Outcome::Reject;
        }
        let action = words.next();
        let case = match words.next() {
            Some("logic-normal") => Case::Normal,
            Some("logic-invert") => Case::Invert,
            Some("pgood-fixture") => Case::Fixture,
            _ => return Outcome::Reject,
        };
        let Some(nonce) = words.next() else {
            return Outcome::Reject;
        };
        if !lower_hex(nonce, 32) || words.next().is_some() {
            return Outcome::Reject;
        }
        let Ok(nonce) = nonce.as_bytes().try_into() else {
            return Outcome::Reject;
        };
        let challenge = Challenge { case, nonce };
        let current = previous.is_some_and(|(prior, started)| {
            prior == challenge
                && now_ms
                    .checked_sub(started)
                    .is_some_and(|elapsed| elapsed < 2_000)
        });
        match action {
            Some("IDENT") => {
                self.pending = Some((challenge, now_ms));
                Outcome::Ready(challenge)
            }
            Some("RUN") if current => Outcome::Run(challenge),
            _ => Outcome::Reject,
        }
    }
}

#[test]
fn fixture_requires_its_own_challenge() {
    let mut session = Session::default();
    let ident = b"HIL IDENT pgood-fixture 0123456789abcdef0123456789abcdef";
    let run = b"HIL RUN pgood-fixture 0123456789abcdef0123456789abcdef";
    assert_eq!(session.accept(run, true, 0), Outcome::Reject);
    assert!(matches!(session.accept(ident, true, 1), Outcome::Ready(_)));
    let Outcome::Run(challenge) = session.accept(run, true, 2) else {
        panic!("missing fixture challenge");
    };
    assert_eq!(challenge.case.command(), b"ARM PGOOD FIXTURE");
    assert_eq!(session.accept(run, true, 3), Outcome::Reject);
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENT: &[u8] = b"HIL IDENT logic-normal 0123456789abcdef0123456789abcdef";
    const RUN: &[u8] = b"HIL RUN logic-normal 0123456789abcdef0123456789abcdef";

    #[test]
    fn exact_case_nonce_and_single_use() {
        let mut session = Session::default();
        assert_eq!(session.accept(RUN, true, 1), Outcome::Reject);
        let Outcome::Ready(challenge) = session.accept(IDENT, true, 0) else {
            panic!("valid identity request was rejected");
        };
        assert_eq!(challenge.case.command(), b"ARM LOGIC NORMAL");
        assert_eq!(challenge.case.name(), "logic-normal");
        assert_eq!(challenge.nonce(), "0123456789abcdef0123456789abcdef");
        assert_eq!(session.accept(RUN, true, 1), Outcome::Run(challenge));
        assert_eq!(session.accept(RUN, true, 1), Outcome::Reject);
    }

    #[test]
    fn failure_invalidates_challenge() {
        for invalid in [
            b"HIL RUN logic-invert 0123456789abcdef0123456789abcdef".as_slice(),
            b"HIL RUN logic-normal 1123456789abcdef0123456789abcdef",
            b"HIL RUN logic-normal 0123456789abcdef0123456789abcdef ",
            b"HIL RUN refresh 0123456789abcdef0123456789abcdef",
            b"HIL RUN logic-normal \xff",
        ] {
            let mut session = Session::default();
            assert!(matches!(session.accept(IDENT, true, 0), Outcome::Ready(_)));
            assert_eq!(session.accept(invalid, true, 1), Outcome::Reject);
            assert_eq!(session.accept(RUN, true, 1), Outcome::Reject);
        }
        let mut session = Session::default();
        assert_eq!(session.accept(IDENT, false, 0), Outcome::Reject);
        assert!(matches!(session.accept(IDENT, true, 0), Outcome::Ready(_)));
        assert_eq!(session.accept(RUN, false, 1), Outcome::Reject);
        assert_eq!(session.accept(RUN, true, 1), Outcome::Reject);
        assert!(matches!(session.accept(IDENT, true, 0), Outcome::Ready(_)));
        session.invalidate();
        assert_eq!(session.accept(RUN, true, 1), Outcome::Reject);
        assert_eq!(Session::default().accept(RUN, true, 1), Outcome::Reject);
    }

    #[test]
    fn expired_or_regressed_clock_consumes_challenge() {
        let mut session = Session::default();
        for rejected in [99, 2_100, u64::MAX] {
            assert!(matches!(
                session.accept(IDENT, true, 100),
                Outcome::Ready(_)
            ));
            assert_eq!(session.accept(RUN, true, rejected), Outcome::Reject);
            assert_eq!(session.accept(RUN, true, 101), Outcome::Reject);
        }
        assert!(matches!(
            session.accept(IDENT, true, 100),
            Outcome::Ready(_)
        ));
        assert!(matches!(session.accept(RUN, true, 2_099), Outcome::Run(_)));
    }

    #[test]
    fn identity_fields_must_have_exact_lowercase_hex_shape() {
        const SOURCE: &str = "0123456789abcdef0123456789abcdef01234567";
        const LOCK: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        const BUILD: &str = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            Identity::from_values(SOURCE, LOCK, BUILD),
            Some(Identity {
                source: SOURCE,
                lock: LOCK,
                build: BUILD,
            })
        );
        assert_eq!(Identity::from_values("", LOCK, BUILD), None);
        assert_eq!(Identity::from_values(SOURCE, "", BUILD), None);
        assert_eq!(Identity::from_values(SOURCE, LOCK, "invalid"), None);
        // No environment assumptions in host tests.
        let _ = Identity::from_env();
    }
}
