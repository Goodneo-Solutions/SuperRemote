#!/usr/bin/env bash
# Installs a released SuperRemote server (rendezvous: hbbs, relay: hbbr) on a host as two systemd services, from
# binaries built on this machine (no Docker, no build on the host).
#
#   SUPERREMOTE_HOST=<public name> SUPERREMOTE_PROVIDER_KEY=<base64> SUPERREMOTE_SERVER_TOKEN=<token> \
#       server/deploy/install.sh <tag> <user@host> [ssh port, default 22]
#
# Builds the tag for glibc 2.17, copies both binaries to /opt/superremote/<name>-<tag>, points /opt/superremote/<name>
# at them, writes /etc/superremote/superremote.env once (the three settings above are required then) and restarts
# both services. The server keeps its key pair and its peer table in /var/lib/superremote; the key pair is made on
# the host at the first start and never leaves it. At the end the server's PUBLIC key is printed: it is what the apps
# name their server by.
#
#   SUPERREMOTE_HOST          the name clients reach this host by; given to them as the relay's address
#   SUPERREMOTE_PROVIDER_KEY  the provider's ML-DSA-65 public key for bindings and grants (docs/DESIGN.md §7.1)
#   SUPERREMOTE_SERVER_TOKEN  the token the server reports sessions with; the provider holds the same value
#   SUPERREMOTE_PROVIDER_API  where the provider takes the reports (default https://api.superroute.ca)
#
# Ports to open on the host: TCP 21115, 21116, 21117. The WebSocket ports (21118, 21119) have no key exchange of
# their own: each service drops what reaches its WebSocket port from outside the host before it starts, so that
# only a TLS front on the host itself can use it. UDP is not used.
set -euo pipefail

VERSION="${1:?usage: server/deploy/install.sh <tag> <user@host> [ssh port]}"
TARGET="${2:?usage: server/deploy/install.sh <tag> <user@host> [ssh port]}"
PORT="${3:-22}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
SSH=(ssh -o BatchMode=yes -p "$PORT")
[ -z "${SSH_KEY:-}" ] || SSH+=(-i "$SSH_KEY")
SSH+=("$TARGET")

git -C "$ROOT" rev-parse --verify --quiet "refs/tags/$VERSION" >/dev/null || { echo "no tag $VERSION" >&2; exit 1; }
WORK="$(mktemp -d)"
trap 'git -C "$ROOT" worktree remove --force "$WORK/src" 2>/dev/null || true; rm -rf "$WORK"' EXIT
git -C "$ROOT" worktree add -q --detach "$WORK/src" "$VERSION"
# libsodium is built from source for the host's target: its archive has to be made by an archiver that knows the
# target's object files, which this machine's own `ar` may not.
mkdir "$WORK/bin"
printf '#!/bin/sh\nexec zig ar "$@"\n' > "$WORK/bin/ar"
printf '#!/bin/sh\nexec zig ranlib "$@"\n' > "$WORK/bin/ranlib"
chmod +x "$WORK/bin/ar" "$WORK/bin/ranlib"
(cd "$WORK/src/server" && AR="$WORK/bin/ar" RANLIB="$WORK/bin/ranlib" CARGO_TARGET_DIR="$ROOT/server/target" \
    cargo zigbuild --release --bin hbbs --bin hbbr --target x86_64-unknown-linux-gnu.2.17 -q)
BIN="$ROOT/server/target/x86_64-unknown-linux-gnu/release"

# Through ssh itself: some hosts have no SFTP subsystem for scp.
for name in hbbs hbbr; do
    "${SSH[@]}" "cat > /tmp/superremote-$name-$VERSION" < "$BIN/$name"
