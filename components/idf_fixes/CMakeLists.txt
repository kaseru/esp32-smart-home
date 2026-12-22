# Repairs to ESP-IDF that need no change in the SDK itself (linker.lf says what). Empty on the S3.
idf_build_get_property(target IDF_TARGET)
if(target STREQUAL "esp32p4")
    idf_component_register(LDFRAGMENTS "linker.lf")
else()
    idf_component_register()
endif()
