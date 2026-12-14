#!/bin/sh
# Build a browser, install its desktop entry and icon, and restart its user unit.
#   (no option)  full build, transient unit browser-gpui-try on wayland-1, system WPE
#   --halcyon    full build, transient unit browser-gpui-try, private Halcyon engine
#   --agent      agent build (--no-default-features) in target/agent, persistent unit
#                browser-agent in a headless Cage compositor, system WPE
set -eu
cd "$(dirname "$0")"
app=browser
target="$PWD/target"
features=
halcyon_stage=
case "$#:${1-}" in
    0:) ;;
    1:--halcyon)
        if [ -d "$HOME/.deploy-aso" ]; then
            halcyon_stage="$HOME/.deploy-aso"
            halcyon_source="$target/halcyon-engine/image/home/osso/.local/libexec/browser/halcyon"
            lib="$halcyon_source/lib"
        else
            lib="$target/halcyon-engine/prefix/lib"
        fi
        for name in libWPEWebKit-2.0.so.1 libwpe_webgpu_native.so; do
            [ -r "$lib/$name" ] || { echo "Missing private engine: $lib/$name" >&2; exit 1; }
        done
        set -- -E "LD_LIBRARY_PATH=$lib"
        ;;
    1:--agent)
        # A separate target directory keeps the full release binary in place.
        app=browser-agent
        target="$PWD/target/agent"
        features=--no-default-features
        runtime="$HOME/.local/libexec/browser-agent"
        ;;
    *) echo "Usage: $0 [--halcyon | --agent]" >&2; exit 2 ;;
esac
cargo build --release --bins $features --target-dir "$target"
python3 scripts/build_browser_tls.py --target-dir "$target"
if [ "$app" = browser-agent ]; then
    stage="$HOME/.deploy-agent"
    if [ -d "$stage" ]; then
        [ ! -e "$stage/request.json" ] || { echo 'Agent deployment pending' >&2; exit 1; }
        runtime=$stage
    fi
    # The helper is a sibling of the executable; the TLS module is one directory up.
    install -Dm755 -t "$runtime/bin" "$target/release/browser" "$target/release/browser-security-key"
    install -Dm644 "$target/browser-tls/libgiognutls.so" "$runtime/browser-tls/libgiognutls.so"
    if [ "$runtime" = "$stage" ]; then
        revision=$(git rev-parse HEAD)
        exec python3 scripts/request_agent_deploy.py "$stage" "$revision"
    fi
fi

if [ -n "$halcyon_stage" ]; then
    [ ! -e "$halcyon_stage/request.json" ] || { echo 'Halcyon deployment pending' >&2; exit 1; }
    # install dereferences symlinks (libWPEWebKit-2.0.so.1) and replaces any
    # destination symlink with a regular file, so staging holds regular files only.
    install -Dm755 -t "$halcyon_stage/bin" "$target/release/browser" "$target/release/browser-security-key"
    install -Dm644 "$target/browser-tls/libgiognutls.so" "$halcyon_stage/browser-tls/libgiognutls.so"
    install -Dm755 -t "$halcyon_stage/halcyon/libexec/wpe-webkit-2.0" \
        "$halcyon_source/libexec/wpe-webkit-2.0/WPEWebProcess" \
        "$halcyon_source/libexec/wpe-webkit-2.0/WPENetworkProcess" \
        "$halcyon_source/libexec/wpe-webkit-2.0/WPEGPUProcess"
    install -Dm644 "$halcyon_source/lib/libWPEWebKit-2.0.so.1" "$halcyon_stage/halcyon/lib/libWPEWebKit-2.0.so.1"
    install -Dm644 "$halcyon_source/lib/libwpe_webgpu_native.so" "$halcyon_stage/halcyon/lib/libwpe_webgpu_native.so"
    install -Dm644 "$halcyon_source/lib/wpe-webkit-2.0/injected-bundle/libWPEInjectedBundle.so" "$halcyon_stage/halcyon/lib/wpe-webkit-2.0/injected-bundle/libWPEInjectedBundle.so"
    install -Dm644 "$halcyon_source/share/wpe-webkit-2.0/inspector.gresource" "$halcyon_stage/halcyon/share/wpe-webkit-2.0/inspector.gresource"
    revision=$(git rev-parse HEAD)
    exec python3 scripts/request_agent_deploy.py "$halcyon_stage" "$revision" aso
fi

# The theme can override the generic icon name "browser". Use the desktop entry's name.
icon=$(awk -F= '$1 == "Icon" {print $2}' "assets/$app.desktop")
theme="$HOME/.local/share/icons/hicolor"
install -Dm644 "assets/$app.svg" "$theme/scalable/apps/${icon:?Missing desktop icon name}.svg"
# GTK compares the theme root's timestamp with icon-theme.cache, not the subdirectory's.
touch "$theme"
desktop="$HOME/.local/share/applications/$app.desktop"

if [ "$app" = browser-agent ]; then
    install -d "${desktop%/*}"
    agent_browser="$runtime/bin/browser" envsubst '$agent_browser' <"assets/$app.desktop" >"$desktop"

    # Agents reach it only through browser-cli (`--browser agent`); use
    # `browser-cli screenshot` to see it. There is no VNC.
    unit_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
    mkdir -p "$unit_dir"
    cat >"$unit_dir/browser-agent.service" <<EOF
[Unit]
Description=Agent browser in headless Cage, for browser-cli --browser agent

[Service]
Type=exec
# The WebKit sandbox makes /var/tmp a symlink. Keep its runtime mounts in /tmp.
Environment=TMPDIR=/tmp
Environment=WLR_BACKENDS=headless
Environment=WLR_RENDERER=gles2
Environment=WLR_LIBINPUT_NO_DEVICES=1
Environment=WLR_HEADLESS_OUTPUTS=1
Environment=RUST_LOG=browser=info,warn
WorkingDirectory=$runtime
ExecStart=/usr/bin/cage -d -- "$runtime/bin/browser"
Restart=on-failure
RestartSec=3

[Install]
WantedBy=default.target
EOF
    systemctl --user daemon-reload
    systemctl --user enable browser-agent.service
    systemctl --user restart browser-agent.service
    exit 0
fi

install -Dm644 "assets/$app.desktop" "$desktop"
systemctl --user stop browser-gpui-try 2>/dev/null || true
systemd-run --user --unit browser-gpui-try --collect \
    -E WAYLAND_DISPLAY=wayland-1 -E RUST_LOG=browser=info,warn,browser::passkey_receipt=debug \
    "$@" --working-directory="$PWD" "$target/release/browser"
