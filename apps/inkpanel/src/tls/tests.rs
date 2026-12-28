// SPDX-License-Identifier: Apache-2.0
extern crate std;
use super::*;
use crate::{Record, empty_record};
use rustls::{
    ServerConfig, ServerConnection,
    pki_types::{CertificateDer, PrivateKeyDer, UnixTime},
};
use std::{
    boxed::Box,
    fs,
    io::{Read, Write},
    process::Command,
    vec,
    vec::Vec,
};

#[derive(Debug)]
struct Now;
impl TimeProvider for Now {
    fn current_time(&self) -> Option<UnixTime> {
        Some(UnixTime::now())
    }
}

struct Fixture {
    server: Arc<ServerConfig>,
    roots: RootCertStore,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let generate = |args: &[&str]| {
            let result = Command::new("openssl")
                .current_dir(dir.path())
                .args(args)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                std::string::String::from_utf8_lossy(&result.stderr)
            );
        };
        generate(&[
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-nodes",
            "-subj",
            "/CN=Inkpanel test CA",
            "-addext",
            "basicConstraints=critical,CA:TRUE",
            "-keyout",
            "ca.key",
            "-out",
            "ca.pem",
        ]);
        generate(&[
            "req",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-nodes",
            "-subj",
            "/CN=display.test",
            "-keyout",
            "leaf.key",
            "-out",
            "leaf.req",
        ]);
        fs::write(
            dir.path().join("ext"),
            "subjectAltName=DNS:display.test\nbasicConstraints=CA:FALSE\n",
        )
        .unwrap();
        generate(&[
            "x509",
            "-req",
            "-in",
            "leaf.req",
            "-CA",
            "ca.pem",
            "-CAkey",
            "ca.key",
            "-CAcreateserial",
            "-extfile",
            "ext",
            "-outform",
            "DER",
            "-out",
            "leaf.der",
        ]);
        generate(&["x509", "-in", "ca.pem", "-outform", "DER", "-out", "ca.der"]);
        generate(&[
            "pkcs8", "-topk8", "-nocrypt", "-in", "leaf.key", "-outform", "DER", "-out", "key.der",
        ]);
        let read = |file: &str| fs::read(dir.path().join(file)).unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from(read("ca.der"))).unwrap();
        let server = ServerConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(read("leaf.der"))],
                PrivateKeyDer::try_from(read("key.der")).unwrap(),
            )
            .unwrap();
        Self {
            server: Arc::new(server),
            roots,
        }
    }
}

/// Fragment the encrypted stream, including the handshake, without sockets.
pub(crate) struct Peer<'a> {
    server: ServerConnection,
    request: &'a mut Vec<u8>,
    wire: Vec<u8>,
    size: usize,
}
impl Peer<'_> {
    pub(super) async fn write(&mut self, mut bytes: &[u8]) -> Result<usize, Failure> {
        let n = self.server.read_tls(&mut bytes).unwrap();
        let state = self.server.process_new_packets().unwrap();
        if state.plaintext_bytes_to_read() > 0 {
            let mut plain = [0; 512];
            let got = self.server.reader().read(&mut plain).unwrap();
            self.request.extend_from_slice(&plain[..got]);
            self.server.set_buffer_limit(None);
            self.server
                .writer()
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 460800\r\nETag: \"test\"\r\n\r\n")
                .unwrap();
            self.server
                .writer()
                .write_all(&vec![0xab; self.size])
                .unwrap();
            self.server.send_close_notify();
        }
        Ok(n)
    }
    pub(super) async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Failure> {
        if self.size == 0 {
            return Err(Failure::Timeout);
        }
        if self.wire.is_empty() && self.server.wants_write() {
            self.server.write_tls(&mut self.wire).unwrap();
        }
        let n = buf.len().min(self.wire.len()).min(1307);
        buf[..n].copy_from_slice(&self.wire[..n]);
        self.wire.drain(..n);
        Ok(n)
    }
}

