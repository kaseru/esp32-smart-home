fn main() {
    embuild::espidf::sysenv::output();
    // libtinyh264's notify to h264FilterTask goes through cam::__wrap_xTaskGenericNotify.
    println!("cargo:rustc-link-arg=-Wl,--wrap=xTaskGenericNotify");
}
