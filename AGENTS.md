# Droplet — agent instructions

Read this before changing the project. Droplet is a proprietary, public-source
Windows application for local keyboard-and-mouse macros. Keep it small, honest,
and visibly local.

## Build and verify

```bash
cargo test --release
cargo build --release
```

The release uses fat LTO, one codegen unit, panic-abort, stripped symbols, and
the `x86_64-pc-windows-gnu` target from `.cargo/config.toml`. The output is the
single portable executable `apps/droplet/droplet.exe`. There is no MSIX/AppX,
installer, or signing step.

The site is static in `site/public/`; preview it with `tools/serve-site.ps1` and
publish the directory to `gh-pages`.

Before claiming a release is done, run the tests, rebuild the exe, regenerate
the four captures, check the site, and record the new SHA-256 value. Never claim
a speedup without a measurement.

## Release everywhere

Every build that ships must leave the crate, the docs, the vault, and the site
agreeing. One pass, in order:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools/release-everywhere.ps1
```

It runs formatting, `cargo test --release --locked`, the reproducible
`tools/build-release.ps1`, copies the exe to `apps/droplet/` and
`site/public/downloads/`, rewrites `SHA256SUMS.txt`, and then runs
`tools/check-release.ps1`.

These surfaces must all carry the same version, size, hash, and test count:

- `Cargo.toml`, `Cargo.lock`
- `README.md`, `BENCHMARKS.md`, `CHANGELOG.md`, `DEVELOPING.md`
- `docs/vault/droplet.md`, `performance.md`, `release.md`
- `site/README.md`, `site/public/index.html`, `releases.html`, `sponsors.html`,
  `llms.txt`, `downloads/README.txt`, `downloads/SHA256SUMS.txt`
- `releases/v<version>.md`

The checker names whichever surface is stale; update it and rerun instead of
editing the check. Pass `-Captures` when the panel changed. `-Tag`, `-Push`,
and `-PublishSite` are the only off-machine steps and are never implied by a
build.

## Product boundaries

- No game-memory reads or writes.
- No network calls, telemetry, analytics, silent auto-updater, or runtime
  downloader.
- No streamproof/capture-evasion mode, process hiding, scan evasion, log
  erasure, anti-cheat bypass, input-device disguise, or privilege escalation.
- No zero-latency, “quantum speed”, or “100% no restriction” claim.
- No Linux/macOS package until a real platform port exists.
- “Minecraft Zero Macro” is a product name, not a latency promise.

If a request conflicts with these boundaries, refuse the conflicting part and
continue with the legitimate work. Do not implement evasion behind a hidden
flag.

## UI rules

- One logical `CORNER_RADIUS` across paint, window region, and capture mask.
- Event-driven paint; no idle animation timer.
- Navigation icons are original GDI+ line art with transparent backgrounds.
  No Mojang textures.
- No module glyphs and no per-card outlines. Module cards are one surface with
  a title and the 28×16 sliding knob switch; no outer rim or top accent line;
  warm white on graphite.
- Keep the panel at 624×408 logical pixels unless the layout is reworked and
  recaptured.

## Site rules

- Canonical origin is `https://fuvji.github.io/droplet/`.
- No third-party scripts, fonts, analytics, cookies, or ad clients.
- One local script (`downloads.js`) may detect the OS for download cards.
- Keep Linux/macOS download cards honest: a port is tracked, not shipped.
- Include real download links, SHA-256 checksums, and a release ledger.
- Credit the founder, `@epufk`.

See `docs/vault/` for the portable knowledge graph and `releases/` for the
detailed per-version notes.
