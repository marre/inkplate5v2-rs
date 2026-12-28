# A bounded timer poll after a manual refresh

2026-12-28 on the [same board](README.md), after a separate operator
authorization for one monitored refresh and a single 60-second follow-up.
The saved profile stayed disabled. As in the [first run](powered.md),
check board identity and partition sector before each app-only write,
boot fresh, verify the disabled profile over IP1 and issue one UPDATE.
Build and install commands, tools and Cargo.lock were the same as there,
using the source revisions and diagnostic patch below.

The [first attempt](dhcp-timeout.log) at `115f320fc262e9ca5f483a88c36435c07c89f9e1`
timed out waiting for DHCP before any refresh. The 10 s limit coincided
with smoltcp 0.13.1's default discovery retransmission interval. The
trace does not identify a lost packet or establish a cause.

- ELF SHA-256 `806a11672cdf2e8427b36402b9b777905fcea4d9ff39f125f18dfc9dc2b25177`
- App SHA-256 `f9310cf43bfb4f6e1ef39923a46fb86a7431befcef27f2dc028e765efcb4b003`

The [fresh run](timer-wake.log) with the 20 s DHCP budget at
`d6a9d1810ffea539e7c31795a1e690e11918d10e` completed within the old
deadline too. It does not prove a retransmission occurred.

- ELF SHA-256 `4d7f080fbbeff86c43193ca2b76d0799013e0329883016d2ea7345a11202b0cb`
- App SHA-256 `e10a78638db0f7fe791924e0f90e73a6011cb2b2aa1d4450507300b8f172c6b2`

Host timestamps show 9.430 s from UPDATE acknowledgement to successful
refresh, digital shutdown, Idle and RTC commit. The sleep marker to
DEEPSLEEP_RESET interval was 59.164 s. The conditional-ready marker
followed 60.019 s after the sleep marker. The app found a valid ETag in
the retained record and returned unchanged 3.113 s later after driver
teardown. This outcome bypassed refresh before reaching the extra
changed-image guard. The trace cannot distinguish 304 from equal hash.
Reported heap peaks were 75,144 and 64,888 bytes respectively.

## Diagnostic changes only

Apply this diff to each indicated revision for the corresponding test.
It substitutes a one-minute schedule, consumes the retained identity
before the second network attempt and prevents any timer refresh.
No claims about normal automatic scheduling, clock accuracy over a day,
battery life or stack margin follow from this run.

```diff
diff --git a/apps/inkpanel/src/main.rs b/apps/inkpanel/src/main.rs
index 3978f98..7cd9fa7 100644
--- a/apps/inkpanel/src/main.rs
+++ b/apps/inkpanel/src/main.rs
@@ -143,7 +143,12 @@ fn settings(
     }
     let s = store.load_supported().ok()??;
     let schedule = config::validate(&s).ok()?;
-    (manual || (s.enabled && !cfg!(feature = "panel-off"))).then_some((s, schedule))
+    (!s.enabled
+        && (manual
+            || (timer
+                && retained::decode(&load(), &config::identity(&s), true)
+                    .is_ok_and(|(r, _)| r != inkpanel::empty_record()))))
+    .then_some((s, schedule))
 }

 #[esp_hal::main]
@@ -196,6 +201,8 @@ async fn main(_spawner: Spawner) -> ! {
     if let Err(e) = board.initialize() {
         halt!(e);
     }
+    #[cfg(not(feature = "panel-off"))]
+    let _ = writeln!(uart, "IPTEST INITIALIZED");
     let previous = load();
     if retained::decode(&previous, &[0; 32], false).is_err() {
         halt!("interrupted refresh, isolate and inspect");
@@ -243,6 +250,15 @@ async fn main(_spawner: Spawner) -> ! {
     let Ok((mut record, failures)) = retained::decode(&previous, &id, timer) else {
         halt!("RTC");
     };
+    if timer {
+        if persist(retained::encode(&id, &inkpanel::empty_record(), 0, false)).is_err() {
+            halt!("consume timer");
+        }
+        let conditional = inkpanel::Poll::new(&mut record, &id)
+            .if_none_match()
+            .is_some();
+        let _ = writeln!(uart, "IPTEST TIMER CONDITIONAL={conditional}");
+    }
     let psram = Psram::new(
         p.PSRAM,
         PsramConfig {
@@ -294,7 +310,14 @@ async fn main(_spawner: Spawner) -> ! {
             let _ = writeln!(uart, "Fetch failed: {e:?}");
             failures.saturating_add(1).min(4)
         }
-        Ok(None) => 0,
+        Ok(None) => {
+            let _ = writeln!(uart, "IPTEST UNCHANGED RADIO_OFF");
+            0
+        }
+        Ok(Some(_)) if timer => {
+            let _ = writeln!(uart, "IPTEST CHANGED BLOCKED");
+            0
+        }
         #[cfg(feature = "panel-off")]
         Ok(Some(_)) => {
             // Drop the pending refresh without committing a validator.
@@ -324,6 +347,11 @@ async fn main(_spawner: Spawner) -> ! {
             if result.is_err() {
                 halt!("RTC commit");
             }
+            let _ = writeln!(
+                uart,
+                "IPTEST REFRESH_OK SHUTDOWN_VERIFIED IDLE RTC_COMMITTED"
+            );
+            let _ = uart.flush();
             0
         }
     };
@@ -337,16 +365,20 @@ async fn main(_spawner: Spawner) -> ! {
     }
     #[cfg(not(feature = "panel-off"))]
     {
-        if persist(retained::encode(&id, &record, failures, false)).is_err() {
-            halt!("RTC readback");
-        }
-        let seconds = if settings.enabled {
-            schedule
-                .delay(time.map(|t| t.now()), failures)
-                .unwrap_or(3600)
+        let seconds = if !timer && failures == 0 && record != inkpanel::empty_record() {
+            let _ = writeln!(uart, "IPTEST SLEEP 60");
+            inkpanel::schedule::Schedule::Periodic { minutes: 1 }
+                .delay(None, 0)
+                .unwrap_or(86400)
         } else {
+            if persist(retained::encode(&id, &inkpanel::empty_record(), 0, false)).is_err() {
+                halt!("clear test");
+            }
+            let _ = writeln!(uart, "IPTEST IDLE SLEEP 86400");
             86400
         };
+        let _ = schedule;
+        let _ = uart.flush();
         power.set_wakeup_deadline(Instant::now() + Duration::from_secs(u64::from(seconds)));
         rtc.rwdt.disable();
         power.sleep_deep(sleep)
```

## Return to ordinary operation

Reinstalled the ordinary device build of `d6a9d18` without the patch.
[Verified disabled settings](ordinary.log) after reset with IP1 ENTER,
READ and EXIT only. No further refresh was requested.

- ELF SHA-256 `73b98a6d30963f82bd9ea84eba857d0b9c0a57d6dd0fc4d8e098a64110a79c4c`
- App SHA-256 `d2135e8bfbdecddb72379206d0c033c047eb95a0e89aae2789743f487d5f4c0b`
  (1,865,120 bytes)
