# PNG and JPEG decoder implementation (#148 / #149)

This draft keeps both tickets in one PR. Production format selection remains
BIN-only until the device integration is complete and verified. No panel
operation is authorized.

## Implemented on the branch

- Incremental PNG signature/chunk framing, CRC-32, dimensions and legal sample
  formats, palette/tRNS ordering and range checks, contiguous IDAT, IEND,
  rejection of unknown critical chunks, Adam7 and APNG.
- The pinned miniz_oxide inflater uses a caller-owned 32 KiB history ring
  and state, validates zlib header, Adler-32/end and exact row count, and
  supplies incremental rows to the common renderer. No complete encoded or
  decoded PNG is staged.
- PNG row reconstruction covers all five predictors, packed 1/2/4-bit
  samples, 8/16-bit samples and palette/transparency handling.
- JPEG has an independent, deliberately narrow, safe-Rust T.81 baseline
  decoder prototype and a caller-owned raster MCU-band adapter. It checks
  quantization and Huffman tables, scan selectors, entropy byte stuffing,
  restart intervals/order, exact EOI and trailing bytes. It uses mathematically
  generated Q12 inverse-DCT coefficients, with no copied decoder implementation,
  unsafe code, FFI or allocator. Grayscale and conventional 3-component
  interleaved YCbCr/RGB are supported by the prototype; unsupported progressive,
  arithmetic, multi-scan, CMYK, sampling layouts and nontrivial EXIF orientation
  are rejected. Chroma uses nearest sampling. Reduced IDCT is not implemented.
- TLS and network transport accept format-specific sinks and return an
  uncommitted pending token after verified radio teardown. Native image
  hashing and validator completion are deferred until teardown as well.
- Host fixtures exercise framing, row reconstruction, independent stored zlib
  streams, history-ring wrap, exact native preview levels and minimal baseline
  JPEG entropy completion. These are not yet a comprehensive corpus.

## Dependency and provenance decision

GitHub Actions candidate audit run 53153061750 successfully fetched the exact
published archives, manifests, license texts and header inventories.
miniz_oxide 0.9.1 and adler2 2.0.1 are pinned in the application lockfile.
Apache-2.0 terms are selected and the original notices retained in
LICENSES/inkpanel-png-decoder-notices.txt. Default features are disabled.
Audit the final locked host/target/build/dev graphs and advisories before merge.

tjpgdec-rs 0.4.0 was evaluated but is **not** a production dependency.
Its published MIT and original ChaN notices are permissive, but source review
identified issues beyond licensing: the public memory pool can reset while
returned mutable allocations remain live; typed allocation alignment needs
review; SOS table selection and exact EOI consumption are not established by
successful decode. It is not appropriate to enable it for untrusted HTTP
images without resolving these concerns. The independent JPEG prototype is
an alternative to assess, not a claim that a new decoder is already safe or
fast enough for production. References: ITU-T T.81 (JPEG interchange and
entropy coding), JFIF color conversion, and the mathematical inverse DCT.

## Remaining work in this PR

1. Complete MIME/signature detection, explicit native compatibility, encoded
   bounds, production workspace reservation and format-specific sink routing.
   Preserve redirects, conditional GET/304, decoded SHA-256, RTC commit/failure
   and radio teardown semantics. JPEG must be decoded from bounded staged
   data only after verified shutdown. Leave settings UI to #150.
2. Validate real dynamic/fixed Huffman PNGs, malformed input, fragmented
   transport and real Yesterink PNG/BIN equivalence. Test the JPEG decoder
   against independent reference outputs, including color, subsampling, odd
   dimensions, restarts, invalid tables, truncation and orientation.
3. Measure decoder runtime, including worst-case PNG burst processing and
   JPEG inverse DCT, prove watchdog/deadline behavior and exact memory
   placement, and evaluate whether optimized/reduced IDCT is necessary.
4. Green locked host and Xtensa checks, final dependency audit, and independent
   Codex review on the exact head. Do not merge on a partial CI result.

## Workspace accounting (upper-bound arithmetic, not measured)

Existing frame 460800 + network 40960 + shared renderer 11776 = 513536 B.
PNG adds 65536 B for two maximum RGBA16 scanlines, 32768 B ring, 768 B
metadata scratch, 768 B palette, 256 B transparency, inflater state and
alignment; subtotal 613632 B before inflater state/alignment. JPEG adds
1048576 B staged compressed data, up to 65536 B grayscale band and 2688 B
MCU/transform scratch; subtotal 1630336 B before small parser state/alignment.
Actual target measurements and optimized scratch reuse remain outstanding.

No hardware verification, successful final CI, production format support or
complete decoder security audit is claimed by this document.
