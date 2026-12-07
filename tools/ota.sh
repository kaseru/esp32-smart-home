#!/bin/zsh
# Upload build/nvr-panel.bin to the device over Wi-Fi.  usage: tools/ota.sh [host]
H=${1:-nvr-panel.local}
cd "$(dirname $0)/.."
curl -sS -m 120 --data-binary @build/nvr-panel.bin -H 'Content-Type: application/octet-stream' ${OTA_AUTH:+-u admin:$OTA_AUTH} http://$H/ota
