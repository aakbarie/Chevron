#!/usr/bin/env bash
# Tests and builds Chevron on Linux.
#
#   scripts/linux.sh            run the smoke and regression tests, then build
#   scripts/linux.sh test       only run the tests
#   scripts/linux.sh build      only build
#   scripts/linux.sh projects   create new projects in Rust, then build and test them (loads libraries from crates.io)
#   scripts/linux.sh uat        photograph every screen into uat/ (uses Xvfb without a display)
#   scripts/linux.sh install    build and install for the current user, under ~/.local
#
# Several steps can be named, such as `scripts/linux.sh test build uat`.
#
# Needs Rust (https://rustup.rs), a C linker, curl for deploying, SQLite for the audit log, and the rest for the window itself:
#   Debian/Ubuntu: build-essential curl git libgl1 libgl1-mesa-dri libsqlite3-0 libxkbcommon-x11-0 libxcursor1 libxi6 libxrandr2 xvfb
#   Fedora:        gcc curl git mesa-dri-drivers sqlite-libs libxkbcommon-x11 libXcursor libXi libXrandr xorg-x11-server-Xvfb
set -euo pipefail
cd "$(dirname "$0")/.."

# The tests take a few minutes. If one of them never ends, this says which one it was.
run_tests() {
    local log=target/linux-tests.log failed=0
    cargo test --workspace --no-run
    timeout 900 cargo test --workspace --no-fail-fast "$@" 2>&1 | tee "$log" || failed=1
    [ "$failed" = 0 ] && return
    # GitHub shows lines like these beside the run, for everybody who can see the repository.
    if [ -n "${GITHUB_ACTIONS:-}" ]; then
        grep -E "^test .* FAILED$|has been running for over|^test result: F|^error" "$log" | sort -u | head -40 | paste -sd'~' | sed 's/~/%0A/g; s/^/::error title=Tests::/'
        grep -A6 -E "^thread '.*panicked at" "$log" | cut -c1-300 | head -90 | paste -sd'~' | sed 's/%/%25/g; s/~/%0A/g; s/^/::error title=Messages::/'
    fi
    return 1
}

[ $# = 0 ] && set -- test build
for step in "$@"; do
    case $step in
    test)
        run_tests
        ;;
    build)
        cargo build --release
        ;;
    projects)
        rustup target add wasm32-unknown-unknown
        run_tests -- --ignored a_new_app_works a_new_rust_program_works tests_with_cargo rust_reads_code
        ;;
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
        cargo build --release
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
