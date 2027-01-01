// SPDX-License-Identifier: Apache-2.0
//! TLS 1.3 exchange shared with the host's in-memory TLS fixture.
extern crate alloc;
#[cfg(test)]
use crate::{FRAME, RawSink, http::Outcome};
use crate::{
    ImageSink, Poll, Received,
    config::Url,
    http::{Redirect, Transport, request},
};
use alloc::sync::Arc;
#[cfg(target_arch = "xtensa")]
use embassy_net::tcp::TcpSocket;
#[cfg(target_arch = "xtensa")]
use embassy_time::{Duration, Instant, with_timeout};
use rustls::{
    ClientConfig, RootCertStore, client::UnbufferedClientConnection, pki_types::ServerName,
    time_provider::TimeProvider, unbuffered::ConnectionState,
};
#[cfg(test)]
use tests::TcpSocket;
#[cfg_attr(test, allow(dead_code))]
#[derive(Debug, Clone, Copy)]
pub enum Failure {
    Wifi,
    #[cfg(target_arch = "xtensa")]
    Association(esp_radio::wifi::DisconnectReason),
    Entropy,
    Time,
    Dns,
    Tcp,
    Tls,
    Protocol,
    Timeout,
    AssociationTimeout,
    DhcpTimeout,
    TimeSyncTimeout,
    DnsTimeout,
    TcpTimeout,
    HandshakeTimeout,
    ReadTimeout,
    Radio,
}

async fn send(socket: &mut TcpSocket<'_>, mut bytes: &[u8]) -> Result<(), Failure> {
    while !bytes.is_empty() {
        let n = socket.write(bytes).await.map_err(|_| Failure::Tcp)?;
        if n == 0 {
            return Err(Failure::Tcp);
        }
        bytes = &bytes[n..];
    }
    Ok(())
}

// Preserve inline, caller-owned state instead of introducing heap indirection.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Transfer<'a, S: ImageSink> {
    Received(Received<'a, S::Output>),
    Redirect(Redirect<'a, S>),
}

pub(crate) async fn exchange_sink<'a, S: ImageSink>(
    mut socket: TcpSocket<'_>,
    clock: impl TimeProvider + 'static,
    url: Url<'_>,
    poll: Poll<'a>,
    sink: S,
    scratch: &mut [u8],
    #[cfg(test)] roots: RootCertStore,
) -> Result<Transfer<'a, S>, Failure> {
    let (incoming, rest) = scratch.split_at_mut(20480);
    let (outgoing, head) = rest.split_at_mut(6144);
    let name = ServerName::try_from(url.host)
        .map_err(|_| Failure::Tls)?
        .to_owned();
    #[cfg(target_arch = "xtensa")]
    let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = ClientConfig::builder_with_details(
        Arc::new(rustls_rustcrypto::provider()),
        Arc::new(clock),
    )
    .with_protocol_versions(&[&rustls::version::TLS13])
    .map_err(|_| Failure::Tls)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    let mut tls =
        UnbufferedClientConnection::new(Arc::new(config), name).map_err(|_| Failure::Tls)?;
    let message = request(&url, &poll).map_err(|_| Failure::Protocol)?;
    let mut response = Transport::new(poll, sink, head.try_into().map_err(|_| Failure::Protocol)?);
    let mut sent = false;
    let mut buffered = 0;
    let mut queued = 0;
    #[cfg(target_arch = "xtensa")]
    let started = Instant::now();
    loop {
        #[cfg(target_arch = "xtensa")]
        if !sent && started.elapsed() > Duration::from_secs(15) {
            return Err(Failure::HandshakeTimeout);
        }
        let status = tls.process_tls_records(&mut incoming[..buffered]);
        let mut discard = status.discard;
        let mut read = false;
        match status.state.map_err(|_| Failure::Tls)? {
            ConnectionState::EncodeTlsData(mut writer) => {
                queued += writer
                    .encode(&mut outgoing[queued..])
                    .map_err(|_| Failure::Tls)?;
            }
            ConnectionState::TransmitTlsData(writer) => {
                send(&mut socket, &outgoing[..queued]).await?;
                writer.done();
                queued = 0;
            }
            ConnectionState::WriteTraffic(mut writer) if !sent => {
                let len = writer
                    .encrypt(&message, outgoing)
                    .map_err(|_| Failure::Tls)?;
                send(&mut socket, &outgoing[..len]).await?;
                sent = true;
            }
            ConnectionState::ReadTraffic(mut reader) if sent => {
                while let Some(record) = reader.next_record() {
                    let record = record.map_err(|_| Failure::Tls)?;
                    discard += record.discard;
                    for part in record.payload.chunks(S::PUSH_LIMIT.max(1)) {
                        if let Some(redirect) =
                            response.push(part).map_err(|_| Failure::Protocol)?
                        {
                            return Ok(Transfer::Redirect(redirect));
                        }
                        if S::PUSH_LIMIT < 16_384 {
                            embassy_futures::yield_now().await;
                        }
                    }
                }
            }
            ConnectionState::BlockedHandshake | ConnectionState::WriteTraffic(_) => read = true,
            ConnectionState::PeerClosed if sent => {
                return response
                    .finish()
                    .map(Transfer::Received)
                    .map_err(|_| Failure::Protocol);
            }
            _ => return Err(Failure::Tls),
        }
        incoming.copy_within(discard..buffered, 0);
        buffered -= discard;
        if read {
            if buffered == incoming.len() {
                return Err(Failure::Tls);
            }
            #[cfg(test)]
            let n = socket.read(&mut incoming[buffered..]).await?;
            #[cfg(target_arch = "xtensa")]
            let n = with_timeout(
                Duration::from_secs(10),
                socket.read(&mut incoming[buffered..]),
            )
            .await
            .map_err(|_| Failure::ReadTimeout)?
            .map_err(|_| Failure::Tcp)?;
            if n == 0 {
                // A clean TCP FIN without close_notify is accepted only at
                // a complete HTTP length boundary with no partial TLS record.
                if !sent || buffered != 0 {
                    return Err(Failure::Tls);
                }
                return response
                    .finish()
                    .map(Transfer::Received)
                    .map_err(|_| Failure::Protocol);
            }
            buffered += n;
        }
    }
}

/// Keep the existing raw TLS fixtures on the same generic exchange path.
#[cfg(test)]
pub(crate) async fn exchange<'a, 'b>(
    socket: TcpSocket<'_>,
    clock: impl TimeProvider + 'static,
    url: Url<'_>,
    poll: Poll<'a>,
    frame: &'b mut [u8; FRAME],
    scratch: &mut [u8],
    roots: RootCertStore,
) -> Result<Outcome<'a, 'b>, Failure> {
    match exchange_sink(
        socket,
        clock,
        url,
        poll,
        RawSink::new(frame),
        scratch,
        roots,
    )
    .await?
    {
        Transfer::Received(Received::NotModified) => Ok(Outcome::Image(None)),
        Transfer::Received(Received::Image(pending, frame)) => {
            Ok(Outcome::Image(pending.complete(frame)))
        }
        Transfer::Redirect((target, poll, sink)) => {
            Ok(Outcome::Redirect(target, poll, sink.into_frame()))
        }
    }
}

#[cfg(test)]
mod tests;
