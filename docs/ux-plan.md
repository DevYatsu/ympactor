# Impactor UI/UX overhaul plan

Scope: `apps/plumeimpactor` (iced 0.14 desktop GUI). `plumesign` CLI is out of scope.

Goal: someone who has never sideloaded before can open Impactor, understand what every screen and button does, and get an app onto their iPhone without guessing. An Apple account is required before the app can be used.

---

## 1. What is wrong today

### 1.1 No onboarding, and no account up front
- The app opens straight to a drop zone (`screen/general.rs:82`). Nothing says what Impactor does, that an Apple ID is needed, or that a device must be connected and trusted.
- The account requirement shows up late. After the user picks an IPA, sets options and clicks Install, a separate login window pops up (`screen/mod.rs:748-762`). That OS window can open behind the main one.
- The login screen's email placeholder is a real person's address, `claration@riseup.net` (`windows/login_window.rs:845`). Users read it as a prefilled value or wonder whose address it is.

### 1.2 Buttons and options nobody can decode
| Where | Control | Problem |
|---|---|---|
| Installer | App icon (`package.rs:620-671`) | Clicking it sets a custom icon, and clicking again clears it. Nothing on screen says so. An emoji placeholder (`⏳`) sits behind the image. |
| Installer | "Only Register Main Bundle" | Jargon. Its real effect (skips extensions, saves App IDs on free accounts, unlocks custom entitlements) is not stated anywhere. |
| Installer | Entitlements row | The +/- buttons are disabled until another checkbox is ticked. The hint for that is an 11px line under the row. |
| Installer | "Auto Refresh [BETA]" | Doesn't say what gets refreshed or why. The real reason is that free certificates expire after 7 days. |
| Installer | "Signing: Apple ID / Adhoc / No Modify" | No description of each mode or of when it would fail. |
| Installer | "Mode: Install / Export" | Doesn't say that Export writes an .ipa file and needs no device. |
| Installer | Install button (`package.rs:555-577`) | Disabled when no device is connected, and nothing says why. |
| Installer | Tweak/Bundle pickers | No explanation of what a tweak or bundle is, or which file types are accepted. |
| Utilities | "Trust Device", "Install Pairing", "Use Remote Pairing (17.4+)" | None of these is explained, and neither is what a pairing file is for. |
| Settings | "Reset Anisette Data" (`settings.rs:95`) | Deletes `state.plist` instantly, with no explanation, no confirmation and no feedback. |
| Settings | "Export P12" (`mod.rs:643-660`) | Gives no feedback. Errors are swallowed (`let _ =`). It doesn't say what a .p12 is for. |
| Settings | Account list | Selection is shown with a `[✓]` / `[ ]` text prefix. The team picker only loads when it is opened. |
| Home | Star / Donate | Both use the same star icon. |

### 1.3 Silent failures and missing feedback
- An invalid or corrupt IPA is ignored without a message, because the `Package::new` error is dropped (`general.rs:52`, `general.rs:62`).
- Dragging a file over the window gives no visual feedback. `FilesHovered` is emitted, but `GeneralScreen` has no state to render it.
- A failed team fetch becomes an empty list (`mod.rs:685`).
- Remove Account, Forget App (deletes files, `mod.rs:860-898`) and Reset Anisette all run without confirmation.
- Errors during install open a native `rfd` dialog from a background thread (`progress.rs:31-38`). The screen meanwhile shows `-1% – Error: ...`.
- The progress screen always says "Installing application", even in Export mode (`progress.rs:106`).
- Success is the word "Finished!". The user isn't told what to do next on the iPhone: trust the developer profile, and know the app expires in 7 days.

### 1.4 Navigation inconsistencies
- Settings and Utilities use a back chevron in the top bar. Installer and Progress use a Back button at the bottom.
- Utilities is reached from a bottom button on Home, and Settings from a gear icon. Nothing shows where the user is.
- macOS devices show up in the device picker even though Utilities says they are unsupported (`utilties.rs:365`).

### 1.5 Visual and accessibility issues
- Base text is 12px (`appearance/mod.rs:15`) in a monospace font throughout, and labels go down to 11px. This is below the 14-16px body guideline.
- The "Drag & drop" hint is white at 30% alpha on `#282021`, about 2.3:1 contrast. The minimum is 4.5:1.
- The window is fixed at 575x475 and can't be resized (`defaults.rs:39-41`), so larger text or translations can't fit.
- Some strings bypass i18n and stay English in every locale:
  - "No Device" (`mod.rs:1023`)
  - the certificate-reset dialog (`mod.rs:1064-1075`)
  - every progress step (`subscriptions.rs:294-481`)
  - "No tweaks added", "No entitlements file", "No icon"
  - file-dialog titles (`package.rs`)
  - tray items "Open", "Refresh Now", "Forget App"
  - login validation errors
  - the `SignerMode` / `SignerInstallMode` `Display` impls

