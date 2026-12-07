# Source me: activates the local ESP-IDF + the Xtensa Rust toolchain (espup).
export IDF_TOOLS_PATH=${IDF_TOOLS_PATH:-/Volumes/MDATA/esp/.espressif}
. ${IDF_PATH:-/Volumes/MDATA/esp/esp-idf}/export.sh >/dev/null 2>&1
[ -f ~/export-esp.sh ] && . ~/export-esp.sh
# Use the activated ESP-IDF instead of letting esp-idf-sys download its own copy.
export ESP_IDF_TOOLS_INSTALL_DIR=fromenv
