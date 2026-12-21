# esp-homekit-sdk (copy)

Components `esp_hap_core`, `esp_hap_apple_profiles`, `esp_hap_platform`, `hkdf-sha`, `mu_srp` of
https://github.com/espressif/esp-homekit-sdk at commit `3b1229f` (2026-11-20, "idfv6-support"), MIT
licence (headers of each file). Not copied: `esp_hap_extras` (needs `esp_https_ota`), examples, tools,
`hkdf-sha/upstream/rfc6234.txt`.

Local changes (search for `nvr-panel` in the sources):

- `esp_hap_platform/src/hap_platform_keystore.c`: never erase the `nvs` partition. Upstream erases it
  when `nvs_flash_init_partition` reports no free pages, and "reset to factory" erases it whole; here
  that partition also holds Wi-Fi, Tuya, widget and rule settings. HomeKit data is removed per
  namespace (`hap_reset_pairings`).
- `esp_hap_core/src/esp_hap_mdns.c`: share the mDNS already running (`nvr-panel.local`, src/net.rs):
  accept `ESP_ERR_INVALID_STATE` from `mdns_init`, do not rename the host to "MyHost", do not
  `mdns_free` on `hap_stop`.
- `esp_hap_platform/src/esp_mfi_i2c.c`: include the ESP32-P4 `ets_sys.h` too (P4 build).
- `esp_hap_core/CMakeLists.txt`: version string fixed to the upstream commit instead of `git log`
  of this repository.

Build settings in `sdkconfig.defaults` (`CONFIG_HAP_HTTP_SERVER_PORT=51827`, 6 sockets). The Rust side
talks to it only through `components/hk_shim` (src/homekit.rs).
