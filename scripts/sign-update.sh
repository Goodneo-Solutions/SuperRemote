#!/usr/bin/env bash
# SuperRemote (docs/DESIGN.md SRM42, §3.13): writes and signs the update list of a release.
#
#   scripts/sign-update.sh <version> <download-center-dir> [seed-file]
#
# <download-center-dir> is Superroute's public/downloads/superremote/ with the release's files
# already in it. Writes update.json and update.json.sig there, both signatures (Ed25519 and
# ML-DSA-65) by the release key, then checks them against the keys the app is built with
# (res/update-keys/). Run on the release Mac only: the seed never leaves it.
set -euo pipefail

VERSION="${1:?version, e.g. 0.6.0}"
DIR="${2:?the superremote directory of the download center}"
# The seed lives only in the release Mac's signing-keys store; give its path.
SEED="${3:?the seed file of the release key}"
KEY_ID="2026-12-superremote-update"
PREFIX="https://admin.superroute.ca/downloads/superremote/"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "not a stable version: $VERSION" >&2; exit 1; }
[[ -f "$SEED" ]] || { echo "no seed at $SEED" >&2; exit 1; }

# platform arch format file
ARTIFACTS=(
  "windows x86_64 exe SuperRemote-$VERSION-windows-x64.exe"
  "windows aarch64 exe SuperRemote-$VERSION-windows-arm64.exe"
  "macos aarch64 dmg SuperRemote.dmg"
  "linux x86_64 deb superremote-$VERSION-linux-x64.deb"
  "linux aarch64 deb superremote-$VERSION-linux-arm64.deb"
  "android aarch64 apk superremote.apk"
)

python3 - "$VERSION" "$DIR" "$KEY_ID" "$PREFIX" "${ARTIFACTS[@]}" <<'PY'
import datetime, hashlib, json, os, sys
version, folder, key_id, prefix, *rows = sys.argv[1:]
artifacts = []
for row in rows:
    platform, arch, fmt, name = row.split(" ", 3)
    path = os.path.join(folder, name)
    if not os.path.isfile(path):
        sys.exit(f"missing {path}")
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            digest.update(chunk)
    artifacts.append({"platform": platform, "arch": arch, "format": fmt, "url": prefix + name,
                      "file_name": name, "size": os.path.getsize(path), "sha256": digest.hexdigest()})
listing = {"schema_version": 1, "app": "superremote", "package_id": "superremote",
           "version": version, "release_id": version,
           "published_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
           "signature_key_id": key_id, "artifacts": artifacts}
with open(os.path.join(folder, "update.json"), "w") as f:
    json.dump(listing, f, indent=2)
    f.write("\n")
PY

cd "$ROOT"
cargo run -q -p hbb_common --example update_signer -- sign "$SEED" "$KEY_ID" "$DIR/update.json"
cargo run -q -p hbb_common --example update_signer -- verify "$ROOT/res/update-keys" "$KEY_ID" "$DIR/update.json"
echo "update.json and update.json.sig written for $VERSION"
