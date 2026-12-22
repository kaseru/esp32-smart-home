fn main() {
    println!("cargo:rustc-check-cfg=cfg(esp32p4)");
    println!("cargo:rustc-cfg=esp32p4"); // native pixels, styles built in
}
