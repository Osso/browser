#!/bin/sh
# Build and restart a browser user unit, installing its desktop entry and icon.
#   (no option)  full build, unit browser-gpui-try, system WPE
#   --halcyon    full build, unit browser-gpui-try, private Halcyon engine
#   --agent      agent build (--no-default-features), unit browser-agent, system WPE
set -eu
cd "$(dirname "$0")"
app=browser
unit=browser-gpui-try
target="$PWD/target"
features=
case "$#:${1-}" in
    0:) ;;
    1:--halcyon)
        lib="$PWD/target/halcyon-engine/prefix/lib"
        for name in libWPEWebKit-2.0.so.1 libwpe_webgpu_native.so; do
            [ -r "$lib/$name" ] || { echo "Missing private engine: $lib/$name" >&2; exit 1; }
        done
        set -- -E "LD_LIBRARY_PATH=$lib"
        ;;
    1:--agent)
        # A separate target directory keeps the full release binary in place.
        app=browser-agent
        unit=browser-agent
        target="$PWD/target/agent"
        features=--no-default-features
        set --
        ;;
    *) echo "Usage: $0 [--halcyon | --agent]" >&2; exit 2 ;;
esac
cargo build --release --bins $features --target-dir "$target"
python3 scripts/build_browser_tls.py --target-dir "$target"
# The bar finds the window icon through the desktop file named after the
# app_id (APP_ID in src/main.rs: "browser", or "browser-agent" for the agent build).
install -Dm644 "assets/$app.svg" ~/.local/share/icons/hicolor/scalable/apps/"$app.svg"
install -Dm644 "assets/$app.desktop" ~/.local/share/applications/"$app.desktop"
systemctl --user stop "$unit" 2>/dev/null || true
systemd-run --user --unit "$unit" --collect \
    -E WAYLAND_DISPLAY=wayland-1 -E RUST_LOG=browser=info,warn,browser::passkey_receipt=debug \
    "$@" --working-directory="$PWD" "$target/release/browser"
