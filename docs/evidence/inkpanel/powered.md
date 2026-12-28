# One manual Inkpanel refresh

On 2026-12-28 the operator authorized one powered UPDATE on the
[previously checked board](README.md) after the panel-off download,
driver teardown and RTC probe passed. The original factory backup still
matched its checksum. Rechecked exclusive access, board identity and
partition sector before the application-only write. The saved WPA2
profile was disabled. No SAVE, automatic poll or retry occurred.

## Instrumented build

Source `9c9db7704f0b5f59bfd120cf039746dcc7ea06bd` plus the two UART
markers below. Use the same tool versions as the panel-off run.
The success marker follows the BSP refresh, Idle check and successful
readback of the new display identity. It precedes the final schedule
write and sleep call.

```diff
diff --git a/apps/inkpanel/src/main.rs b/apps/inkpanel/src/main.rs
index 3978f98..d2f0820 100644
--- a/apps/inkpanel/src/main.rs
+++ b/apps/inkpanel/src/main.rs
@@ -196,6 +196,8 @@ async fn main(_spawner: Spawner) -> ! {
     if let Err(e) = board.initialize() {
         halt!(e);
     }
+    #[cfg(not(feature = "panel-off"))]
+    let _ = writeln!(uart, "IPTEST INITIALIZED");
     let previous = load();
     if retained::decode(&previous, &[0; 32], false).is_err() {
         halt!("interrupted refresh, isolate and inspect");
@@ -324,6 +326,8 @@ async fn main(_spawner: Spawner) -> ! {
             if result.is_err() {
                 halt!("RTC commit");
             }
+            let _ = writeln!(uart, "IPTEST REFRESH_OK SHUTDOWN_VERIFIED IDLE RTC_COMMITTED");
+            let _ = uart.flush();
             0
         }
     };
```

From apps/inkpanel, with an authorized powered setup and a verified
partition layout, the build and write commands were equivalent to

```sh
cargo +esp build --locked --offline --release --features device --bin inkpanel --target xtensa-esp32-none-elf -Zbuild-std=core,alloc
cp target/xtensa-esp32-none-elf/release/inkpanel powered.elf
espflash save-image --chip esp32 --flash-size 4mb --partition-table ../../crates/config-storage/partitions-4m.csv powered.elf powered.bin
espflash write-bin --port /dev/ttyUSB0 --baud 460800 --non-interactive --chip esp32 --after no-reset 0x10000 powered.bin
```

SHA-256 digests

- Cargo.lock `2826195d073545b6eb4521bd4854737c91b4b9295093970b5eafbfdf99d7ebdb`
- ELF `e33490bfa8e41861e49bf7defd3aa9abd5d7124aa5028eeb55f7a1795a868fbf`
- Application (1,864,544 bytes) `00830046104b0e4ec2dcbc08ed0fbb9cae4c77cd9a5576aadd4d8396366f9bdc`

## Observation

On fresh reset the serial harness waited for initialization, issued IP1
ENTER and READ, checked all non-secret fields including the disabled flag
and `https://marre.github.io/yesterink/latest.bin`, then issued one UPDATE.
The [filtered capture](powered.log) uses host elapsed seconds. UPDATE
acknowledgement to success took 20.016 s, including 2.296 s from the
post-network heap report to success. This latter interval includes RTC
work and serial overhead. Peak reported heap was 75,232 bytes. No reset
or fault was observed over the next eight seconds. The operator confirmed
the visible image looked great.

This is digital shutdown evidence and a qualitative optical observation
for one instrumented build. It does not measure voltages, stack high
water, sleep current or battery life, or demonstrate a later timer poll.
