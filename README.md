# PortalFrame

A lightweight, native tethered-shooting / remote live-view app built on **libgphoto2**.
Written in Rust with [egui](https://github.com/emilk/egui) (OpenGL), with no Qt, GTK or Electron.
Release binary ≈ 9 MB; the only runtime dependency is libgphoto2.

Developed for the **Canon EOS 760D / Rebel T6s** over USB and Wi-Fi. It should work with
[any camera libgphoto2 supports for remote capture](http://www.gphoto.org/proj/libgphoto2/support.php)
(most Canon EOS, Nikon DSLR/Z, Sony Alpha, Fuji X, Olympus, Panasonic bodies).

## Features

- **Two displays, modular layout**: every card (Histogram, Exposure, Focus, Shooting, Screens, Saving, Last shot)
  can sit in the main window, in a **Display 2** window, or be hidden, in any order. Use the ▾ menu on a card or
  **Layout…**, which also has presets. Display 2 shows live view, last shots or the gallery next to its modules,
  or only controls in columns. It remembers where you put it. `portalframe --display2` opens it at start
- **Last shots view**: the newest **1, 4 or 8** pictures side by side with ratings. Press **F** for fullscreen in
  either window (Esc to leave). Rating keys act on the hovered or newest shot
- **Live view** with fps counter, rule-of-thirds grid, and 1×/5×/10× zoom (Canon; click the image to move the zoom box)
- **Clipping overlay**: blinking red for blown highlights, blue for crushed shadows, with adjustable thresholds and
  colours (Histogram card)
- **Colour managed**: pictures are shown in their own colour space (sRGB, Adobe RGB, Display P3, or an embedded
  ICC profile such as ProPhoto; RAW previews use the RAW's colour space). On macOS the windows are Display P3 and the
  system matches them to each screen. Histograms and clipping use the file's own values
- **HDR display** (macOS): HDR pictures (gain-map JPEG/HEIF such as iPhone, Ultra HDR and PortalFrame's own merges,
  HDR HEIF/AVIF in PQ or HLG) are shown in HDR in the gallery, last shots and review when the screen can show it
  (XDR/Liquid Retina displays, HDR monitors); SDR everywhere else
- **Live-view rotation**: turn the live view in 90° steps (**O** / **Shift+O**), or **Auto-rotate** to follow the
  camera: its orientation sensor where libgphoto2 exposes one (Nikon, Canon PowerShot), otherwise the orientation of
  the last shot (Canon EOS). Clicks on the image still land on the right AF point
- **Electronic level** (**V**): a small overlay in the top-right corner of live view showing the camera's roll.
  Nikon works with any libgphoto2. Canon EOS needs the patched libgphoto2 (below); tested on the EOS 760D.
  `portalframe --probe-level` prints the raw level data, to check another Canon body
- **Histogram**: RGB or luma, edge markers when clipping, % of blown/crushed pixels
- **All camera settings**: quick controls (mode, shutter, aperture, ISO, EV, WB, Kelvin, image format, picture style,
  metering, drive, focus mode) with ◀ ▶ stepping, plus a searchable panel with *every* setting the camera exposes
- **AF trigger** and **manual focus drive** (near/far in 3 step sizes)
- **Capture to computer, card, or both**, at full resolution. **RAW + JPEG** pairs are saved with matching names
  (`PF_20261130-213012_0001.CR2` / `.JPG`)
- **Autofocus**: Single (One Shot / AF-S), Continuous (AI Servo / AF-C) or Auto. Live-view AF area: Face tracking,
  **Zone** or Single point. Live-view continuous AF on/off. Click the image to place the AF point or zone; double-click to place it and focus
- **HDR bracketing**: 2–9 frames, 1/3–3 EV spacing, **exposure cap** (longest shutter speed allowed), pause between
  frames, and optional **auto-merge** to one JPEG on the computer (exposure fusion, ~2 s for 5 × 24 MP). Uses the
  shutter speed in M (best), or exposure compensation in P/Tv/Av. Works with the timer and interval modes (HDR timelapse).
  Merging assumes a tripod, because frames are not aligned. When the scene is brighter than the middle frame can show,
  the merge is an **HDR gain-map JPEG** (Ultra HDR / ISO 21496-1): HDR screens show highlights up to 2 stops above
  white, other viewers see the normal fused image. It keeps the first frame's EXIF and embeds its colour profile
- **Bulb**: any duration (`90`, `1:30`, `1:02:00`), stoppable
- **Self-timer** and **interval / timelapse** (N shots or unlimited, optional start delay, works with bulb, drift-free scheduling)
- **Focus peaking** (P): in-focus edges in red, yellow, green, cyan or white, with adjustable sensitivity
- **Hold-to-focus**: click an MF arrow for one step, or hold it to keep driving the lens. Click AF to focus once, or hold it to keep focusing
- **Naming templates** for session subfolders and file names: `{date} {time} {yyyy} {mm} {dd} {HH} {MM} {SS}
  {seq} {frame} {session} {camera} {mode} {iso} {shutter} {aperture}`, with zero padding via `{seq:6}`.
  Defaults are `{date}_S{session:2}/PF_{yyyy}{mm}{dd}-{HH}{MM}{SS}_{seq}`
- **Gallery tab**: every picture in the current folder, newest first. RAW+JPEG pairs are grouped, RAW-only
  files are shown via their embedded preview, and there's a large view with ←/→ keys. HEIF/HIF/AVIF too on macOS
- **RapidRAW ratings, colour labels, pick/reject and tags**: set them in the gallery or on the last shot, and they're
  written to RapidRAW's own `.rrdata` sidecars, so RapidRAW shows them, and changes made in RapidRAW show up here.
  RapidRAW's keys work too: `0-5` rating, `Shift+0-5` colour label, `Shift+P` pick, `X` reject, `U` unflag.
  RapidRAW's edits, AI tags and cached EXIF in the same file are left untouched
- **Cancel** a connection attempt that hangs (button or Esc)
- **Review** of the last shot with its own histogram and clipping overlay
- Shots taken with the **camera's own shutter button** are downloaded too
- Settings are remembered between sessions

Keyboard: `F` fullscreen · `Space` shoot · `L` live view · `P` peaking · `G` grid · `C` clipping · `V` level ·
`O` / `Shift+O` rotate live view · `R` review · `Esc` stop sequence

## Build

You need Rust (`rustup` or your package manager) and libgphoto2 ≥ 2.5.10 with pkg-config.

### macOS
```sh
brew install libgphoto2 pkg-config
cargo build --release            # → target/release/portalframe
./scripts/bundle-macos.sh        # optional: dist/PortalFrame.app
```

#### Patched libgphoto2 (optional, macOS)
Stock libgphoto2 throws away some of what Canon EOS bodies send, such as the electronic level. PortalFrame carries a
small patch (`patches/libgphoto2/`) that exposes it as a read-only `pfeosextra` setting:
```sh
brew install libusb libexif jpeg-turbo libtool gettext pkgconf
./scripts/build-libgphoto2.sh    # ~30 s → target/libgphoto2
cargo build                      # links it automatically; bundle-macos.sh ships it
```
Delete `target/libgphoto2` to go back to Homebrew's libgphoto2.

### Linux
```sh
# Debian/Ubuntu
sudo apt install libgphoto2-dev pkg-config libxkbcommon-dev libgl1-mesa-dev
# Fedora: sudo dnf install libgphoto2-devel   Arch: sudo pacman -S libgphoto2
cargo build --release
```

### Windows
libgphoto2 builds on Windows only through MSYS2, so build PortalFrame there too. Use the **MINGW64** shell, not UCRT64:
Rust's `windows-gnu` target uses the same C runtime as MINGW64, and the two must match.
```sh
pacman -S --needed mingw-w64-x86_64-libgphoto2 mingw-w64-x86_64-pkgconf mingw-w64-x86_64-rust
./scripts/bundle-windows.sh      # → dist/PortalFrame/ (self-contained, zip and ship)
```
For **USB** on Windows, the camera needs the WinUSB driver: run [Zadig](https://zadig.akeo.ie/) once, select the
camera and install *WinUSB*. (This replaces the Windows camera driver, so Explorer/EOS Utility stop seeing it.)
**Wi-Fi needs no driver.**

## Connecting

### USB
Pick **USB**, then **Connect** (or choose a specific camera from the list). If it says the device is busy, another program has the camera:
- **macOS**: the system `ptpcamerad` daemon (Photos/Image Capture) grabs cameras. PortalFrame stops it
  before connecting; you can turn this off in *Saving*.
- **Linux**: GNOME/GVfs auto-mounts the camera. Unmount it in the file manager, or `pkill -f gvfs-gphoto2-volume-monitor`.
- Close EOS Utility, Lightroom, etc.

### Wi-Fi (Canon EOS 760D)
1. On the camera: **Wi-Fi function → Remote control (EOS Utility)**. Join your Wi-Fi network (or use the camera's
   own access point mode and join *that* with your computer).
2. The first time, the camera starts **pairing** and waits.
3. In PortalFrame, pick **Wi-Fi**, press **Scan** (or type the camera's IP from its Wi-Fi info screen) and **Connect**.
   Confirm the pairing on the camera. Later connections are automatic.

Live view over Wi-Fi is much slower than over USB (a few fps). Capture, settings and downloads all work.

## Notes for the 760D

- **Bulb**: set the mode dial to **M**. PortalFrame switches the shutter speed to *BULB* by itself.
- **RAW**: set *Image format* to `RAW + Large Fine JPEG` (or RAW only) in the Exposure card.
- With **Save to: Computer**, images go to the camera's RAM and then straight to disk, so **no SD card is needed**.
  Use *Both* to also keep a copy on the card.
- If a capture fails, autofocus usually could not lock. Switch the lens to MF or use the AF button first.
- The **mode dial decides what can be set remotely**. In Av the camera picks the shutter speed, in Tv the aperture,
  and in P/auto/scene modes both. PortalFrame shows those as locked (🔒) instead of letting the camera reject them.
  The mode itself can't be changed over USB/Wi-Fi on the 760D, because it follows the physical dial.
- If the camera rejects a value anyway (a menu is open on the camera, it's still writing to the card, or the value
  is out of range for the lens), the log says so and the control goes back to the camera's real value.

## Architecture

```
src/
  main.rs            entry point (+ `--probe` diagnostics, `--display2`)
  gp/                libgphoto2: hand-written FFI (ABI asserted at compile time) + safe wrapper
  worker/            camera thread — owns the camera, the UI never blocks on it
    mod.rs           protocol (Cmd/Msg), main loop, connection, settings, live view, focus
    shoot.rs         timer/interval sequences, capture, bulb, HDR brackets, saving
    discovery.rs     Wi-Fi camera discovery (SSDP)
  app/               the UI (egui)
    mod.rs           state, message handling, shortcuts
    layout.rs        modules ↔ windows, Display 2, fullscreen
    bars.rs          top / status / view / gallery toolbars
    viewer.rs        live view + review, histogram
    modules.rs       the cards and camera-setting controls
    prefs.rs theme.rs util.rs tests.rs
  imaging.rs         JPEG decode (EXIF-orientation aware), histogram, clipping, focus peaking
  bracket.rs hdr.rs  HDR planning and exposure fusion
  gallery.rs lastshots.rs   gallery tab, last-shots view (shared folder watching)
  rapidraw.rs        RapidRAW .rrdata sidecars
  naming.rs awake.rs icons.rs probe.rs
```

Live-view frames travel through a single-slot mailbox rather than a queue, so a busy UI
can never make them pile up. Everything tied to one camera connection lives in one
`Session` value that is replaced on every (dis)connect.

Run `cargo test` (41 tests) and `cargo clippy` before sending changes.

## Licence

Copyright © 2026 Geoffrey Gambicchia. All rights reserved: no use, copying, modification or distribution
without written permission. See [LICENSE](LICENSE), which also lists the third-party components (Phosphor icons,
MIT; libgphoto2 and PortalFrame's patch to it, LGPL 2.1+) that keep their own licences.
