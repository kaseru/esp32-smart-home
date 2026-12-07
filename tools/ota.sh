#!/bin/zsh
# Upload build/nvr-panel.bin to the device over Wi-Fi.
# usage: tools/ota.sh [host]    OTA_AUTH=<admin password> [OTA_USER=admin]
H=${1:-nvr-panel.local}
cd "$(dirname $0)/.."
auth=()
[ -n "$OTA_AUTH" ] && auth=(-u "${OTA_USER:-admin}:$OTA_AUTH")
curl -sS -m 120 --data-binary @build/nvr-panel.bin -H 'Content-Type: application/octet-stream' "${auth[@]}" "http://$H/ota"
