# Inkpanel

Inkpanel lives in its own Cargo workspace under apps/inkpanel so it can consume
the local BSP and configuration journal without adding application dependencies
to either library. The firmware targets one PRO CPU on the classic ESP32. It remains experimental.
An [instrumented build](../../docs/evidence/inkpanel/powered.md) completed
one operator-confirmed full refresh on hardware.

## Polling contract

Use one GET with identity encoding over authenticated HTTPS. The caller must
bound DNS, connection, TLS and reads, validate hostname and chain, and pass
all parsed response fields including duplicates. This library accepts a
strict subset of HTTP with a decimal Content-Length of 460800 for 200 and no
transfer coding. Reject malformed syntax upstream. Allow one absolute HTTPS
redirect. Validate the destination independently and discard both validators
across the redirect. A conditional 304 or equal SHA-256 means unchanged.
Neither confirms today's publication.

Feed body fragments into one caller-owned 1280 × 720 frame in PSRAM, top row
first, left pixel in the high nibble, black 0 through white 15. The BSP maps
adjacent levels to eight shades. Drop the body on any network error. Check
for excess bytes before finish. After finish, stop the radio before refresh.
Keep the frame exclusively borrowed until the blocking BSP operation ends.

Pass an empty record on cold boot and canonical configuration bytes including
the exact source URL on every poll. Use retained state only on trusted timer
wake. Persist the record after successful no-change too. The checksum detects
accidental corruption only. Refresh requires a synchronous verified RTC write
before panel activity. Return success from the display callback only after
verified shutdown. A display error requires latched containment, never a
network retry. Power loss may leave a partial image. Reset and invalid RTC
data cannot establish electrical safety. Always perform BSP preflight.
No ordinary poll requires a flash write.

Default wake is 06:00 Stockholm using current EU transition rules projected
over 2000–2099. Skip forward to 03:00 for missing minutes and use the first
occurrence of repeated minutes. With invalid time retry clock acquisition in
one hour. Periodic mode accepts 1–1440 minutes. Count consecutive network
failures saturating at four, retry after 5, 15 and 60 minutes, then use
normal scheduling with a one-hour minimum. Clear the count on success.

### Several updates per day

Choose **Multiple times · Europe/Stockholm** in Web Serial. Enter one to
twelve distinct 24-hour times separated by commas. The page sorts them
before saving. For hourly updates at five past from 05 through 10 and
15 through 20, use

```text
05:05,06:05,07:05,08:05,09:05,10:05,15:05,16:05,17:05,18:05,19:05,20:05
```

Select **Enable scheduled updates**, save and verify, then disconnect.
Exit starts an immediate poll. Each subsequent successful poll schedules
the next future time. Missed times in the spring gap share one wake at
03:00. Clock drift during sleep can shift actual wake times. Network
failures still use the retry policy above. Changing modes replaces the
custom list. Updating the list invalidates the retained display identity.

## Verification and remaining work

