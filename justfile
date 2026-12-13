name := 'cosmic-applet-budslink'
appid := 'io.github.cosmic_applet_budslink'

# Packaging-style install (use `just install-user` for a plain per-user install)
rootdir := ''
prefix := '/usr'
base-dir := absolute_path(clean(rootdir / prefix))
bin-dst := base-dir / 'bin' / name
desktop-dst := base-dir / 'share' / 'applications' / appid + '.desktop'

user-bin := home_directory() / '.local' / 'bin' / name
user-desktop := home_directory() / '.local' / 'share' / 'applications' / appid + '.desktop'

default: build-release

build-debug *args:
    cargo build {{args}}

build-release *args: (build-debug '--release' args)

# Fully optimised (fat LTO) build for releases; much slower
build-dist *args:
    cargo build --profile dist {{args}}

check *args:
    cargo clippy --all-targets {{args}} -- -W clippy::pedantic

run *args:
    env RUST_BACKTRACE=full cargo run --release {{args}}

# System-wide / packaging install
install:
    install -Dm0755 {{ 'target' / 'release' / name }} {{bin-dst}}
    install -Dm0644 {{ 'data' / appid + '.desktop' }} {{desktop-dst}}

uninstall:
    rm -f {{bin-dst}} {{desktop-dst}}

# Per-user install into ~/.local (no root needed)
install-user: build-release
    install -Dm0755 {{ 'target' / 'release' / name }} {{user-bin}}
    install -Dm0644 {{ 'data' / appid + '.desktop' }} {{user-desktop}}
    sed -i 's|^Exec=.*|Exec={{user-bin}}|' {{user-desktop}}

uninstall-user:
    rm -f {{user-bin}} {{user-desktop}}

# Restart the applet so a new build shows up (COSMIC respawns panel applets)
restart:
    pkill -x {{name}} || true

clean:
    cargo clean
