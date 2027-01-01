# Footprint

Targets (desired values, not hard limits; `cargo xtask footprint` reads them from [`footprint-targets.md`](../footprint-targets.md)): RSS ~80 MB with the main window open and ~50 MB with no window, each measured 10 s after reaching that state; ~0 % CPU when idle (warning at 0.5 % of one core).

Measure with:

```bash
cargo xtask footprint
```

It builds the release binary and launches it with a throwaway profile (`PARLEY_PROFILE_DIR`) in the background (`PARLEY_BACKGROUND=1`). It samples RSS after 10 s, idle CPU over 60 s with the window open, closes the window through the single-instance socket, and samples RSS again 10 s later. A missed target prints a warning; the tool still exits 0. With `--long-chat` the profile has a chat with 200 messages and 100 code blocks, which the app opens. With `--image-chat` it has one with 10 images, with `--math-chat` one with 150 formulas.

On macOS it also prints the physical footprint (Activity Monitor's "Memory"). macOS RSS counts shared AppKit/system-framework pages that any Cocoa app maps, so the footprint is the better measure of the app's own memory there.

## Release profile

`lto = "thin"`, `codegen-units = 1`, `strip = true`, `opt-level = 3` (vello-cpu renders on the CPU).

## Renderer: tiny-skia vs wgpu

Measured before iced 0.15, with tiny-skia as the software renderer; the comparison with vello-cpu, which ships now, is below.

macOS 26.7, Intel Core i5-1038NG7 (MacBook Pro 13" 2020, Iris Plus), the imported template's 480×360 window at 2× scale, release builds. The wgpu build is `--features wgpu`: wgpu with tiny-skia as fallback; `ICED_BACKEND=tiny-skia|wgpu` forced one at run time.

| Renderer | RSS, window open | RSS, no window | Footprint, window open | Footprint, no window | Idle CPU |
|---|---|---|---|---|---|
| tiny-skia | 52.4 MB | 52.4 MB | 18.6 MB | 18.5 MB | 0.00 % |
| wgpu | 56.5 MB | 46.4 MB | 35.0 MB | 17.7 MB | 0.00 % |

tiny-skia full-redraw time (headless, includes pixel readback; `cargo test --release -p parley-app --test render_bench -- --ignored --nocapture`):

| Window | Median | Max |
|---|---|---|
| 1000×700 @2× (default size) | 11.2 ms | 26.0 ms |
| 1920×1080 @2× (4K) | 37.6 ms | 83.1 ms |

Scrolling through 5,000 chats in the sidebar (`long_session_list` in the same file, Linux builder): 0.5 ms per update and layout, 12.9 ms per frame, RSS of the test process 39 MB at the end. Only visible rows are built.

The chat of `--long-chat` (`long_chat` in the same file, macOS, default size @2×): opening it takes 0.7 s once, for code colours, the first layout and the first frame; after that 3.6 ms per update and layout and 29 ms per frame. All messages are built, also those out of view.

Since iced 0.15-dev the software renderer is vello-cpu. Compared on the same Mac (median of 20 frames @2×; memory by `cargo xtask footprint`):

| | tiny-skia | vello-cpu |
|---|---|---|
| Redraw at 1000×700 | 12.2 ms | 4.8 ms |
| Redraw at 1920×1080 | 39.7 ms | 17.5 ms |
| Frame of the long chat | 23.5 ms | 9.0 ms |
| RSS / physical footprint, window open, no messages | 70.5 / 32.0 MB | 72.3 / 34.3 MB |
| The same with `--long-chat` | 128.5 / 86.5 MB | 141.9 / 100.8 MB |

Result (before iced 0.15): the software renderer stays. Its own memory with the window open is half of wgpu's. At the default size the median full redraw fits in a 60 Hz frame. A full-screen 4K window would take ~38 ms per full redraw. iced only redraws on change, so this matters only for views that animate at full screen size. Revisit wgpu if that happens. wgpu frame time was not measured: there is no headless harness for it.

## Baselines and missed targets

| OS | RSS, window open | RSS, no window | Idle CPU | Missed targets |
|---|---|---|---|---|
| macOS 26.7.3 x86_64, with tray icon | 104.4 MB | 104.5 MB | 0.00 % | RSS with the window open (~80 MB) and with no window (~50 MB). The physical footprint is 27.4 MB and 27.5 MB; the rest is mostly shared system framework pages. |
| macOS 26.7.3 x86_64, with the chat pane, no messages | 95.2 MB | 95.2 MB | 0.01 % | The same; physical footprint 28.1 MB in both states. |
| macOS 26.7.3 x86_64, with a long chat open (`--long-chat`) | 151.1 MB | 76.6 MB | 0.00 % | The same; physical footprint 80.9 MB and 65.2 MB. macOS had reclaimed some of the memory in the second state. |
| macOS 26.7.3 x86_64, with a chat of 10 images open (`--image-chat`) | 132.2 MB | 131.8 MB | 0.00 % | The same; physical footprint 33.6 MB and 33.2 MB. The same build without messages: RSS 95.6 MB and 81.1 MB, physical footprint 28.3 MB and 28.6 MB. |
| macOS 26.7.3 x86_64, with a chat of 150 formulas open (`--math-chat`) | 98.3 MB | 82.3 MB | 0.08 % | The same; physical footprint 50.8 MB and 49.6 MB, 18 MB more than without formulas: Typst, its fonts and the pictures, which stay until Parley quits. The same build without messages: RSS 72.3 MB and 56.3 MB, physical footprint 32.9 MB and 32.8 MB; the version before formulas: 73.8 MB and 58.5 MB, 35.4 MB in both states. Idle CPU over 20 s. |
| macOS 26.7.3 x86_64, with two local MCP servers running | 75.7 MB | — | 0.00 % | No window was not measured. Physical footprint 34 MB. The same build without servers: RSS 72.3 MB, 33 MB. The servers are processes of their own (5.8 MB each for the test server). Idle CPU over 20 s. |
| macOS 26.7.3 x86_64, before the tray icon | 90.6 MB | 90.7 MB | 0.01 % | The same; physical footprint 26.5 MB in both states. |
| Windows 11 x64 | — | — | — | not measured yet |
| Linux x86_64 | — | — | — | not measured yet |
