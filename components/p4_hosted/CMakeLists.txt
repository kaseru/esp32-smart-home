# Empty component: only pulls esp_wifi_remote + esp_hosted (idf_component.yml) into the ESP32-P4 build.
# The P4 has no radio; Wi-Fi runs on the board's ESP32-C6 over SDIO (plans/P4_7INCH_PLAN.md stage 2).
# On the S3 the rules in idf_component.yml skip both, so nothing changes there.
idf_component_register()
