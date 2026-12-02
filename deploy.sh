#!/bin/sh
# Build the release browser, install its desktop entry and icon, and restart
# the user unit browser-gpui-try.
set -eu
cd "$(dirname "$0")"
cargo build --release --bins --target-dir "$PWD/target"
python3 scripts/build_browser_tls.py --target-dir "$PWD/target"
# The bar finds the window icon through the desktop file named after the
# app_id ("browser", set in src/main.rs).
install -Dm644 assets/browser.svg ~/.local/share/icons/hicolor/scalable/apps/browser.svg
install -Dm644 assets/browser.desktop ~/.local/share/applications/browser.desktop
systemctl --user stop browser-gpui-try 2>/dev/null || true
systemd-run --user --unit browser-gpui-try --collect \
    -E WAYLAND_DISPLAY=wayland-1 -E RUST_LOG=browser=info,warn,browser::passkey_receipt=debug \
    --working-directory="$PWD" "$PWD/target/release/browser"
