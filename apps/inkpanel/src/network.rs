// SPDX-License-Identifier: Apache-2.0
//! One bounded, single-core network phase. All socket and driver owners
//! are confined to this module and gone before the caller can refresh.
extern crate alloc;
use crate::{
    FRAME, Poll, Record, Refresh,
    config::{Url, identity},
    http::{Outcome, Response, request},
};
use alloc::sync::Arc;
use core::time::Duration as StdDuration;
use embassy_futures::select::{Either, select};
use embassy_net::{
    Config as NetConfig, IpAddress, Stack, StackResources,
    dns::DnsQueryType,
    tcp::TcpSocket,
    udp::{PacketMetadata, UdpSocket},
};
use embassy_time::{Duration, Instant, with_timeout};
use esp_hal::{peripherals::WIFI, rng::Trng};
use esp_radio::wifi::{
    AuthenticationMethodConfig as Auth, Config, ControllerConfig, Interface, WifiController,
    sta::StationConfig,
};
use inkplate_config_storage::{Settings, WifiSecurity};
use rustls::{
    ClientConfig, RootCertStore,
    client::UnbufferedClientConnection,
    pki_types::{ServerName, UnixTime},
    time_provider::TimeProvider,
    unbuffered::ConnectionState,
};

#[derive(Debug, Clone, Copy)]
pub enum Failure {
    Wifi,
    Time,
    Dns,
    Tcp,
    Tls,
    Protocol,
    Timeout,
    Radio,
}

/// Caller supplies 40 KiB of dedicated PSRAM next to the frame.
pub const SCRATCH: usize = 40960;
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    epoch: u64,
    origin: Instant,
}
impl Clock {
    pub fn now(&self) -> u64 {
        self.epoch + self.origin.elapsed().as_secs()
    }
}
impl TimeProvider for Clock {
    fn current_time(&self) -> Option<UnixTime> {
        Some(UnixTime::since_unix_epoch(StdDuration::from_secs(
            self.now(),
        )))
    }
}

async fn resolve(stack: Stack<'_>, host: &str) -> Result<IpAddress, Failure> {
    let answer = with_timeout(
        Duration::from_secs(5),
        stack.dns_query(host, DnsQueryType::A),
    )
    .await
    .map_err(|_| Failure::Timeout)?
    .map_err(|_| Failure::Dns)?;
    answer.first().copied().ok_or(Failure::Dns)
}

async fn synchronize(stack: Stack<'_>) -> Result<Clock, Failure> {
    let ip = resolve(stack, "pool.ntp.org").await?;
    let mut rx = [0; 128];
    let mut tx = [0; 64];
    let mut rm = [PacketMetadata::EMPTY; 1];
    let mut tm = [PacketMetadata::EMPTY; 1];
    let mut socket = UdpSocket::new(stack, &mut rm, &mut rx, &mut tm, &mut tx);
    socket.bind(0).map_err(|_| Failure::Time)?;
    let mut query = [0; 48];
    query[0] = 0x23;
    Trng::try_new()
        .map_err(|_| Failure::Time)?
        .read(&mut query[40..]);
    socket
        .send_to(&query, (ip, 123))
        .await
        .map_err(|_| Failure::Time)?;
    let mut reply = [0; 128];
    let (n, from) = socket
        .recv_from(&mut reply)
        .await
        .map_err(|_| Failure::Time)?;
    if n < 48
        || from.endpoint.addr != ip
        || from.endpoint.port != 123
        || reply[0] >> 6 == 3
        || !matches!(reply[0] & 63, 0x1c | 0x24)
        || !(1..=15).contains(&reply[1])
        || query[40..] != reply[24..32]
    {
        return Err(Failure::Time);
    }
    let seconds = u32::from_be_bytes(reply[40..44].try_into().map_err(|_| Failure::Time)?);
    let epoch = u64::from(seconds.wrapping_sub(2208988800));
    if !(1767225600..4102444800).contains(&epoch) {
        return Err(Failure::Time);
    }
    Ok(Clock {
        epoch,
        origin: Instant::now(),
    })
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

async fn get<'a, 'b>(
    stack: Stack<'_>,
    clock: Clock,
    url: Url<'_>,
    poll: Poll<'a>,
    frame: &'b mut [u8; FRAME],
    scratch: &mut [u8; SCRATCH],
) -> Result<Outcome<'a, 'b>, Failure> {
    let ip = resolve(stack, url.host).await?;
    let (rx, rest) = scratch.split_at_mut(8192);
    let (tx, rest) = rest.split_at_mut(2048);
    let (incoming, rest) = rest.split_at_mut(20480);
    let (outgoing, head) = rest.split_at_mut(6144);
    let mut socket = TcpSocket::new(stack, rx, tx);
    socket.set_timeout(Some(Duration::from_secs(10)));
    with_timeout(Duration::from_secs(6), socket.connect((ip, url.port)))
        .await
        .map_err(|_| Failure::Timeout)?
        .map_err(|_| Failure::Tcp)?;
    let name = ServerName::try_from(url.host)
        .map_err(|_| Failure::Tls)?
        .to_owned();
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
    let mut response = Response::new(poll, frame, head.try_into().map_err(|_| Failure::Protocol)?);
    let mut sent = false;
    let mut buffered = 0;
    let mut queued = 0;
    let started = Instant::now();
    loop {
        if !sent && started.elapsed() > Duration::from_secs(15) {
            return Err(Failure::Timeout);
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
                    if let Some(redirect) = response
                        .push(record.payload)
                        .map_err(|_| Failure::Protocol)?
                    {
                        return Ok(redirect);
                    }
                }
            }
            ConnectionState::BlockedHandshake | ConnectionState::WriteTraffic(_) => read = true,
            ConnectionState::PeerClosed if sent => {
                return response.finish().map_err(|_| Failure::Protocol);
            }
            _ => return Err(Failure::Tls),
        }
        incoming.copy_within(discard..buffered, 0);
        buffered -= discard;
        if read {
            if buffered == incoming.len() {
                return Err(Failure::Tls);
            }
            let n = with_timeout(
                Duration::from_secs(10),
                socket.read(&mut incoming[buffered..]),
            )
            .await
            .map_err(|_| Failure::Timeout)?
            .map_err(|_| Failure::Tcp)?;
            if n == 0 {
                // A clean TCP FIN without close_notify is accepted only at
                // a complete HTTP length boundary with no partial TLS record.
                if !sent || buffered != 0 {
                    return Err(Failure::Tls);
                }
                return response.finish().map_err(|_| Failure::Protocol);
            }
            buffered += n;
        }
    }
}

