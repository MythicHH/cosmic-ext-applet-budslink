# cosmic-ext-applet-budslink

A [COSMIC](https://system76.com/cosmic) panel applet for
[BudsLink](https://github.com/maniacx/BudsLink): battery levels and noise control for Bluetooth
earbuds and headphones, straight from the panel.

> Not affiliated with BudsLink or its author. This applet is a client for BudsLink's D-Bus
> interface.

## Features

- Panel button with your device's own BudsLink icon
- Battery for left bud, right bud and case (or one battery for headphones)
- Noise control, conversation awareness and every other mode group BudsLink offers, as icon
  segmented controls with tooltips
- Sliders, switches and option groups as BudsLink describes them
- "Device settings…" opens BudsLink's own window
- Starts BudsLink in the background and keeps it running while the applet is in the panel

It works with every device BudsLink supports. There is no per-brand code: the applet draws
what BudsLink's `Config` and `State` documents describe.

## Requirements

- COSMIC desktop
- [BudsLink](https://flathub.org/en/apps/io.github.maniacx.BudsLink) (Flatpak or native)
- To build: Rust, [`just`](https://github.com/casey/just) and libcosmic's usual development
  packages (Fedora: `libxkbcommon-devel wayland-devel libinput-devel systemd-devel`;
  Debian/Ubuntu: `libxkbcommon-dev libwayland-dev libinput-dev libudev-dev`)

## Install

```sh
git clone https://github.com/MythicHH/cosmic-ext-applet-budslink
cd cosmic-ext-applet-budslink
just install-user
```

Then add **BudsLink** under COSMIC Settings → Desktop → Panel → Applets. Remove it with
`just uninstall-user`.

Packagers: `just install` (or `just install /usr/local`) installs the binary and desktop file
under a prefix. `just dist` builds a smaller, fully optimised binary into `target/dist/`.

## Troubleshooting

Run the applet from a terminal with debug output and include it in bug reports:

```sh
BUDSLINK_APPLET_DEBUG=1 cosmic-ext-applet-budslink
```

It prints each device's raw `Config` and `State` and every action sent to BudsLink.

If icons show up as text or generic symbols, the applet could not find BudsLink's icon files:

```sh
find ~/.local/share/flatpak /var/lib/flatpak /usr/share -name 'bbm-*.svg' 2>/dev/null | head
```

## How it works

BudsLink runs a D-Bus service as `io.github.maniacx.BudsLink`. The applet calls `HoldService`
every 100 s (which also starts BudsLink if needed), reads each device's `Config`/`State` JSON
whenever BudsLink signals a change, and sends clicks back with `UiAction(name, value)`.
Icons are BudsLink's own `bbm-*-symbolic.svg` files.

## License

GPL-3.0-only, see `LICENSE`.
