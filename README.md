# Brackhorn Desktop

The desktop of Brackhorn OS, all in Rust: the window manager, the bar, the app menu, Settings and the everyday apps.

Based on [Lumen](https://gitea.com/slycat555/lumen) by slycat555 (GPL-3.0-or-later). See [CREDITS.md](CREDITS.md).

**Early days:** it is being built into Brackhorn OS now and is not ready for everyday use yet.

## Shared controls

The desktop and native applications use [shared control styling](crates/brackhorn-ui/src/controls.rs)
for slider colors, 52×32 switches, disabled states, and button colors. Draw sliders
with `Canvas::control_slider` and switches with `Canvas::toggle`, using the current
palette's `controls()` roles. This keeps Settings, desktop sound, Videos, Network,
and Bluetooth consistent as the accent or light/dark theme changes. Native apps
also load the desktop's configured font from `appearance.font`; reopen an app
after changing that setting.

`cargo run -p brackhorn-ui --example controls-preview -- /tmp/controls.png` renders a
light/dark comparison sheet for visual review.

## Files shortcuts and Trash

- **Ctrl+Shift+C** copies the selected file paths as plain text (or the current
  folder when nothing is selected). **Ctrl+L**, then **Ctrl+C**, copies the
  location-bar path. **Ctrl+C** outside the location bar still copies files.
- In **Trash**, **Delete** requests permanent deletion of selected items.
  **Empty Trash…** in its context menu includes hidden items. Both operations
  ask for confirmation; permanent deletion cannot be undone.
- Files remembers its zoom level and starts at the smallest size when no saved
  preference exists.

## Windows programs

`brackhorn-programs FILE.exe` (or `.msi`) is what Files opens them with: it says who made a program and whether it's signed, installs it, puts it
in Start, and says what to do when one closes by itself. Each has a room of its own in `~/.local/share/brackhorn/windows/<name>/`, with what's remembered
about it beside that in `<name>.json`. It runs in bubblewrap with that room, and of your own files only what its page in Settings (Apps) allows.
What runs them isn't in here: `brackhorn-exe` (Brackhorn OS's own layer) or `hearth-winapps` (Proton), whichever is installed. Also used when they're
there: `xdg-dbus-proxy`, `notify-send`, `curl` and `hearth-send-logs`.

## Videos playback statistics

In Videos, enable **Show dropped frames** in the playback controls (or press
**D**) to display player-side frame statistics. The preference is saved.
Counts describe decoded frames, frames skipped because they were late, and
frames sent to the window; they do not measure physical display drops. A new
playback or seek starts a new set of counts. Variable-frame-rate input is
normalized to the playback cadence before delivery; FFmpeg's normalization
drops/duplicates are not included in this counter (see the
[FFmpeg frame-rate documentation](https://www.ffmpeg.org/ffmpeg.html)).

## Development status

Brackhorn is under active development. Its appearance and behaviour are evolving,
and it is not yet a production-ready replacement for an established desktop.
Game compatibility, display behaviour, and application integration still need
real-world testing; VRR and HDR depend on the GPU, driver, and monitor.

The file chooser portal currently uses the native picker for supported open
requests. Save dialogs and requests with custom choices fall back to the GTK
portal. Flatpak Chromium's native-picker routing has been tested, but end-to-end
sandboxed file reading/document export is not yet fully verified. See the
[portal documentation](apps/portal/README.md) for details.

## Build

Build on Linux with a Rust toolchain supporting edition 2024, a C linker,
`pkg-config`, and the development libraries required by Smithay, including
GBM/EGL, libseat, libudev, libinput, and libxkbcommon. Package names vary by
distribution. Xwayland is required to run X11 applications; portal integration
also requires `xdg-desktop-portal` and its GTK backend.
Install the Adwaita cursor theme for the default GNOME pointers.
Audio controls require WirePlumber's `wpctl`; microphone testing uses
PipeWire's `pw-record` and `stdbuf` (GNU coreutils). The [Network tool](apps/network/README.md) uses
NetworkManager, and the [Bluetooth tool](apps/bluetooth/README.md) uses BlueZ
on the system D-Bus. Those services must be installed and running.
The video player uses `ffmpeg`, `ffprobe`, and PipeWire's `pw-cat` at runtime.

```sh
cargo build --release --workspace --bins
```

If using an already configured `brackhorn-dev` Toolbox, run the same build there:

```sh
toolbox run -c brackhorn-dev cargo build --release --workspace --bins
```

Linker errors such as `unable to find library -lgbm` indicate missing development
libraries in the build environment, even if runtime libraries are installed.

## Try it in a window

From an existing graphical desktop, launch the built compositor in nested mode:

```sh
PATH="$PWD/target/release:$PATH" \
  BRACKHORN_DEV_SPAWN=brackhorn-files \
  target/release/brackhorn --nested
```

This opens Brackhorn inside a window without replacing your current desktop.
The host may intercept shortcuts such as Alt+Tab; nested mode also provides
Shift+Tab for Brackhorn's window switcher.

For development with the configured Toolbox:

```sh
PROFILE=release sh tools/dev.sh
```

The helper rebuilds the workspace, replaces existing nested Brackhorn previews,
and writes its log to `shots/nested.log`. It does not restart the installed
desktop session.

## Install as a desktop session

After building, run:

```sh
sh tools/install.sh --no-build
```

The installer places Brackhorn and its apps in the user's data directory, installs
portal registration, and adds a **Brackhorn** login-screen
entry. Adding that system session entry may request administrator authorization.
It does not restart your current session. Log out, select Brackhorn at the login
screen, and sign in to use the installed version.

Settings are stored in `~/.config/brackhorn/config.toml`; see the
[example configuration](config/default.toml). Session logs are written to
`~/.local/state/brackhorn/brackhorn.log`. **Ctrl+Alt+Backspace** is the emergency exit
shortcut for the Brackhorn session.

## Explore the project

- [Desktop and compositor](src/)
- [Native applications](apps/)
- [Shared app and UI libraries](crates/)
- [Native screenshot tool](apps/screenshot/README.md)
- [Files-style picker](apps/picker/README.md)
- [File chooser portal](apps/portal/README.md)
- [Legacy cursor artwork and emergency fallback](assets/cursors/README.md)

Run the workspace tests with `cargo test --workspace`. The
[nested test harness](tools/test-nested.py) supports isolated compositor tests;
its virtual KWin host is test infrastructure, not a Brackhorn runtime dependency.
After building, `sh tools/test-layout.sh` checks live scale changes in all window
modes and simulates losing and reconnecting the last output inside a nested
Smithay window. Physical cable reconnection still needs a hardware test.
`sh tools/test-snap.sh` drags a live client to the left, right, and top edges,
releases each move grab, and checks the committed geometry and pointer recovery.
`python3 tools/test-nested.py --scale 2 -- sh tools/test-x11-windows.sh` checks
scaled X11 popup placement, modal closing, shadow-preserving movement and client
button clicks. Run it at `--scale 1.25` for fractional scaling coverage too.

Brackhorn's package metadata declares **GPL-3.0-or-later**. Bundled fonts carry
their own license files in [assets/fonts](assets/fonts/).