done
"${SSH[@]}" "VERSION=$VERSION SUPERREMOTE_HOST=${SUPERREMOTE_HOST:-} SUPERREMOTE_PROVIDER_KEY=${SUPERREMOTE_PROVIDER_KEY:-} \
SUPERREMOTE_SERVER_TOKEN=${SUPERREMOTE_SERVER_TOKEN:-} SUPERREMOTE_PROVIDER_API=${SUPERREMOTE_PROVIDER_API:-https://api.superroute.ca} bash -s" <<'REMOTE'
set -euo pipefail
S=""; [ "$(id -u)" -eq 0 ] || S="sudo -n"
$S mkdir -p /opt/superremote /etc/superremote /var/lib/superremote
id superremote >/dev/null 2>&1 || $S useradd --system --no-create-home --shell /usr/sbin/nologin superremote
$S chown superremote:superremote /var/lib/superremote
$S chmod 750 /var/lib/superremote
for name in hbbs hbbr; do
    $S install -m 0755 "/tmp/superremote-$name-$VERSION" "/opt/superremote/$name-$VERSION"
    rm -f "/tmp/superremote-$name-$VERSION"
    $S ln -sfn "/opt/superremote/$name-$VERSION" "/opt/superremote/$name"
done
if [ ! -f /etc/superremote/superremote.env ]; then
    for setting in SUPERREMOTE_HOST SUPERREMOTE_PROVIDER_KEY SUPERREMOTE_SERVER_TOKEN; do
        [ -n "${!setting}" ] || { echo "first install: set $setting" >&2; exit 1; }
    done
    $S tee /etc/superremote/superremote.env >/dev/null <<ENV
SUPERREMOTE_HOST=$SUPERREMOTE_HOST
SUPERREMOTE_PROVIDER_KEY=$SUPERREMOTE_PROVIDER_KEY
SUPERREMOTE_PROVIDER_API=$SUPERREMOTE_PROVIDER_API
SUPERREMOTE_SERVER_TOKEN=$SUPERREMOTE_SERVER_TOKEN
ENV
    $S chmod 640 /etc/superremote/superremote.env
    $S chown root:superremote /etc/superremote/superremote.env
fi
unit() { # name, description, command, WebSocket port
    $S tee "/etc/systemd/system/$1.service" >/dev/null <<UNIT
[Unit]
Description=$2
After=network-online.target
Wants=network-online.target

[Service]
User=superremote
WorkingDirectory=/var/lib/superremote
EnvironmentFile=/etc/superremote/superremote.env
ExecStartPre=+/bin/sh -c "for t in iptables ip6tables; do command -v \$t >/dev/null || continue; \$t -C INPUT ! -i lo -p tcp --dport $4 -j DROP 2>/dev/null || \$t -I INPUT ! -i lo -p tcp --dport $4 -j DROP; done"
ExecStart=$3
Restart=always
RestartSec=2
LimitNOFILE=1000000

[Install]
WantedBy=multi-user.target
UNIT
}
# "-k _": only clients that name this server by its own public key are served.
unit superremote-hbbr "SuperRemote relay server" "/opt/superremote/hbbr -k _" 21119
unit superremote-hbbs "SuperRemote rendezvous server" "/opt/superremote/hbbs -r \${SUPERREMOTE_HOST}:21117 -k _" 21118
$S systemctl daemon-reload
$S systemctl enable superremote-hbbr superremote-hbbs >/dev/null 2>&1
# The rendezvous server first: it makes the key pair the relay reads.
$S systemctl restart superremote-hbbs
for i in $(seq 1 20); do
    $S test -s /var/lib/superremote/id_ed25519.pub && break
    sleep 1
done
$S systemctl restart superremote-hbbr
for i in $(seq 1 30); do
    if $S systemctl is-active --quiet superremote-hbbs && $S systemctl is-active --quiet superremote-hbbr \
        && (exec 3<>/dev/tcp/127.0.0.1/21116) 2>/dev/null && (exec 3<>/dev/tcp/127.0.0.1/21117) 2>/dev/null \
        && [ "$i" -ge 15 ]; then
        # Fifteen seconds in: past the rendezvous server's own check of itself, which ends it when it fails.
        echo "SuperRemote server $VERSION is running."
        echo "Server public key (for the apps): $($S cat /var/lib/superremote/id_ed25519.pub)"
        exit 0
    fi
    sleep 1
done
echo "the SuperRemote server did not come up on 21116 / 21117" >&2
$S journalctl -u superremote-hbbs -u superremote-hbbr -n 30 --no-pager >&2 || true
exit 1
REMOTE
