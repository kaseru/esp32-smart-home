#!/usr/bin/env bash
# Pull the latest code, build, then upload build/domus.bin to the device over Wi-Fi.
# usage: tools/ota.sh [host]    OTA_AUTH=<admin password> [OTA_USER=admin]
set -e
H=${1:-domus.local}
cd "$(dirname "$0")/.."
git pull --ff-only
bash tools/build.sh
auth=()
[ -n "$OTA_AUTH" ] && auth=(-u "${OTA_USER:-admin}:$OTA_AUTH")
echo "Uploading to $H…"
curl -sS -f -m 120 --data-binary @build/domus.bin -H 'Content-Type: application/octet-stream' "${auth[@]}" "http://$H/ota"
echo
