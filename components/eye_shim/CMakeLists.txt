# On-board camera of the ESP32-P4 7" board (src/presence.rs): MIPI-CSI + ISP capture. Empty on the S3.
idf_build_get_property(target IDF_TARGET)
if(target STREQUAL "esp32p4")
    idf_component_register(SRCS "eye_shim.c" PRIV_REQUIRES spi_flash esp_driver_isp esp_driver_jpeg esp_mm heap hal esp_hw_support)
else()
    idf_component_register()
endif()
