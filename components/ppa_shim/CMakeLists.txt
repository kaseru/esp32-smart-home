# Picture scaler (PPA) of the ESP32-P4 for src/ppa.rs. Empty on the S3.
idf_build_get_property(target IDF_TARGET)
if(target STREQUAL "esp32p4")
    idf_component_register(SRCS "ppa_shim.c" PRIV_REQUIRES esp_driver_ppa esp_mm)
else()
    idf_component_register()
endif()
