# Inkpanel image ingestion and rendering foundation (#146 / #147)

This change is original Apache-2.0 code derived from the requirements in
[#145](https://github.com/marre/inkplate5v2-rs/issues/145) and the documented
[Yesterink native format](https://github.com/marre/yesterink#readme).
No Yesterink implementation or third-party source is copied; no dependencies,
lockfile changes, BSP changes or provisioning changes are introduced.

## Transport and commit boundaries

- `http::Transport<S>` handles fragmented bounded HTTP headers, one HTTPS
  redirect, exact Content-Length accounting and rejection of transfer coding or
  nonidentity content encoding. The sink supplies its encoded length policy.
  Header or sink failure is sticky. A valid 304 never calls the sink.
- `ImageSink` can accept incremental bytes and finish a validated PNG, or
  `StagedSink` can return a borrowed compressed byte slice for JPEG. Staging
  capacity is supplied by the caller. It is not allocated from the header.
- `Received::Image(Pending, output)` separates verified HTTP completion from
  decoded-frame completion. Drop on any format, transport or radio failure.
  A staged decoder must run only after the existing radio teardown verification.
  Only call `Pending::complete` with the fully validated final native frame.
  This computes SHA-256 over the decoded frame, not encoded bytes.
- The existing BIN `Response` and `Poll::response` adapters preserve exact
  460800-byte length and the existing network/TLS/refresh interfaces. Hashing
  now makes one final framebuffer pass instead of hashing incoming fragments.
  This extra pass needs timing measurement on the target.
- The existing `Refresh::run` still persists invalidation before any refresh
  and commits the validator only after the operation reports verified shutdown.
  Same-frame hash matches may update the in-memory validator; the application
  persists it only after radio teardown. Redirects drop the original validator.

The actual device remains BIN-only. Decoder PRs must integrate the generic
transport through TLS/network, carry staged data through verified teardown,
select/check MIME and signatures, and ensure the settings identity includes
rendering configuration/version. This PR does not add a selectable format.

## Rendering

`image::Renderer` consumes ordered grayscale or RGBA row fragments with exact
(x,y) coordinates; a row is complete only after its full width arrives. Decoder
adapters must normalize samples to 8 bits. PNG can submit scanline fragments.
JPEG MCU output must be assembled in a bounded MCU-height band in caller-owned
memory, then submitted in raster order; arbitrary out-of-order tiles are not
accepted. A missing, extra or out-of-order pixel prevents successful finish.

Dimensions: each source axis is 1..4096 (at most 16,777,216 pixels);
destination is even width 2..1280 and height 1..720. Contain uses centered
white padding; contain rounds the destination fit dimensions to nearest,
ties upward, with at least one pixel and any odd padding biased to the
right/bottom. Stretch uses full source and target. Cover uses an exactly
centered fractional source viewport and the same rational scale on both axes,
even for a viewport narrower than a source pixel. For a cropped axis of
source length S and destination length D, with the other axis lengths A
(source) and B (destination), source cell width is 2B, viewport origin is
S*B - D*A, and each output interval has width 2A in those integer units.
Area averaging includes partial edge cells; linear sampling interpolates
across the viewport boundary when necessary and clamps to the source image,
not the rounded crop. No floating point or extra scanline storage is needed.
Identity geometry bypasses resampling entirely, retaining final quantization.

RGB luma uses (299R + 587G + 114B)/1000 and alpha is composited on white
in sample space, with one nearest rounding. Resampling is separable:
area-overlap weights for each shrinking axis, center-aligned linear
interpolation with clamped edges for each expanding/equal axis. Each pass
rounds to nearest 8-bit sample, ties upward. Quantization occurs only after
both scaling passes. No-dither maps round(gray*7/255) to
[0,2,4,6,9,11,13,15]; optional 4x4 Bayer offsets the threshold, anchored to
destination coordinates. High nibble first, top-down rows.

A native-size eight-level grayscale preview maps 0,36,73,109,146,182,219,255
to 0,2,4,6,9,11,13,15 without dithering. Tests generate these values from
the documented contract; a full real-edition PNG/BIN comparison remains a
decoder integration gate, not evidence claimed by this PR.

## Memory budget (static calculation, not measured)

| Buffer | Maximum bytes |
|---|---:|
| Native framebuffer (existing) | 460800 |
| Network scratch (existing) | 40960 |
| Source grayscale scanline | 4096 |
| Current + previous scaled scanlines | 2560 |
| Vertical weighted sums (1280 u32) | 5120 |
| Rendering scratch total | 11776 |
| Combined frame/network/render scratch | 513536 |

All scratch is caller-owned; the u32 sum slice must be aligned. No image
heap allocation or full decoded source buffer. Weighted sums are bounded by
255*8192; coordinates and linear interpolation products fit 32-bit usize
(the largest source-cell width is 2560, the largest step is 8192, and
twice the full source extent is at most 20,971,520 units). Decoder-specific scanline,
DEFLATE window and compressed JPEG staging/MCU storage are additional and
must be budgeted separately. No production PSRAM allocation changes in this
foundation. Target runtime/stack/heap measurements and physical qualification
remain outstanding.

## Verification

Run the existing locked host tests, fmt and Clippy and the locked Xtensa
device/panel-off links in CI. New tests exercise fragmented staged transport,
decoded hash identity, length and sink failures, dropped decode, row
fragment ordering, alpha, exact native levels, fit and resampling.
Do not flash or energize the panel. Require green exact-head CI and
independent Codex review before merging.
