#!/bin/zsh
# Flash over the CH340 port. The board has no auto-reset and a GPIO2 power latch:
# power-cycle it into download mode (hold BOOT + power), this script latches power and flashes.
# Run tools/build.sh first.  ERASE=1 erases the whole flash (config included).
# CHIP=esp32p4: the P4 7" board on its USB-Serial/JTAG port (auto reset, no latch), images from build/esp32p4
# (tools/build.sh --chip esp32p4). Its bootloader goes at 0x2000, not 0x0.
cd "$(dirname $0)/.."
if [ "$CHIP" = esp32p4 ]; then
  . tools/env.sh
  P=${PORT:-/dev/ttyACM0}; B=build/esp32p4
  [ -n "$ERASE" ] && esptool.py --chip esp32p4 --port $P erase_flash
  esptool.py --chip esp32p4 --port $P -b 921600 write_flash --flash_mode dio --flash_freq 80m --flash_size 16MB \
    0x2000 $B/bootloader.bin 0x8000 $B/partition-table.bin 0xf000 $B/ota_data_initial.bin 0x20000 $B/domus.bin \
    2>&1 | tr '\r' '\n' | grep -E 'Chip is|Erasing|Wrote|Hash|fatal|error|Leaving'
  exit
fi
. tools/env.sh
P=${PORT:-/dev/cu.wchusbserial1420}
if [ "$1" != "--now" ]; then
  for i in $(seq 1 3000); do [ -e $P ] || break; perl -e 'select(undef,undef,undef,0.3)'; done
  echo "port gone $(date +%T)"
fi
for i in $(seq 1 3000); do [ -e $P ] && break; perl -e 'select(undef,undef,undef,0.3)'; done
echo "PORT UP $(date +%T)"; perl -e 'select(undef,undef,undef,0.5)'
E() { esptool.py --chip esp32s3 --port $P --before no_reset --after no_reset --no-stub "$@" 2>&1 | grep -E 'Wrote|fatal|error'; }
E write_mem 0x6000455C 0x100 0xFFFFFFFF
E write_mem 0x60004008 0x4 0x4
E write_mem 0x60004024 0x4 0x4
E write_mem 0x6000900C 0x1000 0x7000
echo "LATCHED $(date +%T)"
esptool.py --chip esp32s3 --port $P -b 230400 --before no_reset --after no_reset write_flash ${ERASE:+--erase-all} \
  --flash_mode dio --flash_freq 80m --flash_size 16MB \
  0x0 build/bootloader.bin 0x8000 build/partition-table.bin 0xf000 build/ota_data_initial.bin 0x20000 build/domus.bin \
  2>&1 | tr '\r' '\n' | grep -E 'Chip is|Erasing|Wrote|Hash|fatal|error|Leaving'
echo "FLASH DONE $(date +%T)"
