# esp_h264 (trimmed, patched copy)

Copy of the component `espressif/esp_h264` **1.5.1** (upstream https://github.com/espressif/esp-h264-component,
commit `623c165805790e3acef668265f09a4a0f023fdff`, path `esp_h264`), kept for the ESP32-S3 software decoder only.
Why: fixed placement of the decoder's work buffers (small ones in internal RAM, big ones in PSRAM), see
plans/INTERNAL_RAM_PLAN.md stage 7.

Left out: examples, test apps, hardware encoder (`hw/`), the libraries of other chips and `libopenh264.a` (encoder,
9 MB; the panel only decodes). `CMakeLists.txt` no longer links openh264.

Patched:
- `sw/libs/esp32s3/libtinyh264.a`: made from the upstream file (sha256 starts `adb5293c8f563bb6`) with
  `xtensa-esp32s3-elf-objcopy --redefine-sym heap_caps_malloc_prefer=tinyh264_malloc_prefer
  --redefine-sym heap_caps_calloc_prefer=tinyh264_calloc_prefer`.
- `port/src/tinyh264_psram.c` (new): those two functions. Blocks up to 16 KB keep the library order (internal RAM
  first: in PSRAM they slow decoding down); bigger ones go to PSRAM first, so the ~57 KB blocks can no longer take
  most of the internal RAM when the decoder opens. Measurements in the file.

To update: take the new upstream component, copy the same parts, run the same objcopy, check with
`xtensa-esp32s3-elf-nm -u libtinyh264.a | grep prefer` that only the two `tinyh264_*` names are left.
