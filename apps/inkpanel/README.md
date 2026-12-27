# Inkpanel

Inkpanel lives in its own Cargo workspace under apps/inkpanel so it can consume
the local BSP and configuration journal without adding application dependencies
to either library. This first stage implements portable polling policy only.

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

## Verification and remaining work

Run from this directory with stable Rust and the repository's Xtensa setup.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo +esp build --locked --release --lib --target xtensa-esp32-none-elf -Zbuild-std=core,alloc
```

On 2026-12-27 a desktop curl GET of
https://marre.github.io/yesterink/latest.bin returned HTTP/2 200 with
460800 bytes and ETag `"6b3134c7-70800"`. Repeating with that If-None-Match
returned 304. CI uses synthetic fragments with no live endpoint dependency.

Issue #130 still requires device integration of settings, Web Serial provisioning
and Pages deployment, Embassy Wi-Fi/time/TLS and HTTP transport, RTC persistence including
retry state, timer sleep and BSP integration. There is no flashable Inkpanel
binary yet. Size, watchdog bounds, retention and electrical behavior remain
unverified. Follow the repository's separate hardware authorization gates.

## Settings migration

The shared INKC revision 2 journal keeps tags 1–5. Inkpanel uses origin as
the complete HTTPS source URL. Supply a DNS name, optional port and explicit
path (including / for the root), up to 160 ASCII bytes. No userinfo or
fragment. Only an explicit save writes settings. Revision 1 opens disabled
with daily Stockholm time 06:00 and a 60-minute periodic option. The added
tags 6–9 represent enabled, periodic, local minute plus one and interval
minutes. Zero time and interval fields select defaults. Midnight encodes
as one. Use load_supported before activation. Future revisions cannot be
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
  2 WPA3), URL, device ID, enabled and periodic flags (0/1), minute of day
  and interval minutes. The password is never returned.
- SAVE takes those eight fields followed by keep, replace or clear and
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
are 15 seconds for association, 10 for DHCP, 10 for SNTP, 5 per IPv4 DNS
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
