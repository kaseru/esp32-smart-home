#!/usr/bin/env bash
# Build the firmware and produce flashable images in build/:
#   bootloader.bin  partition-table.bin  ota_data_initial.bin  nvr-panel.bin (app, also for OTA)
set -e
cd "$(dirname "$0")/.."
bash tools/setup.sh # installs the toolchain on first run
. tools/env.sh
cargo build --release "$@"
T=target/xtensa-esp32s3-espidf/release
mkdir -p build
esptool.py --chip esp32s3 elf2image --flash_mode dio --flash_freq 80m --flash_size 16MB \
  --elf-sha256-offset 0xb0 -o build/nvr-panel.bin $T/nvr-panel >/dev/null
cp $T/bootloader.bin build/
python $IDF_PATH/components/partition_table/gen_esp32part.py -q partitions.csv build/partition-table.bin
python -c "open('build/ota_data_initial.bin','wb').write(b'\xff'*0x2000)"
ls -l build/*.bin
