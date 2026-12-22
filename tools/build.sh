#!/usr/bin/env bash
# Build the firmware and produce flashable images:
#   S3 (default):        build/          bootloader.bin  partition-table.bin  ota_data_initial.bin  domus.bin (app, also for OTA)
#   P4 (--chip esp32p4): build/esp32p4/  same file names
# usage: tools/build.sh [--chip esp32s3|esp32p4] [cargo args, e.g. --features tunnel]
set -e
cd "$(dirname "$0")/.."
CHIP=${CHIP:-esp32s3}
if [ "$1" = "--chip" ]; then CHIP=$2; shift 2; fi
case $CHIP in
  esp32s3) TARGET=xtensa-esp32s3-espidf; OUT=build ;;
  esp32p4) TARGET=riscv32imafc-esp-espidf; OUT=build/esp32p4 ;;
  *) echo "chip không hỗ trợ: $CHIP (esp32s3 | esp32p4)"; exit 1 ;;
esac
export CHIP
bash tools/setup.sh # installs the toolchain on first run
. tools/env.sh
MCU=$CHIP cargo build --release --target $TARGET "$@"
T=target/$TARGET/release
if [ $CHIP = esp32p4 ]; then
  # components/idf_fixes/linker.lf: in flash (0x40...) this function can stop the chip at every start
  python - $T/domus <<'EOF'
import sys
from elftools.elf.elffile import ELFFile
at = ELFFile(open(sys.argv[1], "rb")).get_section_by_name(".symtab").get_symbol_by_name("esp_clk_init")[0]["st_value"]
if not 0x4FF00000 <= at < 0x4FFC0000:
    sys.exit(f"esp_clk_init nằm ở {at:#x}, không phải RAM trong: bản này có thể không khởi động được, không cài")
EOF
fi
mkdir -p $OUT
esptool.py --chip $CHIP elf2image --flash_mode dio --flash_freq 80m --flash_size 16MB \
  --elf-sha256-offset 0xb0 -o $OUT/domus.bin $T/domus >/dev/null
cp $T/bootloader.bin $OUT/
python $IDF_PATH/components/partition_table/gen_esp32part.py -q partitions.csv $OUT/partition-table.bin
python -c "open('$OUT/ota_data_initial.bin','wb').write(b'\xff'*0x2000)"
ls -l $OUT/*.bin
