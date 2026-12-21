#!/usr/bin/env bash
# One-time setup, run by tools/build.sh (only quick checks once everything is installed):
# Rust (rustup), espup + the Xtensa "esp" toolchain, ldproxy, ESP-IDF v5.5.1 (~/esp/esp-idf on Linux).
# CHIP=esp32p4: also ESP-IDF v5.5.7 (~/esp/esp-idf-v5.5.7, P4 revision v3 needs >= 5.5.2), tools/env.sh.
set -e
missing=()
for c in git curl cc python3 cmake ninja; do command -v $c >/dev/null || missing+=($c); done
python3 -c 'import venv, ensurepip' 2>/dev/null || missing+=(python3-venv)
if [ ${#missing[@]} -gt 0 ]; then
  echo "Thiếu: ${missing[*]}. Trên Ubuntu/Debian chạy:"
  echo "  sudo apt install -y git curl build-essential python3 python3-venv cmake ninja-build flex bison gperf ccache libffi-dev libssl-dev libusb-1.0-0"
  exit 1
fi

# run from $HOME: the repo's rust-toolchain.toml asks for the "esp" toolchain, not installed yet
cd ~
[ -f ~/.cargo/env ] && . ~/.cargo/env
if ! command -v rustup >/dev/null; then
  echo "== Cài Rust (rustup)"
  curl --proto '=https' -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable
  . ~/.cargo/env
fi
command -v espup >/dev/null || { echo "== Cài espup"; cargo install espup --locked; }
command -v ldproxy >/dev/null || { echo "== Cài ldproxy"; cargo install ldproxy --locked; }
if ! rustup toolchain list | grep -q '^esp'; then
  echo "== Cài toolchain Rust cho ESP32-S3 (espup)"
  espup install --targets esp32s3 --std
fi

# same default location as tools/env.sh
_esp=/Volumes/MDATA/esp
[ -d "$_esp/esp-idf" ] || _esp=$HOME/esp
IDF=${IDF_PATH:-$_esp/esp-idf}; VER=v5.5.1
[ "$CHIP" = esp32p4 ] && { IDF=${P4_IDF_PATH:-$_esp/esp-idf-v5.5.7}; VER=v5.5.7; }
if [ -d "$_esp/.espressif" ]; then TOOLS=${IDF_TOOLS_PATH:-$_esp/.espressif}; else TOOLS=${IDF_TOOLS_PATH:-$HOME/.espressif}; fi
if [ ! -f "$IDF/export.sh" ]; then
  echo "== Tải ESP-IDF $VER vào $IDF"
  mkdir -p "$(dirname "$IDF")"
  git clone -b $VER --recursive --depth 1 --shallow-submodules https://github.com/espressif/esp-idf.git "$IDF"
fi
if [ ! -d "$TOOLS/python_env" ] || [ ! -f "$IDF/.installed-${CHIP:-esp32s3}" ]; then
  echo "== Cài công cụ ESP-IDF cho ${CHIP:-esp32s3} vào $TOOLS"
  IDF_TOOLS_PATH=$TOOLS "$IDF/install.sh" ${CHIP:-esp32s3}
  touch "$IDF/.installed-${CHIP:-esp32s3}"
fi
