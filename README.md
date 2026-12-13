# cosmic-applet-budslink

A native [COSMIC](https://system76.com/cosmic) panel applet for
[BudsLink](https://github.com/maniacx/BudsLink): battery levels and noise control for
Bluetooth earbuds and headphones, right from the panel.

<!-- Add screenshots here, e.g. docs/popup-light.png and docs/popup-dark.png -->

> Not affiliated with BudsLink or its author. This applet is just a client for BudsLink's
> D-Bus interface.

## Features

- Panel button shows your device's own BudsLink icon
- Battery for left bud, right bud and case, or a single battery for headphones
- Noise control, conversation awareness and every other mode group BudsLink exposes, as
  COSMIC segmented controls with icons and hover tooltips
- Sliders, switches and option groups, exactly as BudsLink describes them
- "Device settings…" button that opens BudsLink's own configuration window
- Starts BudsLink in the background automatically and keeps it alive while the applet runs
- Light and dark mode, using libcosmic widgets and spacing

### Supported devices

Anything BudsLink supports (AirPods, Beats, Sony, Samsung Galaxy Buds, Nothing/CMF, Bose,
Xiaomi/Redmi, Sennheiser, …). The applet has no per-brand code: BudsLink sends a `Config`
document (what the device can do) and a `State` document (current values), and the applet
draws whatever they describe.

## Requirements

- COSMIC desktop
- [BudsLink](https://flathub.org/en/apps/io.github.maniacx.BudsLink) (Flatpak or native)
- To build: Rust (stable), [`just`](https://github.com/casey/just), and the usual libcosmic
  development packages

Fedora:

```fish
sudo dnf install just rust cargo libxkbcommon-devel wayland-devel libinput-devel systemd-devel
```

Debian / Pop!_OS / Ubuntu:

```fish
sudo apt install just rustc cargo libxkbcommon-dev libwayland-dev libinput-dev libudev-dev
```

## Build and install

```fish
git clone https://github.com/<you>/cosmic-applet-budslink
cd cosmic-applet-budslink
just install-user     # builds, installs to ~/.local
```

Then add it in **COSMIC Settings → Desktop → Panel (or Dock) → Configure panel applets**.

System-wide install (packagers): `just build-release && sudo just install`.
Remove with `just uninstall-user` (or `sudo just uninstall`).

### libcosmic version

`Cargo.toml` tracks libcosmic's `master`. If the build fails with API errors, pin
`libcosmic` to the revision your installed COSMIC release uses (look at the
`libcosmic` entry in the `Cargo.lock` of the matching
[cosmic-applets](https://github.com/pop-os/cosmic-applets) tag):

```toml
libcosmic = { git = "https://github.com/pop-os/libcosmic", rev = "<commit>", ... }
```

## How it works

BudsLink runs a D-Bus service as `io.github.maniacx.BudsLink`:

- `DeviceManager` (`/io/github/maniacx/BudsLink`): `ListDevices`, `HoldService`
- `Device` (one object per device): `Alias`, `Config`, `State` properties and
  `UiAction(name, value)`

The applet calls `HoldService` every 100 s (this also starts BudsLink if it isn't running),
re-reads `Config`/`State` whenever BudsLink signals a change, and sends clicks back as
`UiAction`. Icons are the `bbm-*-symbolic.svg` files shipped by BudsLink, loaded from its
Flatpak or native install.

## Troubleshooting

**Nothing shows / "No compatible device connected"** – connect your earbuds first. Check
BudsLink itself sees them.

**Icons missing (text or generic icons shown instead)** – the applet could not find
BudsLink's icon files. Check:

```fish
find ~/.local/share/flatpak /var/lib/flatpak -path '*io.github.maniacx.BudsLink*' -name 'bbm-*.svg' | head
```

**A mode button is off by one, or a control looks wrong** – run the applet from a terminal
with debug output and open an issue with the output:

```fish
env BUDSLINK_APPLET_DEBUG=1 cosmic-applet-budslink
```

(It prints each device's raw `Config` and `State` JSON on every update.)

## Development

```fish
just check          # clippy
just run            # run directly (the applet is meant to live in the panel)
```

Source layout: `src/dbus.rs` (D-Bus client and subscription), `src/icons.rs` (BudsLink icon
loader), `src/app.rs` (the applet UI).

## License

GPL-3.0-only. See `LICENSE`.

## Faster builds

`just build-release` is tuned for quick rebuilds (no LTO, incremental). For a fully
optimised binary to publish, use `just build-dist` (output in `target/dist/`). Installing
`mold` and `clang` and uncommenting the lines in `.cargo/config.toml` speeds up linking.
