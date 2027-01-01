// SPDX-License-Identifier: Apache-2.0
//! One bounded, single-core network phase. All socket and driver owners
//! are confined to this module and gone before the caller can refresh.

use crate::{
    FRAME, ImageSink, Poll, RawSink, Received, Record, Refresh,
    config::{Url, identity},
    tls::Transfer,
};

pub use crate::tls::Failure;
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
use rustls::{pki_types::UnixTime, time_provider::TimeProvider};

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
    .map_err(|_| Failure::DnsTimeout)?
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

async fn get<'a, S: ImageSink>(
    stack: Stack<'_>,
    clock: Clock,
    url: Url<'_>,
    poll: Poll<'a>,
    sink: S,
    scratch: &mut [u8; SCRATCH],
) -> Result<Transfer<'a, S>, Failure> {
    let ip = resolve(stack, url.host).await?;
    let (rx, rest) = scratch.split_at_mut(8192);
    let (tx, rest) = rest.split_at_mut(2048);

    let mut socket = TcpSocket::new(stack, rx, tx);
    socket.set_timeout(Some(Duration::from_secs(10)));
    with_timeout(Duration::from_secs(6), socket.connect((ip, url.port)))
        .await
        .map_err(|_| Failure::TcpTimeout)?
        .map_err(|_| Failure::Tcp)?;
    crate::tls::exchange_sink(socket, clock, url, poll, sink, rest).await
}

async fn fetch<'a, S: ImageSink>(
    stack: Stack<'_>,
    settings: &Settings,
    poll: Poll<'a>,
    sink: S,
    scratch: &mut [u8; SCRATCH],
    time: &mut Option<Clock>,
) -> Result<Received<'a, S::Output>, Failure> {
    // smoltcp retries DHCP discovery after 10 s. Allow a second discover
    // and time for its request/ack within the overall 75 s budget.
    with_timeout(Duration::from_secs(20), stack.wait_config_up())
        .await
        .map_err(|_| Failure::DhcpTimeout)?;
    let clock = with_timeout(Duration::from_secs(10), synchronize(stack))
        .await
        .map_err(|_| Failure::TimeSyncTimeout)??;
    *time = Some(clock);
    let url = Url::parse(&settings.origin).map_err(|_| Failure::Protocol)?;
    match get(stack, clock, url, poll, sink, scratch).await? {
        Transfer::Received(image) => Ok(image),
        Transfer::Redirect((target, poll, sink)) => {
            let next = Url::parse(&target).map_err(|_| Failure::Protocol)?;
            match get(stack, clock, next, poll, sink, scratch).await? {
                Transfer::Received(image) => Ok(image),
                _ => Err(Failure::Protocol),
            }
        }
    }
}

/// Transfer complete validated or staged data only after verified radio teardown.
/// The caller constructs Poll with the complete format/rendering identity.
pub async fn download_with_sink<'a, S: ImageSink>(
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
        let rng = Trng::try_new().map_err(|_| Failure::Entropy)?;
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
            .map_err(|_| Failure::AssociationTimeout)?
            .map_err(|error| match error {
                esp_radio::wifi::ConnectionError::Failed(info) => Failure::Association(info.reason),
                _ => Failure::Wifi,
            })?;
        match select(
            fetch(stack, settings, poll, sink, scratch, time),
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

/// Preserve the existing raw download interface and delay even same-frame
/// validator updates until radio teardown has succeeded.
pub async fn download<'a, 'b>(
    wifi: WIFI<'_>,
    settings: &Settings,
    record: &'a mut Record,
    frame: &'b mut [u8; FRAME],
    scratch: &mut [u8; SCRATCH],
    time: &mut Option<Clock>,
) -> Result<Option<Refresh<'a, 'b>>, Failure> {
    let poll = Poll::new(record, &identity(settings));
    match download_with_sink(wifi, settings, poll, RawSink::new(frame), scratch, time).await? {
        Received::NotModified => Ok(None),
        Received::Image(pending, frame) => Ok(pending.complete(frame)),
    }
}
