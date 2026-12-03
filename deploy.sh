#!/bin/sh
# Build the release browser, install its desktop entry and icon, and restart
# the user unit browser-gpui-try.
set -eu
cd "$(dirname "$0")"
case "$#:${1-}" in
    0:) ;;
    1:--halcyon)
        lib="$PWD/target/halcyon-engine/prefix/lib"
        for name in libWPEWebKit-2.0.so.1 libwpe_webgpu_native.so; do
            [ -r "$lib/$name" ] || { echo "Missing private engine: $lib/$name" >&2; exit 1; }
        done
        set -- -E "LD_LIBRARY_PATH=$lib"
        ;;
    *) echo "Usage: $0 [--halcyon]" >&2; exit 2 ;;
esac
cargo build --release --bins --target-dir "$PWD/target"
python3 scripts/build_browser_tls.py --target-dir "$PWD/target"
# The bar finds the window icon through the desktop file named after the
# app_id ("browser", set in src/main.rs).
install -Dm644 assets/browser.svg ~/.local/share/icons/hicolor/scalable/apps/browser.svg
install -Dm644 assets/browser.desktop ~/.local/share/applications/browser.desktop
systemctl --user stop browser-gpui-try 2>/dev/null || true
systemd-run --user --unit browser-gpui-try --collect \
    -E WAYLAND_DISPLAY=wayland-1 -E RUST_LOG=browser=info,warn,browser::passkey_receipt=debug \
    "$@" --working-directory="$PWD" "$PWD/target/release/browser"
