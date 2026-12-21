# Impactor redesign and auto-refresh plan

GUI: `apps/plumeimpactor` (iced 0.14). Store: `crates/plume_store`. Builds with `cargo build -p plumeimpactor`.

## Goals

1. A full UI redesign: a larger window, a sidebar layout, a shared component set, and no clipped or overlapping content.
2. Auto re-sign: apps refresh in the background before their certificate expires (7 days on free accounts). This must be reliable, visible, and on by default.
3. More features that make sideloading less painful (section 4).

## 1. Design system (`appearance/`, `screen/components.rs`)

Tokens in `appearance/mod.rs`. Keep the existing constants; add these:

| Token | Value |
|---|---|
| `SPACE_XS` / `S` / `M` / `L` / `XL` | 4 / 8 / 12 / 16 / 24 |
| `RADIUS_S` / `M` / `L` | 4 / 6 / 10 |
| `FONT_CAPTION` / `BODY` / `SUBHEAD` / `TITLE` | 12 / 14 / 16 / 22 |
| `SIDEBAR_WIDTH` | 208 |
| `CONTENT_MAX_WIDTH` | 760 |

Colors come from the theme palette only, plus the existing danger colour. Surfaces are background mixed with text at 3% (card) and 6% (sidebar). Borders are text at 10% alpha. Muted text is text at 65% alpha.

Components in `components.rs`, all generic over the message type:

- `page(title, subtitle: Option, actions: Vec<Element>, body)`: the header row (title left, actions right), then the body. Includes the vertical scrollable with `SCROLLBAR_GUTTER`, content padding `XL`, and width capped at `CONTENT_MAX_WIDTH`, centered.
- `card(content)`: surface background, 1px border, `RADIUS_L`, padding `L`.
- `section(title, content)`: a small muted caption title above a card.
- `list_row(leading: Option<Element>, title, subtitle: Option, trailing: Option<Element>)`: min height 48, used inside cards, with a thin divider between rows (`list(rows)` helper).
- `status_pill(StatusKind::{Ok, Warning, Danger, Neutral, Info}, label)`: rounded, tinted background at 15% plus coloured text, caption size.
- `empty_state(icon, title, body, action: Option<Element>)`: centered.
- `nav_item(icon, label, selected, badge: Option<u32>, msg)`: sidebar entry, 36px tall, `RADIUS_M`. Selected: primary at 14% background with primary text. Hover: text at 6%.
- Keep `copyable_error`, `banner_view` and `modal`; restyle them to the tokens.

## 2. App shell (`screen/mod.rs`, `defaults.rs`)

- Window: default 980x660, minimum 780x540.
- Layout: `row![sidebar, content]`.
  - The sidebar is fixed at `SIDEBAR_WIDTH` and full height, on the sidebar surface. On macOS it has 28px of top space for the traffic lights.
  - Sidebar contents, top to bottom:
    - App name (subhead).
    - Nav: Install, My Apps (badge = apps expiring within 24h or in error), Devices, Settings.
    - Spacer.
    - Device picker (full width).
    - Account row (email, muted caption, truncated).
  - The content area takes the remaining width. The banner sits at the top of the content area, not over the sidebar.
- Onboarding keeps its full-window centered layout with no sidebar.
- Nav is disabled while an install is running (as it is today).
- Keyboard shortcuts:
  - Cmd/Ctrl+1..4 switch screens.
  - Cmd/Ctrl+O opens an IPA.
  - Cmd/Ctrl+, opens Settings.
- Rendering fixes:
  - No `Fill` height inside a scrollable.
  - Every screen goes through `page()`, so it scrolls instead of clipping.
  - Long text such as bundle IDs and paths wraps or is truncated.

## 3. Auto re-sign (`refresh.rs`, `crates/plume_store/src/refresh.rs`, `subscriptions.rs`)

Today: the install option is off by default. The daemon checks every 3 minutes and refreshes at expiry minus 3 days. Problems:

- `update_refresh_schedule` saves a clone of the store loaded at the start of the cycle. A second app refreshed in the same cycle overwrites the first app's new schedule, so that app refreshes again.
- Failures retry every 3 minutes forever and send a notification each time.
- Nothing shows the user an app's state, its expiry date or its last error.
- A newly connected device waits up to 3 minutes.

