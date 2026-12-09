# Source me: activates the local ESP-IDF + the Xtensa Rust toolchain (espup).
# Default ESP-IDF location: /Volumes/MDATA/esp (macOS) if present, else ~/esp (Linux).
_esp=/Volumes/MDATA/esp
[ -d "$_esp/esp-idf" ] || _esp=$HOME/esp
export IDF_PATH=${IDF_PATH:-$_esp/esp-idf}
if [ -d "$_esp/.espressif" ]; then export IDF_TOOLS_PATH=${IDF_TOOLS_PATH:-$_esp/.espressif}; else export IDF_TOOLS_PATH=${IDF_TOOLS_PATH:-$HOME/.espressif}; fi
. "$IDF_PATH/export.sh" >/dev/null 2>&1
[ -f ~/export-esp.sh ] && . ~/export-esp.sh
[ -f ~/.cargo/env ] && . ~/.cargo/env
# Use the activated ESP-IDF instead of letting esp-idf-sys download its own copy.
export ESP_IDF_TOOLS_INSTALL_DIR=fromenv
