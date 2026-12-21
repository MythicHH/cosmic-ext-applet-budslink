name := 'cosmic-ext-applet-budslink'
appid := 'com.github.MythicHH.cosmic-ext-applet-budslink'
user-bin := home_directory() / '.local/bin' / name
user-desktop := home_directory() / '.local/share/applications' / appid + '.desktop'

default: build

build:
    cargo build --release

# Smaller, fully optimised binary for releases (slow to build)
dist:
    cargo build --profile dist

# Install for packaging or system-wide:
#   `just install`                       (rebuilds first)
#   `just install /usr/local`            (custom prefix, rebuilds first)
#   `just install /usr false`            (skip the rebuild, install existing binary)
install prefix='/usr' rebuild='true':
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ '{{rebuild}}' == 'true' ]]; then
        cargo build --release
    fi
    install -Dm0755 target/release/{{name}} {{prefix}}/bin/{{name}}
    install -Dm0644 data/{{appid}}.desktop {{prefix}}/share/applications/{{appid}}.desktop

uninstall prefix='/usr':
    rm -f {{prefix}}/bin/{{name}} {{prefix}}/share/applications/{{appid}}.desktop

# Install into ~/.local, no root needed:
#   `just install-user`        (rebuilds first)
#   `just install-user true false`  (skip the rebuild, install existing binary)
install-user rebuild='true':
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ '{{rebuild}}' == 'true' ]]; then
        cargo build --release
    fi
    install -Dm0755 target/release/{{name}} {{user-bin}}
    install -Dm0644 data/{{appid}}.desktop {{user-desktop}}
    sed -i 's|^Exec=.*|Exec={{user-bin}}|' {{user-desktop}}

uninstall-user:
    rm -f {{user-bin}} {{user-desktop}}

clean:
    cargo clean