Changes:

- New `RefreshApp` fields, all `#[serde(default)]` so old `accounts.json` files still load:
  - `expires_at: Option<DateTime<Utc>>`
  - `last_refreshed: Option<DateTime<Utc>>`
  - `last_error: Option<String>`
  - `failure_count: u32`
  - `next_attempt: Option<DateTime<Utc>>`
  - `enabled: bool`, defaulting to true via a `default_true` fn
- Store helper `update_refresh_app(udid, path, FnOnce(&mut RefreshApp))`. Callers reload the store from disk, mutate, and save, so writes never come from a stale copy.
- Daemon:
  - An app is due when `enabled && scheduled_refresh <= now && next_attempt.map_or(true, |t| t <= now)`.
  - On success, set `expires_at` and `last_refreshed`, clear the error, and set `failure_count` to 0.
  - On failure, record `last_error`, increment `failure_count`, and back off with `next_attempt = now + [5m, 15m, 1h, 3h, 6h][min(count-1, 4)]`. Notify only on the first failure of a streak.
- Expiry warning: if an app expires within 24h and its device is not connected, send one notification per app per day saying "connect <device> to refresh <app>". Track this in memory.
- Fast start: the daemon wakes every 5s, cheaply. It runs a full check every 3 minutes, or immediately when a UDID that is due appears in `connected_devices`.
- Install:
  - The GUI's default `options.refresh` is true.
  - Set `expires_at` when saving for refresh.
  - When replacing an existing entry with the same bundle ID, delete the old `refresh_store` copy.
- Forget app / remove account: delete that app's `refresh_store` directory.

## 4. Extra features (ranked)

1. **My Apps screen** (`screen/apps.rs`, new). Apps are grouped by device. Each row shows:
   - Icon placeholder, name, bundle ID (mono, caption).
   - Status pill: Active / Expires soon (<48h) / Expired / Refresh failed / Paused.
   - "Expires in 3d 4h" and "Next refresh in ...".
   - Actions: Refresh now, Pause/Resume (toggles `enabled`), Forget.
   - Expandable last error (`copyable_error`).
   - Empty state with an "Install an app" action.
2. **Launch-at-login nudge** on My Apps, shown when auto-refresh apps exist and launch at login is off: an info card with an "Enable" button. Background refresh only works while Impactor runs.
3. **Free account limit hint**: on a free team with more than 3 active apps on one device, show a warning that Apple allows only 3 sideloaded apps per device.
4. **Install flow**:
   - The drop zone, then an app summary card (name, version, bundle ID, size).
   - Options grouped in cards.
   - A primary "Install on <device>" button pinned at the bottom.
   - Progress as a step list with a progress bar.
   - The success screen links to My Apps.
5. **Devices screen**: a device card (name, iOS version, connection USB/Wi-Fi, UDID copyable) and the existing tools as `list_row`s with trailing buttons.
6. **Settings**: sections for Account, Signing certificate, App (language, launch at login), Troubleshooting, About (version, links).

## 5. Execution

- Phase 1, in parallel (separate files):
  - Agent A: section 3, the engine. Files: `refresh.rs`, `crates/plume_store/src/{refresh,store}.rs`, the refresh part of `subscriptions.rs`, and the default in `screen/package.rs`.
  - Agent B: sections 1 and 2. Files: `appearance/*`, `components.rs`, `defaults.rs`, `screen/mod.rs`, plus a stub `screen/apps.rs`.
- Phase 2, in parallel, after phase 1:
  - Agent C: install flow (`general.rs`, `package.rs`, `progress.rs`).
  - Agent D: My Apps (`apps.rs` and its wiring in `mod.rs`, `tray.rs`).
  - Agent E: Devices, Settings and Onboarding restyle (`utilties.rs`, `settings.rs`, `onboarding.rs`).
- Phase 3:
  - Agent F: translates every new key into all 15 locales.
  - Then review, build, tests and screenshots.
- Rules for every agent:
  - New user-facing strings go through `t!()` with keys added to `locales/en.toml` only.
  - No em dashes in strings.
  - `cargo build -p plumeimpactor` must pass with no new warnings in `plumeimpactor`.