async fn fetch<'a, 'b>(
    stack: Stack<'_>,
    settings: &Settings,
    record: &'a mut Record,
    frame: &'b mut [u8; FRAME],
    scratch: &mut [u8; SCRATCH],
    time: &mut Option<Clock>,
) -> Result<Option<Refresh<'a, 'b>>, Failure> {
    with_timeout(Duration::from_secs(10), stack.wait_config_up())
        .await
        .map_err(|_| Failure::Timeout)?;
    let clock = with_timeout(Duration::from_secs(10), synchronize(stack))
        .await
        .map_err(|_| Failure::Timeout)??;
    *time = Some(clock);
    let poll = Poll::new(record, &identity(settings));
    let url = Url::parse(&settings.origin).map_err(|_| Failure::Protocol)?;
    match get(stack, clock, url, poll, frame, scratch).await? {
        Outcome::Image(image) => Ok(image),
        Outcome::Redirect(target, poll, frame) => {
            let next = Url::parse(&target).map_err(|_| Failure::Protocol)?;
            match get(stack, clock, next, poll, frame, scratch).await? {
                Outcome::Image(image) => Ok(image),
                _ => Err(Failure::Protocol),
            }
        }
    }
}

pub async fn download<'a, 'b>(
    wifi: WIFI<'_>,
    settings: &Settings,
    record: &'a mut Record,
    frame: &'b mut [u8; FRAME],
    scratch: &mut [u8; SCRATCH],
    time: &mut Option<Clock>,
) -> Result<Option<Refresh<'a, 'b>>, Failure> {
    let phase = async {
        let auth = match settings.security {
            WifiSecurity::Wpa3 => return Err(Failure::Wifi),
            WifiSecurity::Auto if settings.password.is_empty() => Auth::Open,
            _ => Auth::Wpa2Personal(
                settings
                    .password
                    .as_str()
                    .try_into()
                    .map_err(|_| Failure::Wifi)?,
            ),
        };
        let station = StationConfig::default()
            .with_ssid(
                settings
                    .ssid
                    .as_str()
                    .try_into()
                    .map_err(|_| Failure::Wifi)?,
            )
            .with_authentication(auth);
        let mut controller = WifiController::new(
            wifi,
            ControllerConfig::default()
                .with_static_rx_buf_num(6)
                .with_dynamic_rx_buf_num(8)
                .with_dynamic_tx_buf_num(4)
                .with_rx_queue_size(6)
                .with_tx_queue_size(4)
                .with_initial_config(Config::Station(station)),
        )
        .map_err(|_| Failure::Wifi)?;
        let interface = Interface::try_station().ok_or(Failure::Wifi)?;
        let mut resources = StackResources::<4>::new();
        let rng = Trng::try_new().map_err(|_| Failure::Wifi)?;
        let seed = (u64::from(rng.random()) << 32) | u64::from(rng.random());
        drop(rng);
        let (stack, mut runner) = embassy_net::new(
            interface,
            NetConfig::dhcpv4(Default::default()),
            &mut resources,
            seed,
        );
        with_timeout(Duration::from_secs(15), controller.connect_async())
            .await
            .map_err(|_| Failure::Timeout)?
            .map_err(|_| Failure::Wifi)?;
        match select(
            fetch(stack, settings, record, frame, scratch, time),
            runner.run(),
        )
        .await
        {
            Either::First(result) => result,
            Either::Second(never) => never,
        }
    };
    let result = with_timeout(Duration::from_secs(75), phase).await;
    // The last esp-radio guard drops synchronously but only logs deinit
    // failures. Require the driver's explicit uninitialized result too.
    use esp_wifi_sys_esp32::include::{ESP_ERR_WIFI_NOT_INIT, esp_wifi_get_mode};
    let mut mode = 0;
    // SAFETY: all Wi-Fi owners above have dropped. No other radio tasks
    // are started by this single-core app. The output is aligned and live.
    if unsafe { esp_wifi_get_mode(&mut mode) } != ESP_ERR_WIFI_NOT_INIT as i32 {
        return Err(Failure::Radio);
    }
    result.map_err(|_| Failure::Timeout)?
}
