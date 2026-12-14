#!/bin/sh
# Build a browser, install its desktop entry and icon, and restart its user unit.
#   (no option)  full build, transient unit browser-gpui-try on wayland-1, system WPE
#   --halcyon    full build, transient unit browser-gpui-try, private Halcyon engine
#   --agent      agent build (--no-default-features) in target/agent, persistent unit
#                browser-agent in a headless Cage compositor, system WPE. When
#                $HOME/.deploy-agent exists, stage the artifacts there for the
#                host broker instead of installing locally.
set -eu
cd "$(dirname "$0")"
app=browser
target="$PWD/target"
features=
managed_agent=
staging=
staged_rev=
agent_timeout=${DEPLOY_AGENT_TIMEOUT:-120}

stage_agent_artifacts() {
    # The host broker owns install, restart and health checks. This sandbox
    # must not write ~/.local, a desktop entry or a user unit; it only stages
    # the three artifacts the broker installs.
    staging="$HOME/.deploy-agent"
    [ -d "$staging" ] || { echo "Managed staging directory is missing: $staging" >&2; exit 1; }
    for src in "$target/release/browser" "$target/release/browser-security-key" \
        "$target/browser-tls/libgiognutls.so"; do
        [ -r "$src" ] || { echo "Missing agent artifact: $src" >&2; exit 1; }
    done
    install -Dm755 "$target/release/browser" "$staging/bin/browser"
    install -Dm755 "$target/release/browser-security-key" "$staging/bin/browser-security-key"
    install -Dm644 "$target/browser-tls/libgiognutls.so" "$staging/browser-tls/libgiognutls.so"
}

publish_agent_request() {
    staged_rev=$(git rev-parse HEAD) || { echo "Cannot read the git revision to stage" >&2; exit 1; }
    [ "${#staged_rev}" -eq 40 ] || { echo "Unexpected git revision: $staged_rev" >&2; exit 1; }
    case $staged_rev in
        *[!0-9a-f]*) echo "Unexpected git revision: $staged_rev" >&2; exit 1 ;;
    esac
    browser_sha=$(sha256sum -- "$staging/bin/browser" | cut -d' ' -f1)
    key_sha=$(sha256sum -- "$staging/bin/browser-security-key" | cut -d' ' -f1)
    tls_sha=$(sha256sum -- "$staging/browser-tls/libgiognutls.so" | cut -d' ' -f1)
    for hash in "$browser_sha" "$key_sha" "$tls_sha"; do
        [ "${#hash}" -eq 64 ] || { echo "Unexpected SHA-256 for a staged artifact: $hash" >&2; exit 1; }
        case $hash in
            *[!0-9a-f]*) echo "Unexpected SHA-256 for a staged artifact: $hash" >&2; exit 1 ;;
        esac
    done
    python3 - "$staging" "$staged_rev" "$browser_sha" "$key_sha" "$tls_sha" <<'PY'
import json
import os
import sys
import tempfile
from pathlib import Path

staging = Path(sys.argv[1])
request = {
    'rev': sys.argv[2],
    'sha256': {
        'bin/browser': sys.argv[3],
        'bin/browser-security-key': sys.argv[4],
        'browser-tls/libgiognutls.so': sys.argv[5],
    },
}
# Write beside request.json, then rename, so the broker never reads a
# partial request. 0644: the broker reads it as another user.
handle, tmp_name = tempfile.mkstemp(prefix='.request.json.', dir=staging)
try:
    with os.fdopen(handle, 'w', encoding='utf-8') as tmp:
        json.dump(request, tmp, indent=2)
        tmp.write('\n')
        tmp.flush()
        os.fsync(tmp.fileno())
    os.chmod(tmp_name, 0o644)
    os.replace(tmp_name, staging / 'request.json')
except BaseException:
    try:
        os.unlink(tmp_name)
    except OSError:
        pass
    raise
PY
}