### 1.6 Bugs found while reading
- **Team picker placeholder is inverted** (`settings.rs:162-168`). It shows "Select team..." while loading and "Loading teams..." when idle.
- **Unsupported macOS devices are selectable** as install targets.

---

## 2. Target user flow

```text
Launch
  └─ no account stored? ──yes──► Onboarding (blocking)
  │                               1. Welcome: what Impactor does, why an Apple ID is needed
  │                               2. Sign in (in-app, not a separate window)
  │                               3. Two-factor code (SMS fallback)
  │                               4. Team picker (skipped automatically if only one team)
  │                               5. Connect device: USB → unlock → tap "Trust" (skippable)
  │                               ▼
  └─ account stored ─────────► Home
                                 ├─ status bar: [account · team]  [device · ready/untrusted/none]
                                 ├─ drop zone / "Choose app (.ipa)"
                                 └─ nav: Home · Device tools · Settings
Home ─► Installer (Basic visible, Advanced collapsed) ─► Progress (step list) ─► Result
                                                                                  ├─ success: next steps on iPhone
                                                                                  └─ failure: cause + Retry / Back / Copy error
```

Gate rules:
- In `Impactor::new` (`mod.rs:241`), if `store.selected_account().is_none()`, start on `ImpactorScreen::Onboarding`. Home, Installer and Utilities can't be reached until sign-in succeeds.
- If the app is launched with "start in tray" and no account exists, open the window anyway. A tray-only app with no account does nothing.
- Removing the last account in Settings shows a confirmation ("You will be returned to setup") and then goes back to Onboarding.
- If a stored session has expired, which surfaces at "Ensuring account is valid" (`subscriptions.rs:302`), send the user to an inline re-sign-in sheet and continue the install afterwards, instead of showing a raw error.
- The Adhoc and No-Modify signing modes stay available after onboarding, under Installer > Advanced.

---

## 3. Work plan (one PR per phase, in order)

### Phase 0: Bugs and i18n hygiene (small, low risk)
1. Fix the inverted team placeholder (`settings.rs:162-168`).
2. Replace the email placeholder with a neutral `name@example.com`.
3. Move every hard-coded string from 1.5 into `locales/en.toml`. The other 14 locales fall back to `en` (`main.rs:3`), so translation doesn't block this.
4. Filter `is_mac` devices out of the picker, or show them disabled with a "not supported" suffix.

Done when: `cargo check -p plumeimpactor` passes and switching to a non-English locale leaves no English strings in the paths above (other than fallback keys).