#[test]
fn authenticated_native_get_and_failure_paths() {
    let fixture = Fixture::new();
    let mut image: Box<[u8; FRAME]> = vec![0; FRAME].into_boxed_slice().try_into().unwrap();
    let mut scratch = vec![0; 30720];
    for (url, trusted, size) in [
        ("https://wrong.test/img", true, FRAME),
        ("https://display.test/img", false, FRAME),
        ("https://display.test/img", true, 0),
        ("https://display.test/img", true, FRAME - 1),
        ("https://display.test/img", true, FRAME + 1),
        ("https://display.test/img", true, FRAME),
    ] {
        let mut state: Record = empty_record();
        let mut received = Vec::new();
        let socket = TcpSocket::Local(Box::new(Peer {
            server: ServerConnection::new(fixture.server.clone()).unwrap(),
            request: &mut received,
            wire: Vec::new(),
            size,
        }));
        let roots = if trusted {
            fixture.roots.clone()
        } else {
            RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
        };
        let result = embassy_futures::block_on(exchange(
            socket,
            Now,
            Url::parse(url).unwrap(),
            Poll::new(&mut state, url.as_bytes()),
            &mut image,
            &mut scratch,
            roots,
        ));
        if !trusted || url.contains("wrong") {
            assert!(matches!(result, Err(Failure::Tls)));
            assert!(received.is_empty());
        } else if size == 0 {
            assert!(matches!(result, Err(Failure::Timeout)));
        } else if size != FRAME {
            assert!(matches!(result, Err(Failure::Protocol)));
        } else {
            let Ok(Outcome::Image(Some(change))) = result else {
                panic!("expected full image")
            };
            assert_eq!(received,b"GET /img HTTP/1.1\r\nHost: display.test\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n");
            change
                .run(
                    |_| Ok::<_, ()>(()),
                    |f| {
                        assert!(f.iter().all(|v| *v == 0xab));
                        Ok(())
                    },
                )
                .unwrap();
            assert_eq!(
                Poll::new(&mut state, url.as_bytes()).if_none_match(),
                Some(&b"\"test\""[..])
            );
            continue;
        }
        assert_eq!(state, empty_record());
    }
}

pub(crate) enum TcpSocket<'a> {
    Local(Box<Peer<'a>>),
    Remote(std::net::TcpStream),
}

impl TcpSocket<'_> {
    pub(super) async fn write(&mut self, bytes: &[u8]) -> Result<usize, Failure> {
        match self {
            Self::Local(peer) => peer.write(bytes).await,
            Self::Remote(socket) => socket.write(bytes).map_err(|_| Failure::Tcp),
        }
    }

    pub(super) async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Failure> {
        match self {
            Self::Local(peer) => peer.read(buf).await,
            Self::Remote(socket) => socket.read(buf).map_err(|_| Failure::Tcp),
        }
    }
}

#[test]
#[ignore = "opt-in HTTPS interoperability check against a stable direct URL with ETag"]
fn live_conditional_get() {
    use std::{net::TcpStream, time::Duration};
    let source = std::env::var("INKPANEL_TEST_URL").unwrap();
    let mut image: Box<[u8; FRAME]> = vec![0; FRAME].into_boxed_slice().try_into().unwrap();
    let mut scratch = vec![0; 30720];
    let mut state = empty_record();
    for initial in [true, false] {
        let url = Url::parse(&source).unwrap();
        let tcp = TcpStream::connect((url.host, url.port)).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        tcp.set_write_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let poll = Poll::new(&mut state, source.as_bytes());
        assert_eq!(poll.if_none_match().is_none(), initial);
        let result = embassy_futures::block_on(exchange(
            TcpSocket::Remote(tcp),
            Now,
            url,
            poll,
            &mut image,
            &mut scratch,
            RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
        ))
        .unwrap();
        match result {
            Outcome::Image(Some(change)) if initial => {
                change.run(|_| Ok::<_, ()>(()), |_| Ok(())).unwrap()
            }
            Outcome::Image(None) if !initial => (),
            _ => panic!("expected a direct image followed by no change"),
        }
    }
}
