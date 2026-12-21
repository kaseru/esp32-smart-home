use std::io::Write;

fn main() {
    embuild::espidf::sysenv::output();
    // `#[cfg(esp32p4)]` in src/: the chip comes from MCU (tools/build.sh --chip, default esp32s3 in .cargo/config.toml)
    println!("cargo:rustc-check-cfg=cfg(esp32p4)");
    println!("cargo:rerun-if-env-changed=MCU");
    if std::env::var("MCU").as_deref() == Ok("esp32p4") {
        println!("cargo:rustc-cfg=esp32p4");
    }
    web_page();
    // libtinyh264's notify to h264FilterTask goes through cam::__wrap_xTaskGenericNotify.
    println!("cargo:rustc-link-arg=-Wl,--wrap=xTaskGenericNotify");
}

/// The web page is served gzip-compressed with an ETag (src/web.rs): 260 KB -> ~55 KB per load,
/// less to encrypt through the Cloudflare Tunnel and less Wi-Fi time on the LAN. Compressed here,
/// once, so the chip never spends CPU on it.
fn web_page() {
    const SRC: &str = "src/web/index.html";
    println!("cargo:rerun-if-changed={SRC}");
    let page = std::fs::read(SRC).expect("read index.html");
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    gz.write_all(&page).unwrap();
    let gz = gz.finish().unwrap();
    // FNV-1a 64 of the page: changes with every edit, so a new firmware never serves a stale copy
    let hash = page.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3));
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(out.join("index.html.gz"), gz).unwrap();
    // weak ETag: Cloudflare re-compresses the page and drops strong ETags, weak ones it keeps
    std::fs::write(out.join("index.etag"), format!("W/\"{hash:016x}\"")).unwrap();
}
