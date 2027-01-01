# PNG and JPEG decoder implementation (#148 / #149)

This branch is deliberately incomplete until the exact published packages and
all incorporated source terms have been reviewed. The production application
remains BIN-only; the following Apache-2.0 code is independently implemented
from PNG/JPEG format requirements and #145/#147, without copying Yesterink or
decoder source.

## Landed foundation on this branch

- PNG incremental signature/chunk framing, CRC-32, IHDR bounds and legal sample
  formats, palette/tRNS ordering and range checks, contiguous IDAT, IEND,
  rejection of unknown critical chunks, Adam7 and APNG. The callback receiving
  IDAT bytes must keep them provisional until CRC, zlib, exact row count and
  HTTP completion are all verified.
- PNG incremental *inflated* row reconstruction, all five filter predictors,
  packed 1/2/4-bit samples, 8/16-bit samples, palette and tRNS handling,
  conversion through the shared renderer. Caller-owned current/previous rows.
- JPEG bounded raster-order RGB MCU-band adapter: convert into a grayscale
  band and submit complete rows to the same renderer; reject missing/extra or
  out-of-order rectangles. This is not a JPEG entropy decoder.
- Host fixtures for these components. No new production dependencies or
  lockfile changes and no changes to provisioning, BSP or radio lifecycle.

## Mandatory dependency gate

The candidate audit workflow fetches exact crates.io archives, resolved
standalone candidate lockfile, manifests, license files and source-header
inventory, with default features disabled. Inspect its log and archives;
metadata alone does not grant authorization. Proposed candidates:

- miniz_oxide =0.9.1, Apache-2.0 choice; adler2 =2.0.1, compatible choice.
- tjpgdec-rs =0.4.0, MIT plus original ChaN notices; candidate features
  fast-decode-1 and use-scale, no std. Inspect incorporated source and all
  transitive packages (including heapless 0.8 if resolved).

The standalone resolution is NOT the final application graph. After source
review, pin actual app Cargo.lock, audit exact host/target/build/dev graphs,
select SPDX terms, retain notices, check advisories and automate regression
checks. If provenance is unclear, stop and select a compatible alternative.

## Remaining work in this same PR

1. Integrate audited DEFLATE core with caller-owned 32 KiB ring and state,
   handling fragmented IDAT with exact consumed/output counts, zlib header,
   Adler-32/end, excess/truncated output and trailing compressed bytes.
   Use bounded encoded HTTP length and avoid blocking the network executor
   for an unbounded interval. Do not retain complete compressed PNG.
2. Integrate audited JPEG baseline decoder with bounded 1 MiB compressed staging,
   explicit SOF/SOS/EOI and unsupported variant checks, EXIF orientation
   handling or rejection, MCU band and validated completion. Decode only after
   verified Wi-Fi teardown. Keep full-resolution reference path; evaluate
   reduced IDCT only with evidence.
3. Connect format detection and MIME/signature checks to the generic transport
   and Pending completion; preserve explicit legacy BIN, redirects, ETag/304,
   final decoded SHA-256, RTC commit/failure and radio teardown semantics.
   Include rendering algorithm identity as required by #145/#150; leave
   settings UI changes to #150. No panel activity before verified completion.
4. Add malformed actual PNG/JPEG fixtures, fragmented streams, real Yesterink
   PNG/BIN comparison, locked host and Xtensa checks and independent Codex review.

## Workspace accounting (upper-bound arithmetic, not measured)

Existing frame 460800 + network 40960 + shared renderer 11776 = 513536 B.
PNG adds 65536 B for two maximum RGBA16 scanlines, 32768 B ring, 768 B
metadata scratch, 768 B palette, 256 B transparency, inflater state and
alignment; subtotal 613632 B before inflater state/alignment. JPEG adds
1048576 B staged compressed data + up to 65536 B grayscale band + decoder
pool/state/alignment; subtotal 1627648 B before pool/state/alignment.
Actual target measurements and optimized scratch reuse remain outstanding.

No hardware work is authorized in this PR. No successful decoding, production
format support, license clearance, or CI result is claimed by this document.
