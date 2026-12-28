# Inkpanel IP1 and timer wake on classic ESP32

2026-12-28, issue #130. One Inkplate 5 Gen 2, ESP32 revision 3.1,
40 MHz crystal, 4 MiB flash, USB CH340. Exclusive Linux serial access.
The operator authorized device access. No panel refresh or VCOM writes.

## Image and installation

- Source `1706a77c9513a2fc224ff7d6291ab3a51ad747fd`, Cargo package
  `apps/inkpanel`, feature `panel-off`, opt-level 2, rustc +esp
  1.100.0-nightly (860c29730), espflash 4.7.0.
- Cargo.lock SHA-256 `2826195d073545b6eb4521bd4854737c91b4b9295093970b5eafbfdf99d7ebdb`.
- ELF SHA-256 `836561690f3a260657c5c4ef7314b62aaaa6336f9521156bf45a9198842df853`.
- Application SHA-256 `c92107316adaf81828e9446297374c25a87dc987bffff89662d2fc62bf7b77c3`,
  1,741,136 bytes including packaging, 42.25% of 4,120,576 bytes.
- [Build commands](../../../apps/inkpanel/README.md#panel-off-device-qualification).

The first 3072 bytes at 0x8000 matched the reference CSV converted by
espflash (SHA-256 `ad735099ce1b37901a1fb1c5e2939c042a61ec4acd0fc05e52fe764793820232`).
Backed up the factory slot and settings privately. Wrote the application
alone with `espflash write-bin --chip esp32 --baud 460800 --non-interactive
--port /dev/ttyUSB0 --after no-reset 0x10000 panel-off.bin`. The app ran
only after a fresh reset. Neither the bootloader nor partition table was
written. After the first session, read the 4096-byte sector at 0x8000
and 8192 bytes at 0x3fe000 again with espflash read-flash. Both were
byte-identical to their pre-installation contents.

## Observations

The host held the repository HIL reservation and an exclusive UART file
lock during each IP1 session. Sent ENTER, READ and EXIT on each fresh boot.
The [first capture](first-boot.log) and [second capture](second-boot.log)
are filtered host monotonic timestamps in seconds, with settings fields
suppressed. The second session checked the non-secret fields against the
previous configuration demo's generation 242 and revision 1 migration
defaults. No configuration save or reset was issued in these sessions.

Both boots reported DEEPSLEEP_RESET and matched the full synthetic
301-byte RTC slow-memory slot after BSP initialization. Time from the
five-second sleep marker to RTC_OK was 5.759 and 5.760 seconds, including
startup, preflight and serial latency. This checks short timer wake and
retention of a diagnostic record. It does not measure sleep current,
long-term timer drift or a powered refresh. No browser, Wi-Fi, TLS,
optical, rail-voltage or battery result follows from these two sessions.

## Disabled test profile and Wi-Fi failure path

After the preservation checks, a separate operator-supplied WPA2 test
profile replaced the dummy record via IP1 SAVE on the same panel-off image.
The [save session](save.log) verified the acknowledgement and non-secret
readback, followed by EXIT and a timer wake. On a fresh boot, the
[first manual UPDATE](first-update.log) verified the saved fields,
reported a Wi-Fi error and went through the diagnostic sleep/wake sequence.

A diagnostic change isolated the association failure code without logging
network identifiers or credentials. Source
`3d6ebfcc96f805eabf9cdf0769be929238d1b1a8`, same build command and lock.
ELF SHA-256 `93be8d0de8478aeeaf7e95d814ab399ced7ef42dbd60039318694530419f8a78`.
Application SHA-256 `75617ba19ec7a5101de01c5d499ceb4bed8aedb130ffdce8128e905e4e35e2e6`
(1,742,864 bytes). Rechecked the partition sector and performed a second
application-only flash. [On boot](association.log), the disabled profile's
non-secret fields matched without a new save. One explicit UPDATE reported
`Association(NoAccessPointFound)` and 41,372 bytes estimated peak heap.
The driver teardown check passed and the timer wake verified the probe.
These attempts did not reach DHCP, time establishment or TLS. No result
here establishes stack or heap margins during a successful download.
