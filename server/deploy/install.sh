#!/usr/bin/env bash
# Installs a released SuperRemote server (rendezvous: hbbs, relay: hbbr, share reader: superremote-share-reader) on a
# host as three systemd services, from binaries built on this machine (no Docker, no build on the host).
#
#   SUPERREMOTE_HOST=<public name> SUPERREMOTE_PROVIDER_KEY=<base64> SUPERREMOTE_SERVER_TOKEN=<token> \
#       server/deploy/install.sh <tag> <user@host> [ssh port, default 22]
#
# Builds the tag for glibc 2.17, copies the binaries to /opt/superremote/<name>-<tag>, points /opt/superremote/<name>
# at them, writes /etc/superremote/superremote.env once (the three settings above are required then) and restarts
# the services. The server keeps its key pair and its peer table in /var/lib/superremote; the key pair is made on
# the host at the first start and never leaves it. At the end the server's PUBLIC key is printed: it is what the apps
# name their server by.
#
#   SUPERREMOTE_HOST          the name clients reach this host by; given to them as the relay's address
#   SUPERREMOTE_PROVIDER_KEY  the provider's ML-DSA-65 public key for bindings and grants (docs/DESIGN.md §7.1)
#   SUPERREMOTE_SERVER_TOKEN  the token the server reports sessions with; the provider holds the same value
#   SUPERREMOTE_PROVIDER_API  where the provider takes the reports (default https://api.superroute.ca)
#
# The share reader reads the folders devices share, for the provider (docs/DESIGN.md §3.12). It uses the settings
# above and the server's own key files, runs below the other two in processor time and memory, and may stop without
# a connection noticing. The provider reaches it as https://<SUPERREMOTE_HOST>/v1/shares/ through the TLS front below.
#
# For browsers (web/) and the share reader, optional, kept in /etc/superremote/web.env once given:
#   SUPERREMOTE_WEB_SOURCE       the address range the host's TLS front reaches the services from, when it is not
#                                the loopback interface (a container network, e.g. 10.0.1.0/24)
#   SUPERREMOTE_WEB_TRAEFIK_DIR  the directory of a Traefik file provider on the host: the script writes
#                                superremote-web.yaml there, which serves wss://<SUPERREMOTE_HOST>/ws/id (rendezvous)
#                                and /ws/relay (relay), and https://<SUPERREMOTE_HOST>/v1/shares/ (share reader),
#                                with a certificate of the resolver SUPERREMOTE_WEB_RESOLVER
#                                (default letsencrypt) on the entry point SUPERREMOTE_WEB_ENTRYPOINT (default https),
#                                towards SUPERREMOTE_WEB_UPSTREAM (default host.docker.internal)
#
# Ports to open on the host: TCP 21115, 21116, 21117. The WebSocket ports (21118, 21119) and the share reader's
# (21120) are not for the outside: each service drops what reaches that port from outside the host before it starts,
# so that only a TLS front on the host itself can use it (a browser speaks WebSocket over TLS only). UDP 3479: the STUN server of hbbs
# that sQRTC learns public addresses from (SUPERREMOTE_STUN_PORT in superremote.env, 0 turns it off); no other UDP.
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
    cargo zigbuild --release --bin hbbs --bin hbbr --bin superremote-share-reader --target x86_64-unknown-linux-gnu.2.17 -q)
BIN="$ROOT/server/target/x86_64-unknown-linux-gnu/release"

# Through ssh itself: some hosts have no SFTP subsystem for scp.
for name in hbbs hbbr superremote-share-reader; do
    "${SSH[@]}" "cat > /tmp/superremote-$name-$VERSION" < "$BIN/$name"
done
"${SSH[@]}" "VERSION=$VERSION SUPERREMOTE_HOST=${SUPERREMOTE_HOST:-} SUPERREMOTE_PROVIDER_KEY=${SUPERREMOTE_PROVIDER_KEY:-} \
SUPERREMOTE_SERVER_TOKEN=${SUPERREMOTE_SERVER_TOKEN:-} SUPERREMOTE_PROVIDER_API=${SUPERREMOTE_PROVIDER_API:-https://api.superroute.ca} \
WEB_SOURCE=${SUPERREMOTE_WEB_SOURCE:-} WEB_TRAEFIK_DIR=${SUPERREMOTE_WEB_TRAEFIK_DIR:-} WEB_RESOLVER=${SUPERREMOTE_WEB_RESOLVER:-letsencrypt} \
WEB_ENTRYPOINT=${SUPERREMOTE_WEB_ENTRYPOINT:-https} WEB_UPSTREAM=${SUPERREMOTE_WEB_UPSTREAM:-host.docker.internal} bash -s" <<'REMOTE'
set -euo pipefail
S=""; [ "$(id -u)" -eq 0 ] || S="sudo -n"
$S mkdir -p /opt/superremote /etc/superremote /var/lib/superremote
id superremote >/dev/null 2>&1 || $S useradd --system --no-create-home --shell /usr/sbin/nologin superremote
$S chown superremote:superremote /var/lib/superremote
$S chmod 750 /var/lib/superremote
for name in hbbs hbbr superremote-share-reader; do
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
# The browsers' front: what was given now is kept; what was given before is used again.
if [ -n "$WEB_SOURCE$WEB_TRAEFIK_DIR" ]; then
    case "$WEB_SOURCE" in *[!0-9./]*) echo "SUPERREMOTE_WEB_SOURCE: an IPv4 range, e.g. 10.0.1.0/24" >&2; exit 1;; esac
    $S tee /etc/superremote/web.env >/dev/null <<ENV
