# Contributing

Issues and pull requests are welcome.

- Run `cargo fmt` and `just check` before opening a PR.
- For anything device-specific, include the output of
  `env BUDSLINK_APPLET_DEBUG=1 cosmic-applet-budslink` (raw `Config`/`State` JSON).
- Keep the applet brand-agnostic: new UI should be driven by BudsLink's `Config`/`State`,
  not by device names.
