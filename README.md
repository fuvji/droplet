<div align="center">

<img src="site/public/assets/droplet-core.png" width="624" alt="Droplet 2.11.0 Core panel: thin light type over translucent gray glass, with Shield, Mace, Potion, Breach, Auto Use, and Dash.">

# droplet

**Minecraft Zero Macro** — a local, visible Windows input macro suite.

[Website](https://fuvji.github.io/droplet/) · [Downloads](https://fuvji.github.io/droplet/#download) · [Releases](https://fuvji.github.io/droplet/releases.html) · [Benchmarks](BENCHMARKS.md) · [Source](https://github.com/fuvji/droplet)

</div>

Droplet runs exact keyboard-and-mouse sequences for Minecraft Java, entirely
on your machine. It reads no game memory, makes no network calls, and ships no
telemetry. The panel and every action remain visible to ordinary screen
capture.

## Download

| Platform | Package | Size | Status |
| --- | --- | ---: | --- |
| Windows 10/11 x64 | [Portable exe](https://fuvji.github.io/droplet/downloads/droplet.exe) | 560,128 B | **Available** |
| Linux | — | — | Port not started; the core is Win32/GDI+ |
| macOS | — | — | Port not started; no Cocoa/Quartz layer |

Verify with [SHA256SUMS.txt](https://fuvji.github.io/droplet/downloads/SHA256SUMS.txt).
The single executable is unsigned. There is no MSIX/AppX, installer, or ZIP
package. No Linux `.deb`/AppImage/`.tar.gz` or macOS `.dmg`/`.zip`/`.img` is
published because those builds do not exist.

## What is in 2.12.1
- **Hold-tail order pinned (2.12.1)**:
  `hold_tails_keep_order_and_release_waits_run_last` builds the Potion release
  wait, Crystal's hold loop, and Anchor's Air loop in `ACTION_ORDER`, then
  asserts the worker's shared partition runs both active loops first, Crystal
  before Anchor, with the release wait last. The test calls
  `partition_active_tails`, the same function dispatch uses, and injects no
  input. The one-pass tail loop replaces two scans; the exe is **560,128
  bytes**, 512 B smaller than 2.12.0.
- **One ordered worker (2.12.0)**: the owners of one key no longer start a
  thread each. One worker runs every immediate sequence in `ACTION_ORDER`
  (Shield, Mace, Breach, Dash, Potion, Crystal, Anchor, Fast Use, Pearl, Totem,
  Auto Use, W-Tap, Hover inventory), so the order is real instead of a
  thread-start race. Hold continuations — Shield's stun clicks, Crystal's hold
  loop and Return restore, Anchor's Air loop, Fast Use's cadence, and the
  Potion/Pearl release waits — run after the sequences on the same worker, and
  each module keeps its busy gate from its sequence through its continuation.
  Toggle mode still latches one cadence worker per module, started in the same
  order.
- **Measured effect (2.12.0)**: Shield + Mace on `X`, with Anchor already
  there, costs one 96 KiB-reserved worker per event instead of three. A unit
  test counts dispatch workers so the one-thread-per-owner shape cannot
  return silently. A three-owner event creates two fewer threads. No latency
  claim is made.
- **Routing (2.12.0)**: the indexed decision measures 0.22 ns on this host;
  the full-owner reference scan measures 339.28 ns. That is the routing
  decision only, not an input or game-latency measurement.
- **DPI header placement (2.11.0)**: the Armed pill, minimize, and close
  subtracted scaled offsets from the logical width, so they drifted toward the
  middle of the panel at 125% and above. The right edge is scaled first and a
  unit test pins the controls at 1.0/1.25/1.5/2.0.
- **Shared triggers (2.11.0)**: one key can drive several modules. Shield and
  Mace on `X` both run, together with Anchor, which already ships on `X`. A
  module's own second binding may repeat its first, and dispatch order is fixed.
- **Leaner routing (2.11.0)**: the trigger table is a 2-byte bitmask per event
  and taps parse into a stack buffer, so the exe is 560,128 bytes.

- **Translucent aurora glass (2.10.17)**: the layered panel now composites at
  84% opacity, so the desktop reads through a smooth gray graphite wash with
  low-alpha slate, indigo, and mauve blooms. The rail is a second pane of
  glass. DWM backdrop requests were removed because they made this layered
  window opaque.
- **Thin type, no eyebrow (2.10.17)**: the `LOCAL / WINDOWS` line is gone and
  the header is one light 16 px title. All text uses Segoe UI Light (Segoe UI
  fallback) with no bold weight; dim labels were lifted so thin stems stay
  legible on gray glass.
- **Cleaner corners (2.10.17)**: the window radius grew from 12 to 18 px and
  cards use 15 px, so every tile is a real curve instead of a thick tonal
  wedge. Rows gained a pixel of breathing room; sliders and separators are
  thinner, and icon strokes scale with DPI.
- **Kept fast (2.10.17)**: the aurora is cached per surface size and copied
  into the back buffer. A first GDI+ bloom version measured 81.45 ms in the
  System readout and was replaced by the pixel backdrop, which measures
  5.32 ms for a full repaint here. No end-to-end speedup is claimed.
- **DPI corner regression (2.10.16)**: the live panel is captured at 100%,
  125%, and 150%. The PNG-level check requires all four alpha corners to be
  transparent, the corner boxes to mirror on both axes, and the straight edges
  to stay opaque. A unit test applies the same check at every scale, so a
  square corner cannot return silently.
- **Antialiased corners on the panel surface (2.10.15)**: the window now
  publishes a per-pixel alpha surface with `UpdateLayeredWindow`. All four
  18 px quarter-circles use 4×4 coverage sampling, removing the spikes and
  binary staircase that still read as a square detail around the corner.
- **Corrected corner geometry (2.10.15)**: the interim layered path put the
  right and bottom arc centres on the window edge instead of one radius inside
  it. The mirrored geometry now makes all four corners identical, and paint,
  hit testing, window sizing, and capture use the same 18 px radius.
- **Windows 10-safe silhouette (2.10.15)**: the layered surface is the visible
  clip on both Windows 10 and Windows 11; it does not depend on the Windows
  11-only DWM corner preference. The old GDI region is cleared on every DPI
  pass, so a monitor move cannot reintroduce a stair step.
- **Reset means defaults (2.10.15)**: Reset restores **Keep panel open** to its
  shipped on state instead of carrying the previous value forward. The default
  itself has been on since 2.10.9.
- **Local DWM diagnostic (2.10.15)**: `%LOCALAPPDATA%\Droplet\dwm.log` records
  the HRESULTs for DWM attributes 33, 20, and 34 plus the region clear, size,
  and DPI. It is local only and capped at 32 KiB.
- **DWM shadow follows the radius (2.10.14)**: the compositor path still asks
  DWM for `DWMWCP_ROUND` and clears the border color; the layered alpha surface
  now provides the final antialiased edge.
- **Complete rounded corners on Windows 10 (2.10.12)**: the 8 px region was
  installed with `SetWindowRgn` first on every supported Windows version.
  The 2.10.15 layered path replaces that hard clip with the antialiased mask.
- **A held 0.5 ms timer (2.10.12)**: the kernel query's `max` value is the
  finest resolution, not `min`. Droplet now requests 5,000 × 100 ns (0.5 ms)
  when the hardware supports it, records the value actually granted, and shows
  that exact value in System > Performance. A one-second guard reasserts the
  request while low latency is enabled and stops when it is switched off.
- **Anti-sleep while low latency is on (2.10.12)**: the app holds
  `ES_CONTINUOUS | ES_SYSTEM_REQUIRED` so an idle system transition cannot drop
  the timer request. Switching the feature off or exiting clears it. The
  display is not forced on, and the OS can still deny 0.5 ms on hardware that
  does not expose it.
- **Source-built provenance (2.10.12)**: the tag workflow now installs the
  pinned GNU toolchain, checks formatting, tests the release target, builds the
  exe, verifies its normalized SHA-256, attests it with GitHub build
  provenance, and publishes only that source-built artifact. Two clean builds
  in separate target directories produce the same hash.
- **Input-recording harness (2.10.12)**: `tools/input-harness.ps1` records
  Droplet's injected keyboard/mouse output with low-level hooks. It verifies
  the focus-only gate, the master gate, and an open-gate Shield sequence using
  a temporary profile. It is a local Windows test tool and is not shipped in
  the executable.
- **Final handoff polish (2.10.11)**: the source tree is rustfmt-clean, legacy
  duplicate trigger chips are normalized on load to match last-wins routing,
  and captures now come from an isolated, deterministic profile. The final
  handoff artifact was 547,840 bytes with 38 release tests.
- **Busy-safe Crystal restore (2.10.10)**: a toggle-off restore now waits for
  the Crystal re-entrancy gate instead of consuming the request while another
  Crystal action is busy. The pending request survives a busy cycle and a
  fresh Crystal cycle cancels a stale delayed restore.
- **DPI changes end slider drags (2.10.10)**: changing monitors or scale now
  clears the UI drag state along with the window drag, so the next mouse move
  cannot jump a slider using old coordinates.
- **Bindings take ownership (2.10.10)**: assigning a trigger to a key another
  trigger already owns clears the old owner, and legacy duplicate configs use
  the later module. Anchor can now use `XButton1` even though Breach ships with
  that default.
- **Every captured key is rebindable (2.10.10)**: keys without a friendly label
  are stored as `vkXX` and parsed back, instead of being captured but unusable.
- **Release consistency check (2.10.10)**: `tools/check-release.ps1` verifies
  the version, artifact size and SHA-256, test count, 624×408 captures, workflow
  hash, and local site links in one command.
- **Auto Crystal Return (2.10.9)**: the Crystal card now has a Return slot
  (`v5S3`, default `1`). A hold of at least 160 ms restores it after release;
  a latched toggle restores it once when switched off. A short single press
  deliberately leaves the current hotbar slot alone. The restore is a double
  tap of the Return binding, matching Potion and Breach.
- **DPI-correct hit testing (2.10.9)**: the panel handles `WM_DPICHANGED` and
  keeps pointer coordinates physical, matching the scaled paint rectangles.
  Hover and clicks no longer shift one row or tab at 125% or 150%. The four
  site captures were regenerated at 624×408; the capture helpers are DPI-aware.
- **Panel starts open (2.10.9)**: Keep panel open now defaults on, matching the
  legacy `vP` default and the download README.
- **Smaller binary (2.10.8)**: the one `std::process::Command` user, the
  self-destruct recycle waiter, now launches through the existing hidden
  `ShellExecuteW` path instead of linking std's process spawner. LLD plus ICF
  supplies the final link. The executable is 542,720 bytes, 55,808 smaller
  than 2.10.7 and 54,272 below the 596,992-byte target. Tests are 26 / 26.
- **Measured gating (2.10.8)**: a 60 s isolated run of 2.10.7 measured
  31.25 ms idle versus 125 ms armed CPU, with sprint-thread context switches
  at 9/s versus 126/s. The 2.10.8 build kept the same low CPU range and the
  same event-gated reads. These are short samples, not a speedup claim.
- **Event-gated armed reads (2.10.7)**: the sprint watcher checks the pulse
  deadline before cloning settings, so a held W causes at most one settings
  read per 100 ms instead of one every 8 ms. The crosshair watcher samples the
  cursor first and reads settings only on a magenta flash instead of every
  16 ms. The polling cadence and bindings are unchanged.
- **Idle poll floor (2.10.6)**: the sprint watcher parks for 100 ms while
  inactive instead of waking every 8 ms; focus and settings changes unpark it
  immediately. The armed cadence remains 8 ms. This cut scheduled idle polls
  from about 125/s to 10/s. The 2.10.6 binary was 1,536 bytes larger than
  2.10.5; the 2.10.8 size pass is separate.
- **Idle watcher gates**: the sprint and crosshair watchers cache their enable
  flags, so inactive loops skip the settings snapshot and its lock. The 8 ms /
  100 ms cadence and sprint reset behavior are unchanged.
- **Transparent brand mark**: the favicon tile is gone, and the site brand mark
  is one 27 px transparent rule with no plate, border, background, or shadow.
  The duplicate logo reset CSS is removed too.
- **Leaner presence loop**: the focus-only gate is cached in an atomic updated
  when settings publish, so the 160 ms presence loop no longer clones the
  settings snapshot or takes its lock.
- **Click-through corners**: the transparent quarter-rounds return
  `HTTRANSPARENT` instead of swallowing clicks. The center and straight edges
  still hit the panel; the layered alpha silhouette has the same 18 px radius.
- **Less redundant presence work**: once the foreground window is the verified
  game, the watcher reuses that HWND instead of resolving its process image
  every 160 ms. Presence, focus, and the cold-discovery scan are unchanged.
- **Raw corners on Windows 10 and 11**: the layered alpha surface is the
  primary silhouette, not a Windows 11-only compositor attribute. This closes
  the device-dependent incomplete-corner bug while keeping one logical radius.
- **Game detection fixed**: a visible window is no longer enough. Droplet
  resolves the owning process and accepts only `javaw.exe`, `java.exe` with a
  game signature, or `Minecraft.Windows.exe`. Browsers, Discord, editors, and
  the launcher are rejected. Two samples are required before the badge says
  **Game detected**.
- **Anchor ported from Hydrogen**: the literal `A6` order is kept: select
  Anchor, right-click, 37–43 ms, right-click, Glowstone, 37–43 ms, double
  Totem tap, configured wait, right-click. Anchor sliders expose **47–97 /
  53–103 ms** and ship at **47/53**. The **Air loop** switch restores Hydrogen's
  held-repeat behavior.
- **One portable exe**: MSIX/AppX, installer, and ZIP packaging are gone. The
  release is a single unsigned `droplet.exe` plus checksums.
- **18 px shared corner**: paint, layered alpha surface, hit test, and capture
  mask agree on the radius. There is no top accent strip or painted rim.
- **Independent sliders and knob switches** remain from 2.9.2.
- **No unrestricted-speed mode**. Other modules keep their configured delays;
  the game tick and Windows scheduling remain the real boundary.
- **Sticky hide**, same-frame Dash/Shield/Pearl input, the prebuilt trigger
  index, and the Self-destruct action are unchanged.

## GUI

![Droplet 2.11.0 System panel](site/public/assets/droplet-system.png)

The panel is a native 624×408 acrylic surface at 84% opacity. One 18 px radius
paints and clips the window; a supersampled layered alpha mask supplies the
rounded edge on every supported Windows version, and there is no outer stroke
or top accent line. The gray aurora wash and its three blooms sit behind the
cards, and the rail is a second pane of glass. Painting is event-driven; an idle panel does not schedule animation
frames.
Binding and slot chips borrow their labels instead of allocating a `String` per
chip per frame.

## Modules

| Module | Sequence | Mode |
| --- | --- | --- |
| Anchor | Hydrogen A6: anchor, click, fixed settle, click, glowstone, totem, detonate; 47–97 / 53–103 ms | one-shot / Air loop |
| Auto Crystal | Obsidian, then crystal; Return slot 1 after a hold or toggle-off | one-shot / toggle |
| Mace | Settled swap and hit | one-shot / toggle |
| Shield | Axe select and hit in one batch; optional held stun | one-shot / toggle |
| Dash | Spear select, hit, restore; 50/100/150 ms cooldown | one-shot / toggle |
| Breach | Mace swap and return | one-shot / toggle |
| Potion | Two-slot drink and return | one-shot / toggle |
| Pearl | Pearl select and throw in one batch, then catch | one-shot / toggle |
| Hover Totem | Totem swap watcher | watcher |
| Fast Use | Bounded held right-click cadence | one-shot / toggle |
| Auto Use | Use an item, swap back | one-shot / toggle |
| W-Tap | S-Tap default, 132–148 ms | per-click |
| Sprint | One tap every 100 ms while physical W is held | bounded watcher |
| Ghost Click | Small local click offset, 1–12 px | per-click |
| Hover inventory | Peek without leaving combat | one-shot |

## Performance, without fairy tales

| Path | Time per lookup | Method |
| --- | ---: | --- |
| Full-owner scan | 339.28 ns | Hash and scan up to 24 binding strings, accumulating every owner |
| Pre-indexed route | 0.22 ns | One array read from a prebuilt table |
| Routing reduction | not claimed | The ratio is a routing microbenchmark, not input latency |

This is a **routing microbenchmark**, not end-to-end input latency, game-tick
latency, or hit registration. Minecraft observes input on a 50 ms tick; Windows
and the device path add their own scheduling. “Zero” in the product name is a
name, not a latency claim. Details and reproduction:
[BENCHMARKS.md](BENCHMARKS.md).

## Verify

- `cargo test --release`: **46 / 46**.
- Portable executable: **560,128 bytes**,
  `a622c95d20c38f10e8caeef12549dd4dbe2858e0d34bd9130f2cd2dd29b84ca9`.
- Distribution: one direct `droplet.exe`; no MSIX/AppX, installer, or ZIP.
- Four native 624×408 captures in `site/public/assets/`, captured from the
  2.11.0 build with the layered alpha mask as their silhouette. The panel did
  not change in 2.12.1, so they were not regenerated.
- DPI evidence: 624×408, 780×510, and 936×612 captures in
  `site/public/assets/dpi/`; the checker validates their corner alpha.
- No live Minecraft client is available here. The no-game footer was verified
  from the 2.11.0 capture; live Anchor placement, Crystal Return injection,
  Java/Bedrock positive detection, and hit registration remain unverified in
  game. The input harness recorder now pumps `GetMessage` directly, but its
  Shield case still intermittently records no output here; a separate low-level
  probe has observed Droplet emit `h` down/up plus left click down/up. That
  official check is reported as unresolved, not passed.

## Deliberate boundaries

Droplet is local and visible by design.

- No game-memory reads or writes.
- No network calls, telemetry, analytics, or silent auto-updater.
- No streamproof/capture-evasion mode, process hiding, scan evasion, log
  erasure, anti-cheat bypass, or input-device disguise.
- No zero-latency, “quantum speed”, “100% raw speed”, or “no restriction”
  claim. Droplet removes its own avoidable routing and redundant sleeps; it
  cannot remove the game loop, device path, or OS scheduler.
- The focus and master gates stop every macro when they are not satisfied.
- The portable exe is unsigned; SmartScreen may warn.
- Windows only for now. Linux and macOS require a real platform port, not a
  renamed archive.

## Build

```bash
rustup target add x86_64-pc-windows-gnu
cargo test --release
cargo build --release
```

The release is the single file at
`target/x86_64-pc-windows-gnu/release/droplet.exe`. Copy it to
`apps/droplet/droplet.exe` and `site/public/downloads/droplet.exe`. There is no
MSIX/AppX or installer step. See [DEVELOPING.md](DEVELOPING.md).

## Repository map

| Path | Contents |
| --- | --- |
| `src/` | Win32 shell, GDI+ paint, input hooks, macro modules, settings |
| `site/public/` | Static product site, release ledger, downloads, captures |
| `releases/` | Detailed per-version release notes |
| `docs/` | Combat-lab notes, AI boundaries, portable Obsidian vault |
| `.github/workflows/` | Tag-driven Windows release pipeline |
| `scripts/`, `tools/` | Captures, local preview, and release helpers |

The site uses one local script for OS detection on the download page. It sends
nothing and stores nothing. There are no third-party scripts, fonts, analytics,
or ad clients.

## Founder

Designed and built by [@epufk](https://github.com/epufk).

Not an official Minecraft product. Not approved by or associated with Mojang or
Microsoft. Minecraft is a trademark of Mojang Synergies AB.

## License

Proprietary. The source is public for inspection; public availability is not an
open-source grant. See [LICENSE](LICENSE).
