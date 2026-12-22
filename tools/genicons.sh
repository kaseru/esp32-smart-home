#!/usr/bin/env bash
# Regenerate the widget icons (src/fonts/icon_*.rs) from Phosphor Icons, fill weight (MIT).
# usage: tools/genicons.sh <dir>   dir = package/src/fill of the npm package @phosphor-icons/web 2.1.1
# A new icon: add its name here and its code point (style.css) in src/icons.rs.
set -e
cd "$(dirname "$0")/.."
ICONS=battery-full,battery-low,bell-ringing,chart-line,door,door-open,drop,drop-half,fan,fire,flask,garage,gauge,lamp,leaf,lightbulb,lightning,lock-key,lock-key-open,oven,person,person-simple-run,plug,power,shower,snowflake,speaker-high,sun,television,thermometer,thermometer-cold,thermometer-hot,warning,washing-machine
for s in 20 26 40; do
  python3 tools/genfont.py "$1/Phosphor-Fill.ttf" $s icon_$s src/fonts/icon_$s.rs "icons:$ICONS"
done
