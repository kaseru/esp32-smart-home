#!/usr/bin/env bash
# Move a panel's data to another panel (S3 -> P4): config (NVR, Tuya, Zigbee gateway...), Cloudflare
# Tunnel token, accounts + login key (phones stay signed in), widgets, rules, Telegram, printer.
# The target keeps its own Wi-Fi, hardware tuning, touch calibration and 7" grid (unless it has none).
# Apple Home is not moved: pair the new panel again.
#
# usage: tools/migrate.sh SRC DST            e.g. tools/migrate.sh domus3.local domus.local
#   AUTH=admin:pass (default admin:$NVR_OTA_AUTH) - the source's admin; the target uses it too
#   when it already has accounts. Both panels need v0.7.62+ (/api/backup) and the LAN.
#   KEEP_SRC_TUNNEL=1 leaves the tunnel on the source; by default it is cleared there, otherwise
#   both panels answer the same domain in turn.
# Backups (secrets in clear!) go to ~/domus-backup/ (mode 600), never into the repo.
set -euo pipefail
SRC=${1:?nguồn, vd domus3.local}
DST=${2:?đích, vd domus.local}
AUTH=${AUTH:-admin:${NVR_OTA_AUTH:-}}
DIR=$HOME/domus-backup
TS=$(date +%Y%m%d-%H%M%S)
mkdir -p "$DIR" && chmod 700 "$DIR"
umask 077

get() { curl -sS -f -m 30 -u "$AUTH" "http://$1/api/backup" -o "$2"; }

echo "1/4 sao lưu $SRC"
get "$SRC" "$DIR/src-$SRC-$TS.json"
sleep 2
echo "2/4 sao lưu $DST (để khôi phục nếu cần)"
get "$DST" "$DIR/dst-$DST-$TS.json"

echo "3/4 khôi phục sang $DST"
python3 -I - "$DIR/src-$SRC-$TS.json" "$DIR/dst-$DST-$TS.json" "$DIR/restore-$TS.json" <<'EOF'
import json, sys
src, dst = (json.load(open(p)) for p in sys.argv[1:3])
keys = dict(src["keys"])
# the 7" layout belongs to the target; take the source's only when the target has none
if "grid" in dst["keys"]:
    for k in [k for k in keys if k == "grid" or k.startswith("grid_")]:
        del keys[k]
json.dump({"app": "domus", "keys": keys}, open(sys.argv[3], "w"))
print("   nguồn", src["version"], src["chip"], "->", sorted(keys))
EOF
sleep 2
curl -sS -f -m 30 -u "$AUTH" -H "Content-Type: application/json" --data-binary @"$DIR/restore-$TS.json" "http://$DST/api/restore"
echo

if [ "${KEEP_SRC_TUNNEL:-0}" != 1 ]; then
  sleep 2
  echo "4/4 tắt tunnel trên $SRC"
  curl -sS -f -m 30 -u "$AUTH" -H "Content-Type: application/json" -d '{"token":""}' "http://$SRC/api/tunnel"
  echo
else
  echo "4/4 giữ tunnel trên $SRC (KEEP_SRC_TUNNEL=1)"
fi
echo "Xong. $DST đang khởi động lại. Bản sao lưu: $DIR/*-$TS.json"
