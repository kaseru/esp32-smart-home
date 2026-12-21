# Source me: activates the local ESP-IDF + the Rust "esp" toolchain (espup).
# Default ESP-IDF location: /Volumes/MDATA/esp (macOS) if present, else ~/esp (Linux).
# CHIP=esp32s3 (default) or CHIP=esp32p4. The P4 build needs ESP-IDF >= 5.5.2 (chip revision v3):
# it uses $P4_IDF_PATH, default <esp>/esp-idf-v5.5.7; the S3 build stays on <esp>/esp-idf (v5.5.1).
export CHIP=${CHIP:-esp32s3}
_esp=/Volumes/MDATA/esp
[ -d "$_esp/esp-idf" ] || _esp=$HOME/esp
if [ "$CHIP" = esp32p4 ]; then
  export IDF_PATH=${P4_IDF_PATH:-$_esp/esp-idf-v5.5.7}
else
  export IDF_PATH=${IDF_PATH:-$_esp/esp-idf}
fi
if [ -d "$_esp/.espressif" ]; then export IDF_TOOLS_PATH=${IDF_TOOLS_PATH:-$_esp/.espressif}; else export IDF_TOOLS_PATH=${IDF_TOOLS_PATH:-$HOME/.espressif}; fi
. "$IDF_PATH/export.sh" >/dev/null 2>&1
[ -f ~/export-esp.sh ] && . ~/export-esp.sh
[ -f ~/.cargo/env ] && . ~/.cargo/env
# Use the activated ESP-IDF instead of letting esp-idf-sys download its own copy.
export ESP_IDF_TOOLS_INSTALL_DIR=fromenv
