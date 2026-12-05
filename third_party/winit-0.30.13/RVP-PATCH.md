# winit 0.30.13 — rvp patch

Unmodified crates.io winit 0.30.13 (Apache-2.0, see `LICENSE`) except:

- `src/platform_impl/linux/wayland/window/state.rs`: `frame_callback_requested_at`,
  `frame_callback_overdue`, `frame_callback_timed_out()`.
- `src/platform_impl/linux/wayland/event_loop/mod.rs`: a redraw is no longer refused
  forever while a frame callback is pending; after `FRAME_CALLBACK_TIMEOUT` (1 s) it
  goes ahead (then at most once per second while callbacks stay withheld).
- `Cargo.toml`: example/test/bench targets removed (their sources are not vendored).

Why: on GNOME 50 + NVIDIA the compositor sometimes withholds frame callbacks for
minutes or hours (rvp logs of 2026-11-23 and 2026-12-05). Stock winit then never
emits `RedrawRequested` again, so eframe never runs a frame: the window looks frozen
and cannot even be closed.

To update winit: copy the new release here (src, build.rs, Cargo.toml, LICENSE,
README.md), re-apply the changes above (grep for "rvp patch"), and bump the
version in the directory name and in rvp's `[patch.crates-io]`.
