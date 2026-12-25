#!/usr/bin/env bash
# Tests and builds Chevron on Linux.
#
#   scripts/linux.sh            run the smoke and regression tests, then build
#   scripts/linux.sh uat        also photograph every screen into uat/ (uses Xvfb without a display)
#   scripts/linux.sh install    also install for the current user, under ~/.local
#
# Needs Rust (https://rustup.rs), a C linker, curl for deploying, and the rest for the window itself:
#   Debian/Ubuntu: build-essential curl git libgl1 libgl1-mesa-dri libxkbcommon-x11-0 libxcursor1 libxi6 libxrandr2 xvfb
#   Fedora:        gcc curl git mesa-dri-drivers libxkbcommon-x11 libXcursor libXi libXrandr xorg-x11-server-Xvfb
set -euo pipefail
cd "$(dirname "$0")/.."

cargo test --workspace
cargo build --release

for step in "$@"; do
    case $step in
    uat)
        cargo build --features shot
        mkdir -p uat
        # Without a graphics card, a picture takes more than a second, and there are hundreds.
        run=(env CHEVRON_SHOTS="$PWD/uat" timeout 900 target/debug/chevron)
        if [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
            run=(xvfb-run -a -s "-screen 0 1280x800x24" "${run[@]}")
        fi
        "${run[@]}"
        ;;
    install)
        install -Dm755 target/release/chevron ~/.local/bin/chevron
        install -Dm644 packaging/chevron.svg ~/.local/share/icons/hicolor/scalable/apps/chevron.svg
        mkdir -p ~/.local/share/applications
        # The desktop does not always look in ~/.local/bin, so give it the full path.
        sed "s|^Exec=chevron|Exec=\"$HOME/.local/bin/chevron\"|" packaging/chevron.desktop > ~/.local/share/applications/chevron.desktop
        echo "Installed. Start it with ~/.local/bin/chevron or from your applications menu."
        ;;
    *)
        echo "Unknown step: $step" >&2
        exit 2
        ;;
    esac
done
