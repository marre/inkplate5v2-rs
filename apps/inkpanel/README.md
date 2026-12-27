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
cargo +esp check --locked --lib --target xtensa-esp32-none-elf -Zbuild-std=core
```

On 2026-12-27 a desktop curl GET of
https://marre.github.io/yesterink/latest.bin returned HTTP/2 200 with
460800 bytes and ETag `"6b3134c7-70800"`. Repeating with that If-None-Match
returned 304. CI uses synthetic fragments with no live endpoint dependency.

Issue #130 still requires storage schema and validation, Web Serial provisioning
and Pages, Embassy Wi-Fi/time/TLS and HTTP transport, RTC persistence including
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