### Phase 1: Shared UI building blocks (DRY, needed by every later phase)
Add these to `appearance/` or a new `screen/components.rs`:
- **`confirm_dialog(title, body, confirm_label, destructive)`**, generalized from `view_certificate_reset_prompt` (`mod.rs:1058`). It becomes the only modal used for destructive actions.
- **`toast` / inline banner** (success, info, error) with auto-dismiss, stored as `Option<Banner>` on `Impactor`. Replaces silent success and the threaded `rfd` error dialogs.
- **`help(text)`**: a small "?" icon wrapped in `iced::widget::tooltip`, placed next to any label that needs explaining.
- **`field(label, helper, control)`**: label above, control in the middle, helper text below. Use it for every Installer and Settings input.
- **`section(title, collapsible)`** for grouping and progressive disclosure.
- **`LoginForm`**: extract the state, `update` and `view` from `login_window.rs` so they no longer depend on `window::Id`. Onboarding embeds it, and Settings > Add account shows it as an in-app sheet (overlay via `stack!`). The separate OS window is then deleted (KISS: one way to sign in, which also can't hide behind the main window).

### Phase 2: Onboarding and the account gate
1. Add `ImpactorScreen::Onboarding(onboarding::OnboardingScreen)` with steps `Welcome → SignIn → TwoFactor → Team → Device`.
2. Welcome copy (new keys in `en.toml`):
   - "Impactor signs and installs iOS apps onto your iPhone or iPad."
   - "It needs an Apple ID. A free account works. Apple uses it to issue a signing certificate. Your password is sent only to Apple."
   - "Apps signed with a free account expire after 7 days. Impactor can refresh them automatically."
3. Sign-in step: `LoginForm` with visible labels, a show-password toggle, the error shown under the field it relates to, and a spinner on the primary button.
4. Team step: fetch teams automatically after sign-in. With one team, select it and skip the step. With several, show radio rows labelled "Personal Team (free)" or the team name.
5. Device step: live device status with a 3-item checklist (plugged in, unlocked, "Trust This Computer" accepted) and a "Trust now" button that calls `device.pair()`. Offer "Skip for now", since Export doesn't need a device.
6. Gate logic as described in section 2. Hide the top-bar nav during onboarding and show a step indicator instead ("Step 2 of 4").

Done when: launching with an empty data dir (`XDG_CONFIG_HOME=$(mktemp -d)`) lands on Welcome, Home can't be reached until sign-in succeeds, and removing the last account returns to Welcome.

### Phase 3: Home and navigation
1. Persistent top bar:
   - left: segmented nav **Home · Device tools · Settings**, with the current one highlighted;
   - right: device picker plus an **account chip** showing email and team that opens Settings.

   This replaces the gear and back-chevron mix (`mod.rs:1017-1056`).
2. Rename "Utilities" to "Device tools", which says what it is.
3. Home:
   - a drop zone with a hover state (store `is_hovering` in `GeneralScreen` so `FilesHovered`/`FilesHoveredLeft` change the border and text);
   - a primary button "Choose app (.ipa / .tipa)";
   - an error banner when a file can't be read ("This file isn't a valid IPA: <reason>");
   - a readiness line under the drop zone: "Ready to install on iPhone 15" or "No device connected: you can still export".
4. Footer: a heart icon for Donate (add the glyph to `plume_icons.ttf` or use text) and a star for GitHub, both styled as secondary links.

### Phase 4: Installer clarity
1. Split the screen into three sections:
   - **App**: icon, name, bundle ID, version.
   - **Features**: the force-* toggles.
   - **Advanced**, collapsed by default: tweaks, bundles, entitlements, signing mode, register-main-only, ElleKit, Liquid Glass.
2. Icon: render it as a framed tile with the caption "Change icon" and, when a custom icon is set, a separate "Reset" link. Remove the hidden toggle on click and the emoji.
3. Rename controls and add helper text (all in `en.toml`):

   | Current | New label | Helper text |
   |---|---|---|
   | Only Register Main Bundle | Register only the main app | Skips app extensions. Uses fewer App IDs on free accounts (limit: 10 per week). Required for custom entitlements. |
   | Auto Refresh [BETA] | Keep app signed (beta) | Re-signs the app before the 7-day expiry while this computer and the device are reachable. |
   | Support older versions (7+) | Allow older iOS versions | Lowers the minimum iOS version so the app can install on older devices. It may still crash there. |
   | Signing: Apple ID | Sign with my Apple ID | Recommended. Works on any non-jailbroken device. |
   | Signing: Adhoc | Ad-hoc signature | Jailbroken devices or TrollStore only. |
   | Signing: No Modify | Keep original signature | Use only if the IPA is already signed for this device. |
   | Mode: Install / Export | Install to device / Save as .ipa | Export needs no device. |
   | Replace Substrate with ElleKit | (same) | Only relevant for apps with injected tweaks. |

4. Entitlements: when the row is disabled, show the reason in place ("Turn on 'Register only the main app' to use custom entitlements") instead of greying it out silently.
5. Validate the bundle ID inline (reverse-DNS, no spaces) and disable Install with the reason shown under the field.
6. Primary button:
   - the label states the action and target: "Install on <device>" or "Save .ipa…";
   - when it's disabled, a one-line reason sits directly above it ("Connect a device to install, or switch to Save as .ipa").
7. Empty states: "No tweaks added. Tweaks are .deb or .dylib files that modify the app." with the accepted extensions in the file dialog title.

### Phase 5: Progress, results and error recovery
1. Replace the `(String, i32)` channel (`mod.rs:1159`, `subscriptions.rs:288`) with a typed `InstallEvent` enum: `Step(InstallStep)`, `Progress(u8)`, `Done(Outcome)` and `Failed(InstallError)`. This keeps the strings out of the worker and makes them translatable, a separation of concerns.
2. Show a step list with state icons (pending, running, done, failed): Prepare → Verify account → Register device → Extract → Sign → Install/Save. The title depends on the mode: "Installing <app> on <device>" or "Exporting <app>".
3. Failure screen, shown inline instead of in an `rfd` popup:
   - plain-language cause, using a small mapper from known errors (session expired, device locked, App ID limit reached, certificate limit, device disconnected) to a message and an action;
   - buttons: **Retry**, **Back to options**, **Copy error details**;
   - an expired session opens the sign-in sheet (see the gate rules).
4. Success screen:
   - "<App> is on your <device>."
   - Next steps for Apple ID signing: "On first launch, open Settings › General › VPN & Device Management and trust your Apple ID."
   - Expiry: "Expires on <date>." plus whether auto refresh is on.
   - Buttons: **Install another app** and **Done**.
5. Export success: show the saved path and a "Show in folder" button.
6. While installing: keep Back disabled and add a "Don't disconnect the device" note beside the bar, not in the title.

### Phase 6: Settings and Device tools
**Settings** gets three sections:
- **Apple account**
  - radio rows instead of `[✓]` text;
  - the team picker loads as soon as an account is selected;
  - fetch errors appear as an inline banner with Retry;
  - "Add account" opens the in-app sheet;
  - "Remove" asks for confirmation.
- **Certificate**
  - "Export signing certificate (.p12)", with the helper text "Use your certificate in other signing apps (e.g. Feather).";
  - shows a success toast with the path, or an error banner, and states the password if one is set.
- **App**: launch on startup, language.
- **Troubleshooting**
  - "Reset Anisette data", with the helper text "Fixes repeated login or 'device not recognized' errors. You may need to sign in again.";
  - confirmation dialog, then a success toast.

**Device tools:**
- A device card with name, UDID (copy button), connection type, and pairing status.
- "Trust this computer", with the helper text "Creates a pairing so Impactor can talk to the device. Accept the prompt on the iPhone."
- "Pairing files" section: "Some apps (SideStore, StikDebug, etc.) need a pairing file to connect to the device without a computer." One row per supported app with an "Install pairing file" button and an inline status.
- Remote pairing toggle with the helper text "Use for iOS 17.4+ apps that connect over Wi-Fi."
- Empty states: no device (with the Connect checklist from onboarding) and "No supported apps found on this device."
- Tray "Forget App" asks for confirmation first, because it deletes the stored copy.

### Phase 7: Visual and accessibility pass
1. Raise the base text size from 12 to 14px and the minimum label size from 11 to 12px. Headings: 18/16px.
2. Make the window resizable with a minimum size of 640x520 and wrap long content in `scrollable`.
3. Contrast: the drag hint and all secondary text use `palette.text` at ≥ 70% alpha. Check the error red and success green against `#282021` (target ≥ 4.5:1).
4. Disabled states: lower opacity and show an explanation (Phase 4). Never rely on greying out alone.
5. Keyboard: Tab order follows the visual order, Enter submits the primary action on every form, and Esc closes sheets and dialogs. The Tab handling already exists (`mod.rs:945`); extend it to Esc.
6. Errors are text plus colour plus icon, never colour alone.

---

## 4. Decisions for you

1. **Hard gate or gate with an escape hatch.** The plan uses a hard gate, as requested. The trade-off: ad-hoc/TrollStore users who never need an Apple ID would be locked out. An alternative is a small "I only use ad-hoc signing" link on Welcome that skips onboarding and hides Apple-ID features. Recommendation: hard gate now, and add the link only if users ask.
2. **In-app login sheet instead of a separate window.** Recommended (KISS, no hidden window). The cost is a refactor of `login_window.rs` into `LoginForm`.
3. **Font.** Keep Hack (monospace) everywhere, or use a proportional UI font for body text and keep Hack for UDIDs and bundle IDs. Recommendation: proportional for body, which reads better at small sizes. This adds one font file to the binary.

## 5. Verification per phase
- Compile: `cargo check -p plumeimpactor` and `cargo clippy -p plumeimpactor`.
- First run: `XDG_CONFIG_HOME=$(mktemp -d) cargo run -p plumeimpactor` must land on onboarding.
- Manual scripts, each run on every PR that touches the flow:
  1. fresh install, then sign in with 2FA, then install to a device;
  2. no device, then Export;
  3. invalid IPA dropped, which must show an error banner;
  4. expired session during install, which must open the re-sign-in sheet;
  5. remove the last account, which must return to Welcome;
  6. switch to `fr` and check that no English remains on the touched screens.
- There are no GUI tests in the repo today. Phase 5's error mapper and Phase 4's bundle-ID validator are pure functions, so they get unit tests.
