# Memory and speed plan

Audit of 1.4.0 (`c697f28`) on an Apple silicon Mac with 8 cores and 16 GB. The six steps are now in the code; section 1 has the figures from before.

Test app: the stored YouTube copy, 305 MB in 6,949 files, with a 199 MB main binary. Signing was measured ad hoc, so without Apple's servers. Other builds were running, so times vary, sometimes a lot: the ranges below are the quieter runs. Memory figures are stable.

## 1. Where it stands

| What | Measured | Verdict |
|---|---|---|
| Tray only, after 32 h (installed 1.3.0) | 93 MB, of which 55 MB is leaked window buffers | Fix |
| Each time the window is closed and reopened | +27 MB, never freed | Fix |
| Signing, peak memory | 854 MB | Fix |
| Extract | 1.8–2.1 s, 17 MB | Fine |
| Sign | 2.8–3.1 s | Fine |
| Copy to the refresh store after an install | 4.4–5.3 s | Avoidable |
| Compress for the upload | 2.9–3.3 s of CPU, while sending | Cheap gain |
| Window open, once settled | 76 MB | Fine |
| Launch to first window, once cached | 0.4–0.5 s (2.4 s the first time) | Fine |
| CPU when idle | 141 s in 32 h, about 0.1% | Fine |

## 2. Plan, in order

One commit each. They do not depend on each other.

### Step 1: stop leaking window buffers
- **Cause:** `wgpu-hal` 27.0.4 replaces `dealloc` on its Metal layer without calling the parent's (`src/metal/layer_observer.rs`). iced makes two layers per window, and each keeps a 13.7 MB buffer.
- **Change:** use iced's development version at a fixed commit, `60720274` (September 21, 2026), which uses wgpu 29. wgpu 29 no longer has this file. The latest iced release, 0.14, still uses wgpu 27, and the upstream fix for older versions (gfx-rs/wgpu#10271) was closed without being merged.
- **Why that commit:** its checks pass on every system, and it is the last one before iced started to rework how widgets are written. Later commits need changes in almost every screen.
- **Kept as before:** iced also changed the line height and the color of text fields. The app sets both to what they were.
- **Tested** in Ympactor: with the window closed, memory is 33 MB after six cycles, the same as after three. In a small program with iced 0.14 it goes from 47 to 245 MB.
- **Next:** go back to a release once iced 0.15 is out.

### Step 2: move the signed app instead of copying it
- **Cause:** `save_for_refresh` (`subscriptions.rs`) copies the staged app file by file. Nothing uses the staged one afterwards, and a retry extracts the package again.
- **Change:** `rename` it, and fall back to the copy when the two folders are on different disks (often the case on Linux). Read the name and bundle ID before the move.
- **Expected:** about 4.5 s less at the end of an install with auto-refresh, for an app of this size. A rename took 0.2 ms.
- **Tested:** a unit test covers the move and the fallback.
- **Still to check:** an install with auto-refresh, then a refresh.

### Step 3: halve the memory used to sign
- **Cause:** `write_signed_binary` (`3rdparty/apple-codesign-0.29.0/src/macho_signing.rs`) and its caller hold up to four copies of the binary.
- **Change:** size the buffer up front, write the signature over its placeholder, and return the buffer instead of copying it.
- **Tested:** 841 MB down to 441 MB. The signed files are identical to the old signer's, ad hoc and with a certificate, for universal and unsigned binaries too.
- **Also:** `register_bundle` (`signer.rs`) keeps the whole binary (192 MB) in memory during its Apple requests. It now keeps only the entitlements.

### Step 4: drop repeated Apple requests
- **Cause:** an install lists the teams three times (`DeveloperSession::new`, `run_installation`, `register_bundle`). `register_bundle` also lists all App IDs twice, although `qh_ensure_app_id` already returns the one it needs.
- **Change:** keep the teams in the session, and use the returned App ID.
- **Expected:** three fewer requests in a row, out of about 14. That is roughly 0.45 s or more, from a 0.15 s round trip measured without signing in. Refreshes repeat the same requests.
- **Still to check:** a real install and a real refresh with a free account.

### Step 5: compile the compression code for speed
- **Change:** `opt-level = 3` for `crc32fast`, `flate2`, `zip` and `zlib-rs` in the release profile, as the dev profile already has.
- **Tested:** about 20% less CPU to compress, for 14 KB more. An install only gets faster when the connection outruns the compression, about 40 MB/s.

### Step 6: delete leftover package folders
- **Cause:** Quit calls `std::process::exit` without cleaning up, and a crash does the same. This Mac has 34 `plume_stage_*` folders, 81 MB in all; one abandoned large app would leave far more.
- **Change:** at launch, delete `plume_stage_*`, `plume_mac_stage_*`, `plume_upload_*` and `plume_download_*` older than a day. The `plumesign` tool uses the same names, hence the delay.
- **Tested:** a unit test covers old, recent and unrelated files.

## 3. To measure first

- **Linux:** the tray sends a message every 32 ms (`GtkTick`), and iced rebuilds and redraws every open window after any message. From the code, that is about 30 redraws a second when nothing happens. Measure on Linux before choosing between a slower tick and a separate GTK thread.

## 4. Looked at, not worth it now

- **Parallel extraction:** 2.0 s down to 1.3 s with four threads, but we would have to handle links, permissions and unsafe paths ourselves.
- **Parallel compression:** the main binary takes 0.3 s on 8 cores, but the connection is usually the limit.
- **Hashing each file once instead of twice while signing:** probably under a second, in vendored code. Not measured on its own.
- **The tray menu rebuilt every 30 s, and the 250 ms check for the Dock:** no menu leak and no visible CPU use.
- **Threads waiting on a lock when idle:** iced's own worker threads, as designed.

## 5. Not covered

Real transfers to a phone, signing with a real Apple certificate, Apple's real response times, Windows and Linux.