wait_for_agent_result() {
    # $1 is the SHA-256 of result.json as it was before the request was
    # published ('' when absent). The broker rewrites result.json per
    # request, so only a result with different bytes counts as fresh; a
    # stale result for this same rev must not satisfy a later request.
    python3 - "$staging" "$staged_rev" "$agent_timeout" "$1" <<'PY'
import hashlib
import json
import sys
import time
from pathlib import Path

staging = Path(sys.argv[1])
rev = sys.argv[2]
timeout = int(sys.argv[3])
previous_sha = sys.argv[4]
result_path = staging / 'result.json'
expected = {
    'bin/browser',
    'bin/browser-security-key',
    'browser-tls/libgiognutls.so',
}


def fresh_result():
    try:
        raw = result_path.read_bytes()
    except OSError:
        return None
    if hashlib.sha256(raw).hexdigest() == previous_sha:
        return None
    try:
        data = json.loads(raw)
    except (UnicodeDecodeError, json.JSONDecodeError):
        return None
    if not isinstance(data, dict) or data.get('rev') != rev:
        return None
    installed = data.get('installed')
    if not isinstance(installed, dict) or set(installed) != expected:
        return None
    for value in installed.values():
        if not isinstance(value, str) or len(value) != 64:
            return None
        try:
            int(value, 16)
        except ValueError:
            return None
    if data.get('status') not in ('deployed', 'refused', 'rolled-back'):
        return None
    return data


deadline = time.monotonic() + timeout
while True:
    result = fresh_result()
    if result is not None:
        status = result['status']
        print(f'deploy-agent: broker {status} rev={rev}')
        raise SystemExit(0 if status == 'deployed' else 1)
    if time.monotonic() >= deadline:
        print(f'deploy-agent: timed out after {timeout}s waiting for a fresh '
              f'result.json for rev={rev}', file=sys.stderr)
        raise SystemExit(1)
    time.sleep(0.25)
PY
}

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
        target="$PWD/target/agent"
        features=--no-default-features
        runtime="$HOME/.local/libexec/browser-agent"
        if [ -e "$HOME/.deploy-agent" ]; then
            [ -d "$HOME/.deploy-agent" ] || { echo "Managed staging path is not a directory: $HOME/.deploy-agent" >&2; exit 1; }
            managed_agent=1
        fi
        ;;
    *) echo "Usage: $0 [--halcyon | --agent]" >&2; exit 2 ;;
esac
cargo build --release --bins $features --target-dir "$target"
python3 scripts/build_browser_tls.py --target-dir "$target"

if [ -z "$managed_agent" ]; then
    # The theme can override the generic icon name "browser". Use the desktop entry's name.
    icon=$(awk -F= '$1 == "Icon" {print $2}' "assets/$app.desktop")
    theme="$HOME/.local/share/icons/hicolor"
    install -Dm644 "assets/$app.svg" "$theme/scalable/apps/${icon:?Missing desktop icon name}.svg"
    # GTK compares the theme root's timestamp with icon-theme.cache, not the subdirectory's.
    touch "$theme"
fi
desktop="$HOME/.local/share/applications/$app.desktop"

if [ "$app" = browser-agent ]; then
    if [ -n "$managed_agent" ]; then
        case $agent_timeout in
            ''|*[!0-9]*)
                echo "DEPLOY_AGENT_TIMEOUT must be a non-negative integer: $agent_timeout" >&2
                exit 2 ;;
        esac
        if [ "${#agent_timeout}" -gt 4 ] || [ "$agent_timeout" -gt 3600 ]; then
            echo "DEPLOY_AGENT_TIMEOUT must be at most 3600: $agent_timeout" >&2
            exit 2
        fi
        stage_agent_artifacts
        previous_result_sha=
        if [ -f "$staging/result.json" ]; then
            previous_result_sha=$(sha256sum -- "$staging/result.json" | cut -d' ' -f1)
        fi
        publish_agent_request
        wait_for_agent_result "$previous_result_sha"
        exit 0
    fi

    # The helper is a sibling of the executable; the TLS module is one directory up.
    install -Dm755 -t "$runtime/bin" "$target/release/browser" "$target/release/browser-security-key"
    install -Dm644 "$target/browser-tls/libgiognutls.so" "$runtime/browser-tls/libgiognutls.so"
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