WEB_SOURCE=$WEB_SOURCE
WEB_TRAEFIK_DIR=$WEB_TRAEFIK_DIR
WEB_RESOLVER=$WEB_RESOLVER
WEB_ENTRYPOINT=$WEB_ENTRYPOINT
WEB_UPSTREAM=$WEB_UPSTREAM
ENV
elif $S test -f /etc/superremote/web.env; then
    eval "$($S cat /etc/superremote/web.env)"
fi
ALLOW=""
[ -z "$WEB_SOURCE" ] || ALLOW="iptables -C INPUT -s $WEB_SOURCE -p tcp --dport %p -j ACCEPT 2>/dev/null || iptables -I INPUT -s $WEB_SOURCE -p tcp --dport %p -j ACCEPT;"
unit() { # name, description, command, port of the TLS front, further settings
    $S tee "/etc/systemd/system/$1.service" >/dev/null <<UNIT
[Unit]
Description=$2
After=network-online.target
Wants=network-online.target

[Service]
User=superremote
WorkingDirectory=/var/lib/superremote
EnvironmentFile=/etc/superremote/superremote.env
ExecStartPre=+/bin/sh -c "for t in iptables ip6tables; do command -v \$t >/dev/null || continue; \$t -C INPUT ! -i lo -p tcp --dport $4 -j DROP 2>/dev/null || \$t -I INPUT ! -i lo -p tcp --dport $4 -j DROP; done; ${ALLOW//%p/$4}"
ExecStart=$3
Restart=always
RestartSec=2
LimitNOFILE=1000000
${5:-}

[Install]
WantedBy=multi-user.target
UNIT
}
# "-k _": only clients that name this server by its own public key are served.
unit superremote-hbbr "SuperRemote relay server" "/opt/superremote/hbbr -k _" 21119
unit superremote-hbbs "SuperRemote rendezvous server" "/opt/superremote/hbbs -r \${SUPERREMOTE_HOST}:21117 -k _" 21118
# Off without a provider: it ends then, and is not started again. Out of memory, it is the one that goes.
unit superremote-share-reader "SuperRemote share reader" "/opt/superremote/superremote-share-reader" 21120 \
"Restart=on-failure
Nice=10
CPUWeight=20
IOWeight=20
MemoryMax=512M
OOMScoreAdjust=500"
if [ -n "$WEB_TRAEFIK_DIR" ]; then
    WEB_HOST="$($S sed -n 's/^SUPERREMOTE_HOST=//p' /etc/superremote/superremote.env)"
    $S tee "$WEB_TRAEFIK_DIR/superremote-web.yaml" >/dev/null <<YAML
# SuperRemote for browsers: the rendezvous and relay WebSockets behind TLS. Written by server/deploy/install.sh.
http:
  routers:
    superremote-web-id:
      entryPoints:
        - $WEB_ENTRYPOINT
      rule: Host(\`$WEB_HOST\`) && Path(\`/ws/id\`)
      service: superremote-web-id
      tls:
        certresolver: $WEB_RESOLVER
    superremote-web-relay:
      entryPoints:
        - $WEB_ENTRYPOINT
      rule: Host(\`$WEB_HOST\`) && Path(\`/ws/relay\`)
      service: superremote-web-relay
      tls:
        certresolver: $WEB_RESOLVER
    superremote-shares:
      entryPoints:
        - $WEB_ENTRYPOINT
      rule: Host(\`$WEB_HOST\`) && PathPrefix(\`/v1/shares/\`)
      service: superremote-shares
      tls:
        certresolver: $WEB_RESOLVER
  services:
    superremote-web-id:
      loadBalancer:
        servers:
          - url: "http://$WEB_UPSTREAM:21118"
    superremote-web-relay:
      loadBalancer:
        servers:
          - url: "http://$WEB_UPSTREAM:21119"
    superremote-shares:
      loadBalancer:
        servers:
          - url: "http://$WEB_UPSTREAM:21120"
YAML
fi
$S systemctl daemon-reload
$S systemctl enable superremote-hbbr superremote-hbbs superremote-share-reader >/dev/null 2>&1
# The rendezvous server first: it makes the key pair the relay reads.
$S systemctl restart superremote-hbbs
for i in $(seq 1 20); do
    $S test -s /var/lib/superremote/id_ed25519.pub && break
    sleep 1
done
$S systemctl restart superremote-hbbr
# Last, and without a say in whether the server is up: no connection needs it.
$S systemctl restart superremote-share-reader || true
for i in $(seq 1 30); do
    if $S systemctl is-active --quiet superremote-hbbs && $S systemctl is-active --quiet superremote-hbbr \
        && (exec 3<>/dev/tcp/127.0.0.1/21116) 2>/dev/null && (exec 3<>/dev/tcp/127.0.0.1/21117) 2>/dev/null \
        && [ "$i" -ge 15 ]; then
        # Fifteen seconds in: past the rendezvous server's own check of itself, which ends it when it fails.
        echo "SuperRemote server $VERSION is running."
        echo "Server public key (for the apps): $($S cat /var/lib/superremote/id_ed25519.pub)"
        echo "Post-quantum identity pin (RS_PQ_PIN / server-pq-pin): $($S cat /var/lib/superremote/id_mldsa65.pin 2>/dev/null)"
        if $S systemctl is-active --quiet superremote-share-reader; then
            echo "Share reader: running; the provider reaches it at https://$($S sed -n 's/^SUPERREMOTE_HOST=//p' /etc/superremote/superremote.env)"
        else
            echo "Share reader: NOT running (journalctl -u superremote-share-reader)" >&2
        fi
        exit 0
    fi
    sleep 1
done
echo "the SuperRemote server did not come up on 21116 / 21117" >&2
$S journalctl -u superremote-hbbs -u superremote-hbbr -n 30 --no-pager >&2 || true
exit 1
REMOTE