Run from this directory with stable Rust and the repository's Xtensa setup.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
node tests/site.mjs
. "$HOME/export-esp.sh"
cargo +esp build --locked --release --features device --bin inkpanel --target xtensa-esp32-none-elf -Zbuild-std=core,alloc
elf=target/xtensa-esp32-none-elf/release/inkpanel
espflash save-image --chip esp32 --flash-size 4mb --partition-table ../../crates/config-storage/partitions-4m.csv "$elf" target/inkpanel.bin
sha256sum Cargo.lock "$elf" target/inkpanel.bin
xtensa-esp32-elf-size -A "$elf"
```

On 2026-12-27 a desktop curl GET of
https://marre.github.io/yesterink/latest.bin returned HTTP/2 200 with
460800 bytes and ETag `"6b3134c7-70800"`. Repeating with that If-None-Match
returned 304. CI uses synthetic fragments with no live endpoint dependency.

## Installation and recovery

Install protoc and espflash 4.7.0 in addition to the repository toolchain.
The commands above are offline packaging steps. Do not connect a board
without separate authorization. First check the actual partition table
against [the 4 MiB layout](../../crates/config-storage/partitions-4m.csv)
and use the [panel-off procedure](../config-demo/README.md) for missing
or unverified layouts. Do not overwrite another application's data.
An enabled existing configuration can activate the panel at boot.

Only after approval for this exact image and a verified matching factory
layout, the application-only installation command from this directory is
`espflash write-bin --port PORT 0x10000 target/inkpanel.bin`. It can reset
and start firmware. Preserve the bootloader, table and ink_cfg sectors.
Never install a merged image at that offset. Verify settings after a
routine reflash using a disabled test profile first.

On reset the BSP performs power preflight before UART provisioning or
Wi-Fi. Timer wakes skip the USB window. Disabled, missing or invalid settings
leave Wi-Fi and refresh off with a 24-hour timer. Reset to enter the USB
window again. Saving an enabled profile authorizes automatic operation on
exit or timeout. Use a disabled profile to avoid automatic updates.
A manual UPDATE runs once even if disabled. A failure during refresh can
leave a partial image. The firmware holds the board, reports the fault over
UART and stops. A valid interrupted-refresh marker blocks another scan even
after reset. Stop testing, isolate power, inspect and perform the documented
[hardware recovery and fresh boot procedure](../../docs/testing.md).
RTC contents can be lost when power fails. Never infer rail state from reset.

## Offline resource audit

At source `ff0f270`, espflash 4.7.0 produced 1,860,640 bytes with image
overhead in a 4,120,576-byte factory partition. The linked ELF reserved
68,256 bytes for the stack, 98,304 bytes of reclaimed internal DRAM for the
heap, 116,784 bytes BSS and 11,556 bytes initialized DRAM. Wi-Fi has six
static and eight dynamic RX buffers, four dynamic TX buffers and queues of
six and four. The internal heap also serves TLS, roots and RTOS allocation.
Check the logged heap peak and measure stack high water under real certificate
chains and radio load. Static fit cannot establish runtime margin.

PSRAM Normal mode reserves 460,800 bytes of image and 40,960 scratch
(8192/2048 TCP RX/TX, 20480/6144 TLS input/output and 4096 HTTP header).
No allocator or atomics use that mapping. RTC slow memory stays powered
in deep sleep. The 301-byte IPR1 slot (304 linked bytes) holds retry count,
refresh marker, configuration identity, the 229-byte IPD1 record and a
SHA-256 checksum. The RTC alarm holds the next wake. No journal save is
part of polling. Reads can repair journal metadata.

The RTC watchdog uses 30 seconds for provisioning, preflight and display,
100 seconds for the bounded 75-second network phase and is disabled for
deep sleep. TIMG1 timer0 supplies esp-rtos, TIMG0 LACT remains with HAL,
TIMG1 WDT is untouched. UART0 uses GPIO1/3. The BSP takes the same I2C0,
PGOOD GPIO34 and I2S1 DMA resources as the single-core Embassy example.
Flash work finishes before PSRAM mapping and radio setup.

Remaining gates require separate authorization, fresh boots and exact ELF,
lock and serial evidence. Start with panel-off provisioning and reflash,
then sleep/retention and network-only validation with bias inhibited.
Only after those stages and explicit powered authorization check full
refresh, verified shutdown, no-change and recovery. Measure sleep current,
awake time and energy for success, unchanged and error cases. See
[testing](../../docs/testing.md). Battery measurements remain open.

## Settings migration

The shared INKC revision 3 journal keeps tags 1–5. Inkpanel uses origin as
the complete HTTPS source URL. Supply a DNS name, optional port and explicit
path (including / for the root), up to 160 ASCII bytes. No userinfo or
fragment. Only an explicit save writes settings. Revision 1 opens disabled
with daily Stockholm time 06:00 and a 60-minute periodic option. The added
tags 6–9 represent enabled, periodic, local minute plus one and interval
minutes. Zero time and interval fields select defaults. Midnight encodes
as one. Tag 10 stores a comma-separated local time list. An empty list
preserves the behavior of revisions 1 and 2. A nonempty list requires
periodic mode off. After saving, older firmware cannot activate the
new revision. Use load_supported before activation. Future revisions cannot be
activated or overwritten. Restore matching firmware to edit them.

Credentials are plaintext in flash. SSIDs use 1–32 UTF-8 bytes and
passphrases use 8–63 printable ASCII bytes. Auto with an empty password
selects open Wi-Fi. Device ID is optional, up to 64 UTF-8 bytes. Never
print settings. Keep the existing partition table and flash only the factory
application at 0x10000 after checking layout and image size. Never erase all.

## Local provisioning (IP1)

The static site and protocol can be tested before firmware installation.
Enable Pages with GitHub Actions as source, then dispatch **Inkpanel Pages**
on main. This publishes a whole repository Pages artifact with the site under
`/inkplate5v2-rs/inkpanel/`. Check for any other Pages content first. The
workflow never runs on a settings change. Locally run
`python3 -m http.server 8080 --directory site` and open localhost.

Use desktop Chromium with Web Serial over HTTPS or localhost. iOS Safari
is unsupported. Check the USB-UART driver and Linux dialout permissions,
close any monitor, connect a data cable, reset and choose the correct port.
The page requests 115200 baud without flow control and never toggles DTR
or RTS explicitly. Bridge drivers may still reset the board on open.
The site cannot install firmware. Trust both the site and attached USB
device. Local USB grants configuration access without authentication.
No telemetry, server submission or browser storage. Clear the password
action only for an open network. Update now uses persisted settings.

IP1 uses UTF-8 lines terminated by LF and tab-separated fields. No escaping,
control characters, echo or pipelining. Maximum 768 bytes excluding LF.
Oversize or two-second partial frames drain through LF. Enter with IP1 and
ENTER within ten seconds of session start. The reply contains IP1, OK,
Inkpanel, firmware version and capabilities. Every command starts with IP1.
A session ends on EXIT, UPDATE, 120 seconds idle or five minutes total.
After a timeout reconnect and read before retrying. Normal operation
resumes on exit. Only service the session during the safe flash phase.

- READ returns EMPTY or DATA followed by SSID, security (0 auto, 1 WPA2,
  2 WPA3), URL, device ID, enabled flag (0/1), mode (0 daily, 1 periodic,
  2 multiple), minute of day and interval minutes. Only mode 2 appends a
  ninth field of strictly ascending HH:MM entries separated by commas
  without spaces. Use the updated page for mode 2. The password is never returned.
- SAVE takes the same eight or nine fields followed by keep, replace or clear and
  a final password field, empty unless replacing. The journal verifies
  the complete record before OK. The page then compares a new READ.
- RESET requires ERASE as a second field. Confirm only for deliberate
  recovery. Verify EMPTY after reset. Future revisions require matching
  firmware. UPDATE and EXIT acknowledge with OK before leaving.
- ERR reports VERSION, LOCKED, COMMAND, FRAME, INVALID, RECORD, FUTURE or
  FLASH. The browser times out a request after five seconds.

Run `node tests/site.mjs` for mocked transport and form tests. For later
authorized panel-off testing use a disabled profile, test replace/keep/clear,
disconnect and reconnect after reset, verify persistence and check that
cancelling factory reset preserves settings. Confirm reset only on a test
journal. Test UPDATE separately under the powered hardware gates.

## Network constraints

Run Cargo from this directory so the app-specific getrandom backend is
selected. The binary must provide HAL true randomness during radio operation.
The pinned esp-radio 1.0.0-rc.0 supports open and WPA2-Personal here.
Auto with a passphrase uses WPA2-Personal. WPA3-only settings remain
readable for migration and are rejected for activation and saving.

The single task races the Embassy network runner against one fetch. Bounds
are 15 seconds for association, 20 for DHCP, 10 for SNTP, 5 per IPv4 DNS
query, 6 per TCP connect, a 15-second handshake budget checked between
records, 10 per read and 75 overall. Cooperative timers cannot preempt
synchronous driver calls or cryptography. Independent watchdog supervision
is required. SNTP uses pool.ntp.org, checks the endpoint and random origin
token and limits the date range. It is unauthenticated. Network attackers
can influence clock and certificate validity checks.

TLS 1.3 uses rustls 0.23.49 with WebPKI roots and hostname verification.
The no_std RustCrypto provider 0.1.0-pre.0 carries an upstream warning
against production use. Treat this as experimental until independently
qualified. No fallback to plaintext or skipped verification. Updating
trust anchors requires a firmware update. After dropping all network
owners, require the Wi-Fi driver's uninitialized status before proceeding.

HTTP/1.1 uses Connection close. Up to 40 headers and 4096 bytes, one
absolute HTTPS redirect, identity body and explicit Content-Length.
Reject chunked and close-delimited images. A TCP FIN is sufficient only
at an exact HTTP boundary without a partial TLS record. The parser tests
cover fragmented input, excess and truncated bodies without Internet access.

## TLS interoperability tests

Host tests require OpenSSL to create an ephemeral test CA and server key
in a private temporary directory. The in-memory fixture runs the production
rustls record loop with fragmented ciphertext. It checks hostname and root
failures before HTTP, timeout injection, truncated and oversized frames and
an exact native response. Firmware always uses WebPKI roots. Test keys
and custom test trust stores are excluded from target builds.

For a separate live host check, choose a stable direct HTTPS endpoint with
ETag support. CI skips this test. It exercises the same TLS exchange using
the host clock and TCP stack, including the conditional follow-up and
unchanged result. It cannot verify ESP32 radio behavior.

```sh
INKPANEL_TEST_URL=https://marre.github.io/yesterink/latest.bin cargo test --locked --lib live_conditional_get -- --ignored
```

## Panel-off device qualification

Build the diagnostic separately from the production application. Both use
the same output path, so archive the exact ELF before switching features.
Run these commands from this directory after setting up the Xtensa environment.

```sh
cargo +esp build --locked --release --features panel-off --bin inkpanel --target xtensa-esp32-none-elf -Zbuild-std=core,alloc
cp target/xtensa-esp32-none-elf/release/inkpanel target/panel-off.elf
espflash save-image --chip esp32 --flash-size 4mb --partition-table ../../crates/config-storage/partitions-4m.csv target/panel-off.elf target/panel-off.bin
sha256sum Cargo.lock target/panel-off.elf target/panel-off.bin
```

This build omits the refresh call and disables scheduled downloads even
with an enabled profile. It runs BSP initialization and containment.
After authorized app-only installation and reset, expect
`IPTEST PANEL_OFF`. Use IP1 ENTER and READ within the boot window.
EXIT or inactivity starts a five-second timer sleep. The device writes an
IPR1 probe with an empty image identity, a test configuration hash and retry
count 3 to RTC slow memory. Only an exact byte match on a timer wake after
BSP initialization produces `IPTEST TIMER RTC_OK`. The next sleep uses
the 24-hour maintenance timer. Reboot to start a new provisioning session.

Only an explicit UPDATE with valid saved settings can start networking.
`IPTEST FRAME_OK RADIO_OFF` indicates a fully received frame and the driver
teardown check. The diagnostic discards the frame and never records it as
displayed. This does not measure RF activity, physical rails or panel output.
Stop on unexpected resets, faults or missing markers. A later installation
of ordinary firmware can activate a saved enabled profile.

See [panel-off hardware evidence](../../docs/evidence/inkpanel/README.md) for the initial IP1 and RTC qualification.
