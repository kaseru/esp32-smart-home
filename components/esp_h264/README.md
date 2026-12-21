# esp_h264 (trimmed, patched copy)

Copy of the component `espressif/esp_h264` **1.5.1** (upstream https://github.com/espressif/esp-h264-component,
commit `623c165805790e3acef668265f09a4a0f023fdff`, path `esp_h264`), kept for the software decoder of the ESP32-S3
and ESP32-P4 (revision v3.x only) builds.
Why: fixed placement of the decoder's work buffers (small ones in internal RAM, big ones in PSRAM), see
plans/INTERNAL_RAM_PLAN.md stage 7.

Left out: examples, test apps, hardware encoder (`hw/`), the libraries of other chips (apart from esp32p4) and `libopenh264.a` (encoder,
9 MB; the panel only decodes). `CMakeLists.txt` no longer links openh264.

Patched:
- `sw/libs/esp32s3/libtinyh264.a`: made from the upstream file (sha256 starts `adb5293c8f563bb6`) with
  `xtensa-esp32s3-elf-objcopy --redefine-sym heap_caps_malloc_prefer=tinyh264_malloc_prefer
  --redefine-sym heap_caps_calloc_prefer=tinyh264_calloc_prefer`.
- `sw/libs/esp32p4/libtinyh264.a` (P4 rev v3.x): from the upstream file (sha256 starts `7bd11a447d7f3fe1`), same two
  renames. `riscv32-esp-elf-objcopy` (esp-14.2.0) stops on `esp_h264_deblocking.S.obj` (relocation type 0xbf, P4 PIE
  instructions), so the archive was unpacked, only the six members that call `heap_caps_*_prefer` were renamed, and
  the archive was packed again in the same member order. The v1.x library (`esp32p4_less_v3`) is not copied.
- `CMakeLists.txt`: the P4 `hw/` (hardware encoder) part is skipped when the folder is missing (it is not copied).
- `port/src/tinyh264_psram.c` (new): those two functions. Blocks up to 16 KB keep the library order (internal RAM
  first: in PSRAM they slow decoding down); bigger ones go to PSRAM first, so the ~57 KB blocks can no longer take
  most of the internal RAM when the decoder opens. Measurements in the file.

To update: take the new upstream component, copy the same parts, run the same objcopy, check with
`xtensa-esp32s3-elf-nm -u libtinyh264.a | grep prefer` that only the two `tinyh264_*` names are left.
