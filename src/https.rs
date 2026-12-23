//! GET over HTTPS from the public services of the 7" tiles (weather.rs, air.rs, market.rs): the certificate is checked,
//! the mbedTLS buffers are in PSRAM. One connection, kept while the same host is asked again.

use std::time::Duration;

use esp_idf_svc::http::client::{Configuration, EspHttpConnection};
use esp_idf_svc::http::Method;

/// For one host: a kept connection cannot go to another one.
pub struct Client {
    who: &'static str,
    conn: Option<EspHttpConnection>,
}

impl Client {
    /// `who` = name of the service in error messages.
    pub fn new(who: &'static str) -> Client {
        Client { who, conn: None }
    }

    /// (status, body); an answer longer than `max` bytes is an error.
    pub fn get(&mut self, url: &str, max: usize) -> Result<(u16, Vec<u8>), String> {
        let r = self.once(url, max);
        if r.is_err() {
            self.conn = None; // not read to its end, or broken
        }
        r
    }

    fn once(&mut self, url: &str, max: usize) -> Result<(u16, Vec<u8>), String> {
        let who = self.who;
        let neterr = |what: &str, e: esp_idf_svc::sys::EspError| format!("Không kết nối được {who} ({what}: {e}). Thiết bị cần ra được Internet.");
        if self.conn.is_none() {
            let c = EspHttpConnection::new(&Configuration {
                timeout: Some(Duration::from_secs(15)),
                buffer_size: Some(2048),
                buffer_size_tx: Some(1024),
                crt_bundle_attach: Some(esp_idf_svc::sys::esp_crt_bundle_attach),
                keep_alive_enable: true,
                ..Default::default()
            })
            .map_err(|e| format!("Không tạo được kết nối ({e})"))?;
            self.conn = Some(c);
        }
        let c = self.conn.as_mut().unwrap();
        c.initiate_request(Method::Get, url, &[]).map_err(|e| neterr("mở", e))?;
        c.initiate_response().map_err(|e| neterr("chờ trả lời", e))?;
        let status = c.status();
        let mut body = Vec::with_capacity(8 * 1024);
        let mut buf = [0u8; 1024];
        loop {
            let n = c.read(&mut buf).map_err(|e| neterr("đọc", e))?;
            if n == 0 {
                return Ok((status, body));
            }
            body.extend_from_slice(&buf[..n]);
            if body.len() > max {
                return Err(format!("Trả lời của {who} quá dài"));
            }
        }
    }
}
