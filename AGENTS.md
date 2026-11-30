# Agent Instructions

## Building

- Native libraries come from the Nix dev shell: run commands as `nix develop -c <command>`.
- Lint: `nix develop -c cargo clippy --workspace --all-targets`. Panics, `as` casts, indexing and
  unchecked arithmetic are denied for shipped code (`Cargo.toml`); tests may assert (`clippy.toml`).
- Format check: `cargo fmt --all --check`. Tests: `nix develop -c cargo test --workspace`.
- Run: `nix develop -c cargo run`. Under WSLg, use `WAYLAND_DISPLAY= cargo run` to force X11:
  gpui 0.2.2 panics on WSLg's Wayland compositor (`UnsupportedVersion`).
- Hardware OpenGL under WSL: export `MESA_D3D12_DEFAULT_ADAPTER_NAME=<GPU vendor, e.g. NVIDIA>`
  before `nix develop`; without it the viewport falls back to llvmpipe (software, ~5 fps).
- Viewport benchmark (no UI): `cargo run --release -p renderer --example readback_bench`.
  In the app, `LITE_EDIT_PLATE_CONTINUOUS=1` and `LITE_EDIT_PLATE_SIZE=WxH` print plate timings.
- `libc` is pinned below 0.2.190 in `Cargo.toml` because gpui's `xattr` dependency needs
  `libc::ENOATTR`. Remove the pin only once gpui no longer depends on `xattr` 0.2.

## Workspace

The GPUI app is the root crate (`src/`). Headless crates live in `crates/`; only the root crate
depends on GPUI. See each crate's `lib.rs` doc line for its responsibility. `unsafe` code (GL and
EGL calls) belongs in `crates/renderer` only, each block with a `// SAFETY:` comment.

## UI / Design

Before creating or changing any UI (views, layout, colours, fonts, icons, theming, settings screens,
GPUI elements), read [DESIGN.md](./DESIGN.md) and follow it. It is binding: the layout regions,
theme tokens, anti-patterns, and GPUI implementation rules all live there.
