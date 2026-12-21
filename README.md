# cosmic-ext-applet-budslink

This is a third-party applet for the COSMIC™ desktop environment which lets you control headphones supported by BudsLink from your panel. It uses the D-Bus interface provided by BudsLink to start and control headphones.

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

## Known Issues/Future fixes

The adaptive transparency mode slider is not segmented properly, this will probably be changed in future.

This applet has only been tested on headphones that I own (AirPods Pro 2) so it may be jank on other headphones. Please make an issue in the issues tab with whatever headphones you have and a screenshot of the unintended behaviour.

Please also make an issue if your headphones do work properly so I can create a list of supported devices for others to check.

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

BudsLink runs a D-Bus service as `io.github.maniacx.BudsLink`. The applet follows BudsLink's
documented protocol:

- `HoldService` every 120 s, as BudsLink asks (this also starts BudsLink if it is not running)
- `ServiceVersion` is checked once per connection
- each device's `Config` (what it can do) and `State` (current values) JSON is re-read whenever
  BudsLink signals a change
- clicks, switches and sliders go back as `UiAction(name, value)`, over one persistent connection

Icons are BudsLink's own `bbm-*-symbolic.svg` files, read from its Flatpak or native install.

## Development

`.github/workflows/ci.yml` builds every push and pull request. `update-deps.yml` runs weekly,
runs `cargo update` (including libcosmic), builds, and opens a pull request if anything changed.
For it to open pull requests, enable **Settings → Actions → General → Workflow permissions →
Allow GitHub Actions to create and approve pull requests**. The workflows use no GitHub Actions
at all (not even `actions/checkout`; they fetch the commit with plain git), so there is nothing
to pin or keep updated.

## License

Apache-2.0, see `LICENSE`.


This applet is fully vibe-coded, if it wasn't obvious by the commit author.
