//! Remote access through a Cloudflare Tunnel (plans/CLOUDFLARE_TUNNEL_PLAN.md).
//!
//! The panel dials out to Cloudflare itself with libcfd (HTTP/2 over TCP, no QUIC), so no port
//! is opened on the router. Same approach as camrelay's src/tunnel.rs.
//!
//! Requests are replayed to the panel's own web server (127.0.0.1:80). The token is saved in
//! NVS ("app"/"tunnel") from the web page (System › Remote access, /api/tunnel) or the serial
//! console (`tunnel <token>`); DOMUS_TUNNEL_TOKEN at build time is used when none is saved.
//! Built only with `--features tunnel`; without it the page says so and nothing runs.
//!
//! Memory: the task stack is in PSRAM, as is every libcfd / rustls / h2 buffer (heap allocations
//! above 16 B go to PSRAM: SPIRAM_MALLOC_ALWAYSINTERNAL=16). The task never writes flash.
//! Internal RAM and CPU come first on this panel: without a token there is no task and no runtime
//! at all, and the task runs below the camera / decoder / screen tasks, so it only gets idle CPU.

#[cfg(feature = "tunnel")]
pub use imp::*;

#[cfg(not(feature = "tunnel"))]
mod off {
    pub fn start() {}
    pub fn save_token(_line: &str) -> Result<(), String> {
        Err("Bản firmware này không có tunnel (build với --features tunnel)".into())
    }
    pub fn status_line() -> String {
        "tunnel: không có trong bản build này".into()
    }
    pub fn status_json() -> serde_json::Value {
        serde_json::json!({ "built": false })
    }
    pub fn pause(_on: bool) {}
    pub fn account_changed() {}
}
#[cfg(not(feature = "tunnel"))]
pub use off::*;

#[cfg(feature = "tunnel")]
mod imp {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use esp_idf_svc::hal::task::thread::{MallocCap, ThreadSpawnConfiguration};
    use esp_idf_svc::sys::*;
    use libcfd::{Body, EdgeConnector, EdgeOptions, HttpOrigin, HttpResponder, NamedTunnel, Origin, Response, Transport, Tunnel};
    use tokio::sync::Notify;

    use crate::config;

    /// NVS key ("app" namespace) of the saved token.
    const NVS_KEY: &str = "tunnel";

    /// Task stack (PSRAM, costs no internal RAM). TLS handshake + h2 futures: 32 KB left only
    /// 1.3 KB free on the first connection (v0.7.46). The high-water mark is in the minute log.
    const STACK: usize = 48 * 1024;
    /// Below cam (5), grab / H.264 worker (4), buttons / tuya (6): the tunnel takes only idle CPU.
    /// Core 0: the cam task is pinned to core 1.
    const PRIO: u8 = 2;
    /// DNS (getaddrinfo) blocking thread, PSRAM stack, same core as the tunnel task.
    const DNS_STACK: usize = 16 * 1024;
    /// Not connected this long in a row: start over (libcfd doubles its retry delay without a cap).
    const STUCK_AFTER: Duration = Duration::from_secs(90);
    /// Connected but no configuration push from Cloudflare this long: the connection is dead.
    const SILENT_AFTER: Duration = Duration::from_secs(45);

    // ------------------------------------------------------------ shared state

    #[derive(Default, Clone)]
    struct State {
        /// "off", "no_pass", "bad_token", "connecting", "connected", "error"
        status: &'static str,
        error: String,
        hostnames: Vec<String>,
    }

    static TOKEN: Mutex<String> = Mutex::new(String::new());
    static STATE: Mutex<Option<State>> = Mutex::new(None);
    /// Token changed: the tunnel restarts with the new one.
    static CHANGED: Notify = Notify::const_new();
    /// The tunnel task exists (it only runs while a token is set).
    static RUNNING: AtomicBool = AtomicBool::new(false);
    /// eventfd registered (once per boot; the task can end and start again).
    static EVENTFD: AtomicBool = AtomicBool::new(false);
    /// Console `tunnel pause`: stopped for a measurement, token kept (RAM only, a reboot resumes).
    static PAUSED: AtomicBool = AtomicBool::new(false);

    /// Token the task should run with ("" = stop).
    fn wanted() -> String {
        if PAUSED.load(Ordering::SeqCst) {
            return String::new();
        }
        TOKEN.lock().unwrap().clone()
    }

    /// The user table changed: a tunnel waiting for the first account ("no_pass") connects now.
    pub fn account_changed() {
        if RUNNING.load(Ordering::SeqCst) && state().status == "no_pass" {
            CHANGED.notify_one();
        }
    }

    /// Console: stop the tunnel without forgetting the token (to measure what it costs), or start
    /// it again.
    pub fn pause(on: bool) {
        PAUSED.store(on, Ordering::SeqCst);
        if on {
            if RUNNING.load(Ordering::SeqCst) {
                CHANGED.notify_one();
            }
        } else {
            let t = TOKEN.lock().unwrap().clone();
            set_token(t);
        }
    }

    fn state() -> State {
        STATE.lock().unwrap().clone().unwrap_or(State { status: "off", ..Default::default() })
    }

    fn update(f: impl FnOnce(&mut State)) {
        let mut g = STATE.lock().unwrap();
        let s = g.get_or_insert_with(|| State { status: "off", ..Default::default() });
        f(s);
    }

    /// Token from a pasted line: the bare token, or the whole `cloudflared ... --token xxx` command.
    fn parse_token(line: &str) -> String {
        let mut words = line.split_whitespace();
        while let Some(w) = words.next() {
            if w == "--token" {
                return words.next().unwrap_or("").to_string();
            }
            if let Some(t) = w.strip_prefix("--token=") {
                return t.to_string();
            }
        }
        line.split_whitespace().last().unwrap_or("").to_string()
    }

    /// Web page / console: check, save in NVS and apply a token (the bare token or the whole
    /// `cloudflared ... --token xxx` line); "" or "off" disconnects and forgets it. Writes NVS:
    /// call from a task with an internal-RAM stack (web server, or crate::on_main).
    pub fn save_token(line: &str) -> Result<(), String> {
        let line = line.trim();
        let token = if line.is_empty() || line == "off" { String::new() } else { parse_token(line) };
        if !token.is_empty() {
            if NamedTunnel::from_token(&token).is_err() {
                return Err("Token không đúng. Dán token (hoặc cả dòng lệnh cloudflared) từ trang Cloudflare.".into());
            }
            if crate::users::is_empty() {
                return Err("Tạo tài khoản quản trị trước (Hệ thống › Tài khoản): không có tài khoản thì ai vào tên miền cũng điều khiển được panel.".into());
            }
        }
        if !config::save_str(NVS_KEY, &token) {
            return Err("Không lưu được token".into());
        }
        log::warn!("tunnel: {}", if token.is_empty() { "đã xoá token" } else { "đã lưu token mới" });
        set_token(token);
        Ok(())
    }

    /// For /api/status and /api/tunnel. The token itself never leaves the device.
    pub fn status_json() -> serde_json::Value {
        let s = state();
        serde_json::json!({
            "built": true,
            "token": !TOKEN.lock().unwrap().is_empty(),
            "status": s.status,
            "error": s.error,
            "hostnames": s.hostnames,
        })
    }

    /// Applies a checked token in RAM: starts the task, restarts it with the new token, or stops it.
    fn set_token(token: String) {
        *TOKEN.lock().unwrap() = token;
        let on = !wanted().is_empty();
        if on && !RUNNING.swap(true, Ordering::SeqCst) {
            spawn();
        } else if RUNNING.load(Ordering::SeqCst) {
            CHANGED.notify_one(); // no stale wake-up left behind when nothing is running
        }
    }

    /// One line for the console `tunnel` command and the minute log.
    pub fn status_line() -> String {
        let s = state();
        let mut out = format!("tunnel: {}", s.status);
        if !s.error.is_empty() {
            out += &format!(" ({})", s.error);
        }
        if !s.hostnames.is_empty() {
            out += &format!(" {:?}", s.hostnames);
        }
        out
    }

    pub fn start() {
        let saved = config::load_str(NVS_KEY).filter(|t| !t.is_empty());
        let token = saved.or_else(|| option_env!("DOMUS_TUNNEL_TOKEN").map(parse_token)).unwrap_or_default();
        if !token.is_empty() && NamedTunnel::from_token(&token).is_ok() {
            set_token(token);
        }
    }

    fn spawn() {
        crate::spawn_psram(c"tunnel", STACK, PRIO, Some(0), task);
    }

    // ------------------------------------------------------------ task

    fn task() {
        // tokio's I/O driver wakes itself through an eventfd (mio on esp-idf)
        if !EVENTFD.load(Ordering::SeqCst) {
            match esp_idf_svc::io::vfs::MountedEventfs::mount(2) {
                Ok(fs) => {
                    std::mem::forget(fs);
                    EVENTFD.store(true, Ordering::SeqCst);
                }
                Err(e) => {
                    log::error!("tunnel: eventfd: {e}");
                    RUNNING.store(false, Ordering::SeqCst);
                    return;
                }
            }
        }
        // tokio::net::lookup_host runs getaddrinfo on a blocking-pool thread, spawned from this
        // thread: give it a PSRAM stack and a name (the setting is per spawning thread). Pinned to
        // this task's core: with the DNS thread on core 1 the panel panicked now and then at boot
        // (tokio "assertion failed: prev.is_running()" when the lookup finished, the task state
        // CAS raced from both cores on PSRAM). 16 KB: 8 KB left no margin for getaddrinfo + panic.
        let blk = ThreadSpawnConfiguration {
            name: Some(c"cfd-dns"),
            stack_size: DNS_STACK,
            priority: PRIO,
            pin_to_core: Some(esp_idf_svc::hal::cpu::Core::Core0),
            stack_alloc_caps: MallocCap::Spiram | MallocCap::Cap8bit,
            ..Default::default()
        };
        if let Err(e) = blk.set() {
            log::error!("tunnel: thread config: {e}");
        }
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .max_blocking_threads(1)
            .thread_stack_size(DNS_STACK)
            .thread_keep_alive(Duration::from_secs(30))
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                log::error!("tunnel: tokio: {e}");
                RUNNING.store(false, Ordering::SeqCst);
                return;
            }
        };
        let _ = tracing::subscriber::set_global_default(WarnSink);
        hwgcm::install();
        rt.block_on(async {
            tokio::select! {
                _ = run() => {}
                _ = report() => {}
            }
        });
        // runtime and task end here: nothing of the tunnel stays in memory but a few statics
    }

    /// Minute log: connection state + memory, to judge the tunnel's cost (plan stage 2 / 5).
    async fn report() {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let (int, int_min, ps, hw) = unsafe {
                (
                    heap_caps_get_free_size(MALLOC_CAP_INTERNAL),
                    heap_caps_get_minimum_free_size(MALLOC_CAP_INTERNAL),
                    heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
                    uxTaskGetStackHighWaterMark(core::ptr::null_mut()),
                )
            };
            log::info!(
                "{}; heap_int {int} heap_int_min {int_min} psram {ps} stack_free {hw}/{STACK}",
                status_line()
            );
        }
    }

    /// Keeps the tunnel up while a token is set; restarts when the token changes; returns (and
    /// the task ends) once the token is cleared.
    async fn run() {
        loop {
            let token = wanted();
            if token.is_empty() {
                update(|s| *s = State { status: "off", ..Default::default() });
                RUNNING.store(false, Ordering::SeqCst);
                // a token set between the read above and here found RUNNING still true: keep going
                if wanted().is_empty() || RUNNING.swap(true, Ordering::SeqCst) {
                    log::warn!("tunnel: tắt");
                    return;
                }
                continue;
            }
            // Without an account the page is open to anyone: never put it on the Internet.
            if crate::users::is_empty() {
                log::warn!("tunnel: chưa có tài khoản, không kết nối");
                update(|s| *s = State { status: "no_pass", ..Default::default() });
                tokio::select! {
                    _ = CHANGED.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                }
                continue;
            }
            let named = match NamedTunnel::from_token(&token) {
                Ok(n) => n,
                Err(e) => {
                    log::warn!("tunnel: token sai: {e}");
                    update(|s| *s = State { status: "bad_token", error: e.to_string(), ..Default::default() });
                    CHANGED.notified().await;
                    continue;
                }
            };
            update(|s| {
                s.status = "connecting";
                s.error.clear();
            });
            log::warn!("tunnel: đang kết nối Cloudflare");
            let live = Arc::new(Liveness::default());
            let (l1, l2) = (live.clone(), live.clone());
            let options = EdgeOptions {
                transport: Transport::H2,
                // IPv4 only (CONFIG_LWIP_IPV6=n)
                edge_ip_version: Some("4".into()),
                on_connected: Some(Arc::new(move || {
                    l1.reset();
                    let first = state().status != "connected";
                    update(|s| {
                        s.status = "connected";
                        s.error.clear();
                    });
                    if first {
                        log::warn!("tunnel: đã kết nối");
                    }
                })),
                on_remote_configuration: Some(Arc::new(move |c: libcfd::RemoteConfiguration| {
                    l2.heard();
                    // Cloudflare re-sends the configuration every ~10 s: log only changes
                    if state().hostnames != c.hostnames {
                        log::warn!("tunnel: tên miền {:?}", c.hostnames);
                    }
                    update(|s| s.hostnames = c.hostnames);
                })),
                ..Default::default()
            };
            let origin = Origin::http(WebOrigin);
            let shutdown = async { CHANGED.notified().await };
            let connector = EdgeConnector::new(options);
            let result = tokio::select! {
                r = connector.run(Tunnel::named(named), origin, shutdown) => r,
                _ = stuck() => {
                    log::warn!("tunnel: {} s chưa kết nối được, thử lại từ đầu", STUCK_AFTER.as_secs());
                    continue;
                }
                _ = silent(&live) => {
                    // dropped without FIN/RST (NAT entry gone, WAN address changed)
                    log::warn!("tunnel: {} s không nghe gì từ Cloudflare, kết nối lại", SILENT_AFTER.as_secs());
                    continue;
                }
            };
            match result {
                Ok(()) => log::warn!("tunnel: đổi token, khởi động lại"),
                Err(e) => {
                    // permanent error (e.g. the tunnel was deleted on the dashboard): retry slowly
                    log::warn!("tunnel: dừng: {e}");
                    update(|s| {
                        s.status = "error";
                        s.error = e.to_string().chars().take(200).collect();
                        s.hostnames.clear();
                    });
                    tokio::select! {
                        _ = CHANGED.notified() => {}
                        _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                    }
                }
            }
        }
    }

    /// Resolves once the tunnel has been not-connected for STUCK_AFTER in a row.
    async fn stuck() {
        let mut down_since = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_secs(10)).await;
            if state().status == "connected" {
                down_since = Instant::now();
            } else if down_since.elapsed() >= STUCK_AFTER {
                return;
            }
        }
    }

    /// Resolves once a connected tunnel has heard nothing from Cloudflare for SILENT_AFTER.
    async fn silent(live: &Liveness) {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if state().status == "connected" && live.is_silent(SILENT_AFTER) {
                return;
            }
        }
    }

    /// The edge's periodic configuration pushes on the current connection: libcfd answers the
    /// edge's PINGs but sends none and sets no keepalive, so they are the only sign of life.
    #[derive(Default)]
    struct Liveness(Mutex<(Option<Instant>, u32)>);

    impl Liveness {
        fn reset(&self) {
            *self.0.lock().unwrap() = (Some(Instant::now()), 0);
        }
        fn heard(&self) {
            let mut g = self.0.lock().unwrap();
            *g = (Some(Instant::now()), g.1.saturating_add(1));
        }
        /// Needs two pushes first, so an edge that never re-sends is never torn down.
        fn is_silent(&self, after: Duration) -> bool {
            let (last, n) = *self.0.lock().unwrap();
            n >= 2 && last.is_some_and(|t| t.elapsed() >= after)
        }
    }

    // ------------------------------------------------------------ origin: the web server on port 80
    //
    // Each request from Cloudflare is replayed over loopback to the panel's own web server, so the
    // page, the login (cookie / Basic auth) and every API behave exactly as on the LAN. Bodies are
    // streamed both ways (OTA uploads of several MB go through without being held in memory).

    /// The panel's web server (src/web.rs).
    const ORIGIN: &str = "127.0.0.1:80";
    /// Requests forwarded at once: each holds one loopback socket (CONFIG_LWIP_MAX_SOCKETS=24, the
    /// web server serves a handful). Further requests wait their turn.
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    /// Request headers passed on. The web server accepts 1024 bytes of headers in all
    /// (CONFIG_HTTPD_MAX_REQ_HDR_LEN) and a browser behind Cloudflare sends far more, most of which
    /// it does not read.
    const PASS_HEADERS: [&str; 6] = ["cookie", "authorization", "content-type", "accept", "accept-encoding", "if-none-match"];
    /// Response headers that belong to the loopback connection, not to the visitor.
    const HOP_HEADERS: [&str; 3] = ["connection", "transfer-encoding", "keep-alive"];
    /// Body without a declared length (rare; browsers send one): read whole, up to this size.
    const MAX_UNSIZED_BODY: usize = 64 * 1024;

    struct WebOrigin;

    impl HttpOrigin for WebOrigin {
        fn handle(&self, request: libcfd::Request, respond: HttpResponder) {
            tokio::spawn(async move {
                let what = format!("{} {}", request.method, request.uri.path());
                match forward(request).await {
                    Ok(r) => respond.send(r),
                    Err(e) => {
                        log::warn!("tunnel: {what}: {e}");
                        let mut h = http1::HeaderMap::new();
                        h.insert("content-type", http1::HeaderValue::from_static("text/plain; charset=utf-8"));
                        let msg = format!("Panel không trả lời ({e}). Thử tải lại trang.");
                        respond.send(Response::new(http1::StatusCode::BAD_GATEWAY, h, Body::from_bytes(msg.into_bytes())));
                    }
                }
            });
        }
    }

    fn io_err(msg: impl Into<String>) -> std::io::Error {
        std::io::Error::other(msg.into())
    }

    async fn forward(mut req: libcfd::Request) -> std::io::Result<Response> {
        use futures_util::io::AsyncReadExt as _;
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        use tokio::time::timeout;

        let permit = SLOTS.acquire().await.map_err(|_| io_err("closed"))?;
        // Body length: the header Cloudflare passes on, else what libcfd knows, else read it whole.
        let declared = req
            .headers
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .or_else(|| req.body.size_hint());
        let mut small_body = None;
        let len = match declared {
            Some(n) => n,
            None if req.method == http1::Method::GET || req.method == http1::Method::HEAD => 0,
            None => {
                let mut b = Vec::new();
                let n = (&mut req.body).take(MAX_UNSIZED_BODY as u64 + 1).read_to_end(&mut b).await?;
                if n > MAX_UNSIZED_BODY {
                    return Err(io_err("nội dung gửi lên quá lớn"));
                }
                small_body = Some(b);
                n as u64
            }
        };

        let sock = timeout(Duration::from_secs(5), tokio::net::TcpStream::connect(ORIGIN))
            .await
            .map_err(|_| io_err("kết nối web server quá hạn"))??;
        let _ = sock.set_nodelay(true);
        let (rd, mut wr) = sock.into_split();

        let path = req.uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
        // X-Domus-Remote: the web server then always asks for a sign-in (even with no account
        // yet) and marks widget presses as remote in the history (src/web.rs). Visitors can't send it: only PASS_HEADERS go through.
        let mut head = format!(
            "{} {} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nX-Domus-Remote: 1\r\n",
            req.method, path
        );
        for name in PASS_HEADERS {
            if name == "cookie" {
                continue;
            }
            for v in req.headers.get_all(name) {
                if let Ok(v) = v.to_str() {
                    head += &format!("{name}: {v}\r\n");
                }
            }
        }
        // Over HTTP/2 a browser sends each cookie as its own header, and Cloudflare adds its own
        // (__cf_bm ...). The web server reads only the first Cookie line, so a session cookie that
        // is not first was lost (401 right after logging in). Send one line with just the session.
        let sid: Vec<&str> = req
            .headers
            .get_all("cookie")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .map(str::trim)
            .filter(|kv| kv.starts_with("sid="))
            .collect();
        if !sid.is_empty() {
            head += &format!("cookie: {}\r\n", sid.join("; "));
        }
        if len > 0 || req.method == http1::Method::POST || req.method == http1::Method::PUT {
            head += &format!("Content-Length: {len}\r\n");
        }
        head += "\r\n";
        wr.write_all(head.as_bytes()).await?;

        // request body: streamed in 4 KB pieces, never more than declared
        if let Some(b) = small_body {
            wr.write_all(&b).await?;
        } else if len > 0 {
            let mut buf = vec![0u8; 4096];
            let mut left = len;
            while left > 0 {
                let want = buf.len().min(left as usize);
                let n = timeout(Duration::from_secs(30), req.body.read(&mut buf[..want]))
                    .await
                    .map_err(|_| io_err("trình duyệt ngừng gửi dữ liệu"))??;
                if n == 0 {
                    return Err(io_err("thiếu dữ liệu gửi lên"));
                }
                wr.write_all(&buf[..n]).await?;
                left -= n as u64;
            }
        }
        wr.flush().await?;

        // response head (OTA answers only after writing flash: allow a while)
        let mut rd = tokio::io::BufReader::with_capacity(2048, rd);
        let mut line = String::new();
        timeout(Duration::from_secs(60), rd.read_line(&mut line))
            .await
            .map_err(|_| io_err("web server không trả lời"))??;
        let status = line
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse::<u16>().ok())
            .and_then(|c| http1::StatusCode::from_u16(c).ok())
            .ok_or_else(|| io_err("trả lời lạ từ web server"))?;
        let mut headers = http1::HeaderMap::new();
        let (mut chunked, mut length) = (false, None);
        loop {
            line.clear();
            if rd.read_line(&mut line).await? == 0 {
                break;
            }
            let l = line.trim_end();
            if l.is_empty() {
                break;
            }
            let Some((k, v)) = l.split_once(':') else { continue };
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            if k == "transfer-encoding" && v.eq_ignore_ascii_case("chunked") {
                chunked = true;
            }
            if k == "content-length" {
                length = v.parse::<u64>().ok();
            }
            if HOP_HEADERS.contains(&k.as_str()) {
                continue;
            }
            if let (Ok(k), Ok(v)) = (http1::HeaderName::try_from(k), http1::HeaderValue::try_from(v)) {
                headers.append(k, v);
            }
        }
        if chunked {
            headers.remove("content-length");
        }

        // response body: a small task decodes it into a pipe that libcfd reads from
        let (mut pipe_w, pipe_r) = tokio::io::duplex(8 * 1024);
        tokio::spawn(async move {
            let _permit = permit; // the slot stays taken until the body is through
            let r = timeout(Duration::from_secs(600), pump(&mut rd, &mut pipe_w, chunked, length)).await;
            if !matches!(r, Ok(Ok(()))) {
                log::warn!("tunnel: trả lời bị cắt giữa chừng");
            }
            let _ = pipe_w.shutdown().await;
        });
        use tokio_util::compat::TokioAsyncReadCompatExt;
        Ok(Response::new(status, headers, Body::from_reader(pipe_r.compat())))
    }

    /// Copies the response body from the web server: chunked (what esp_http_server sends),
    /// a declared length, or up to the end of the connection.
    async fn pump<R, W>(rd: &mut R, wr: &mut W, chunked: bool, length: Option<u64>) -> std::io::Result<()>
    where
        R: tokio::io::AsyncBufRead + Unpin,
        W: tokio::io::AsyncWrite + Unpin,
    {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt};
        if !chunked {
            match length {
                Some(n) => tokio::io::copy(&mut rd.take(n), wr).await?,
                None => tokio::io::copy(rd, wr).await?,
            };
            return Ok(());
        }
        let mut line = String::new();
        loop {
            line.clear();
            if rd.read_line(&mut line).await? == 0 {
                return Err(io_err("thiếu chunk"));
            }
            let size = line.trim().split(';').next().unwrap_or("");
            let size = u64::from_str_radix(size.trim(), 16).map_err(|_| io_err("chunk lạ"))?;
            if size == 0 {
                return Ok(()); // trailers (none from this server) are left unread
            }
            let n = tokio::io::copy(&mut (&mut *rd).take(size), wr).await?;
            if n < size {
                return Err(io_err("chunk thiếu"));
            }
            line.clear();
            rd.read_line(&mut line).await?; // CRLF after the data
        }
    }

    // ------------------------------------------------------------ AES-GCM on the AES hardware
    //
    // The Cloudflare edge always picks TLS 1.3 AES-128-GCM. ring does it in plain C on this chip
    // (~3 ms of CPU per KB, measured v0.7.46): every page, snapshot or OTA through the tunnel
    // loaded core 0. Same idea as camrelay's src/softaes.rs: keep ring's hash / HKDF / key exchange,
    // swap only the AEAD for ESP-IDF's esp_aes_gcm_* (AES block in hardware).
    mod hwgcm {
        use rustls::crypto::cipher::{
            make_tls13_aad, AeadKey, InboundOpaqueMessage, InboundPlainMessage, Iv, MessageDecrypter, MessageEncrypter,
            Nonce, OutboundOpaqueMessage, OutboundPlainMessage, PrefixedPayload, Tls13AeadAlgorithm,
            UnsupportedOperationError,
        };
        use rustls::{CipherSuite, CipherSuiteCommon, ConnectionTrafficSecrets, ContentType, Error, ProtocolVersion, SupportedCipherSuite};
        use esp_idf_svc::sys::*;

        const TAG_LEN: usize = 16;

        /// One key schedule; boxed so the C context never moves.
        struct Gcm(Box<esp_gcm_context>);

        // the context is only touched through &mut self, one connection direction at a time
        unsafe impl Send for Gcm {}
        unsafe impl Sync for Gcm {}

        impl Gcm {
            fn new(key: &[u8]) -> Option<Gcm> {
                let mut ctx: Box<esp_gcm_context> = Box::new(unsafe { core::mem::zeroed() });
                unsafe { esp_aes_gcm_init(&mut *ctx) };
                let r = unsafe {
                    esp_aes_gcm_setkey(&mut *ctx, mbedtls_cipher_id_t_MBEDTLS_CIPHER_ID_AES, key.as_ptr(), (key.len() * 8) as _)
                };
                (r == 0).then_some(Gcm(ctx))
            }

            fn seal(&mut self, nonce: &[u8; 12], aad: &[u8], buf: &mut [u8]) -> Option<[u8; TAG_LEN]> {
                let mut tag = [0u8; TAG_LEN];
                let r = unsafe {
                    esp_aes_gcm_crypt_and_tag(
                        &mut *self.0, MBEDTLS_GCM_ENCRYPT as _, buf.len(), nonce.as_ptr(), 12, aad.as_ptr(), aad.len(),
                        buf.as_ptr(), buf.as_mut_ptr(), TAG_LEN, tag.as_mut_ptr(),
                    )
                };
                (r == 0).then_some(tag)
            }

            fn open(&mut self, nonce: &[u8; 12], aad: &[u8], buf: &mut [u8], tag: &[u8]) -> bool {
                tag.len() == TAG_LEN
                    && unsafe {
                        esp_aes_gcm_auth_decrypt(
                            &mut *self.0, buf.len(), nonce.as_ptr(), 12, aad.as_ptr(), aad.len(), tag.as_ptr(), TAG_LEN,
                            buf.as_ptr(), buf.as_mut_ptr(),
                        )
                    } == 0
            }
        }

        impl Drop for Gcm {
            fn drop(&mut self) {
                unsafe { esp_aes_gcm_free(&mut *self.0) };
            }
        }

        fn hex(s: &str) -> Vec<u8> {
            (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
        }

        /// NIST GCM test case 4 (AES-128, 60-byte text, 20-byte AAD), both directions.
        fn self_test() -> bool {
            let key = hex("feffe9928665731c6d6a8f9467308308");
            let nonce: [u8; 12] = hex("cafebabefacedbaddecaf888").try_into().unwrap();
            let aad = hex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
            let plain = hex("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39");
            let cipher = hex("42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091");
            let tag = hex("5bc94fbc3221a5db94fae95ae7121a47");
            let Some(mut g) = Gcm::new(&key) else { return false };
            let mut buf = plain.clone();
            let sealed = g.seal(&nonce, &aad, &mut buf);
            if buf != cipher || sealed.map(|t| t.to_vec()) != Some(tag.clone()) {
                return false;
            }
            let ok = g.open(&nonce, &aad, &mut buf, &tag) && buf == plain;
            let mut bad = cipher.clone();
            bad[0] ^= 1;
            ok && !g.open(&nonce, &aad, &mut bad, &tag) // a wrong tag must be refused
        }

        /// Make TLS 1.3 AES-128-GCM use the hardware for every rustls connection of this process
        /// (libcfd builds its TLS config from the default provider). Falls back to ring as is if
        /// the self test fails.
        pub fn install() {
            if !self_test() {
                log::error!("tunnel: AES-GCM phần cứng sai bộ test NIST, dùng AES phần mềm");
                return;
            }
            let SupportedCipherSuite::Tls13(base) = rustls::crypto::ring::cipher_suite::TLS13_AES_128_GCM_SHA256 else {
                return;
            };
            let suite: &'static rustls::Tls13CipherSuite = Box::leak(Box::new(rustls::Tls13CipherSuite {
                common: CipherSuiteCommon {
                    suite: base.common.suite,
                    hash_provider: base.common.hash_provider,
                    confidentiality_limit: base.common.confidentiality_limit,
                },
                hkdf_provider: base.hkdf_provider,
                aead_alg: &Aes128Gcm,
                quic: None,
            }));
            // deprecated only for lacking post-quantum key exchange; libcfd is built on ring anyway
            #[allow(deprecated)]
            let mut p = rustls::crypto::ring::default_provider();
            p.cipher_suites.retain(|s| s.suite() != CipherSuite::TLS13_AES_128_GCM_SHA256);
            p.cipher_suites.insert(0, SupportedCipherSuite::Tls13(suite));
            if p.install_default().is_ok() {
                log::info!("tunnel: AES-128-GCM chạy trên khối AES phần cứng");
            }
        }

        struct Aes128Gcm;

        fn gcm(key: &AeadKey) -> Gcm {
            Gcm::new(key.as_ref()).expect("AES key")
        }

        impl Tls13AeadAlgorithm for Aes128Gcm {
            fn encrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageEncrypter> {
                Box::new(Encrypter { gcm: gcm(&key), iv })
            }
            fn decrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageDecrypter> {
                Box::new(Decrypter { gcm: gcm(&key), iv })
            }
            fn key_len(&self) -> usize {
                16
            }
            fn extract_keys(&self, key: AeadKey, iv: Iv) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
                Ok(ConnectionTrafficSecrets::Aes128Gcm { key, iv })
            }
        }

        struct Encrypter {
            gcm: Gcm,
            iv: Iv,
        }

        impl MessageEncrypter for Encrypter {
            fn encrypt(&mut self, msg: OutboundPlainMessage<'_>, seq: u64) -> Result<OutboundOpaqueMessage, Error> {
                let total_len = self.encrypted_payload_len(msg.payload.len());
                let mut payload = PrefixedPayload::with_capacity(total_len);
                payload.extend_from_chunks(&msg.payload);
                payload.extend_from_slice(&msg.typ.to_array());
                let nonce = Nonce::new(&self.iv, seq).0;
                let tag = self.gcm.seal(&nonce, &make_tls13_aad(total_len), payload.as_mut()).ok_or(Error::EncryptError)?;
                payload.extend_from_slice(&tag);
                // TLS 1.3 records carry the TLS 1.2 legacy version (RFC 8446 §5.1)
                Ok(OutboundOpaqueMessage::new(ContentType::ApplicationData, ProtocolVersion::TLSv1_2, payload))
            }
            fn encrypted_payload_len(&self, payload_len: usize) -> usize {
                payload_len + 1 + TAG_LEN
            }
        }

        struct Decrypter {
            gcm: Gcm,
            iv: Iv,
        }

        impl MessageDecrypter for Decrypter {
            fn decrypt<'a>(&mut self, mut msg: InboundOpaqueMessage<'a>, seq: u64) -> Result<InboundPlainMessage<'a>, Error> {
                let payload = &mut msg.payload;
                let Some(plain_len) = payload.len().checked_sub(TAG_LEN) else {
                    return Err(Error::DecryptError);
                };
                let aad = make_tls13_aad(payload.len());
                let nonce = Nonce::new(&self.iv, seq).0;
                let (data, tag) = payload.split_at_mut(plain_len);
                if !self.gcm.open(&nonce, &aad, data, tag) {
                    return Err(Error::DecryptError);
                }
                payload.truncate(plain_len);
                msg.into_tls13_unpadded_message()
            }
        }
    }

    // ------------------------------------------------------------ libcfd warnings -> our log

    /// libcfd retries on its own and reports why only through `tracing`: forward its warnings
    /// (each distinct message at most every 10 minutes) and keep the latest as the error.
    struct WarnSink;

    #[derive(Default)]
    struct Visitor {
        message: String,
        address: String,
    }

    impl tracing::field::Visit for Visitor {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            match field.name() {
                "message" => self.message = format!("{value:?}"),
                "address" | "edge" => self.address = format!("{value:?}"),
                _ => {}
            }
        }
    }

    impl tracing::Subscriber for WarnSink {
        fn enabled(&self, m: &tracing::Metadata<'_>) -> bool {
            *m.level() <= tracing::Level::WARN && m.target().starts_with("libcfd")
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            let mut v = Visitor::default();
            event.record(&mut v);
            let mut msg = v.message;
            if !v.address.is_empty() {
                msg += &format!(" (edge {})", v.address);
            }
            let msg: String = msg.trim().chars().take(300).collect();
            if msg.contains("no system CA bundle") {
                return; // expected here: libcfd's bundled roots are the ones used
            }
            if should_log(&msg) {
                log::warn!("tunnel: {msg}");
            }
            // Cloudflare does not know this tunnel: wrong token, or it was deleted
            let shown = if msg.contains("Failed to get tunnel") || msg.contains("Unauthorized") {
                "Cloudflare từ chối token".to_string()
            } else {
                msg
            };
            update(|s| {
                if s.status != "connected" {
                    s.error = shown;
                }
            });
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    fn should_log(msg: &str) -> bool {
        static SEEN: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);
        let mut g = SEEN.lock().unwrap();
        let seen = g.get_or_insert_with(HashMap::new);
        let now = Instant::now();
        seen.retain(|_, t| now.duration_since(*t) < Duration::from_secs(600));
        // digits (delays, attempt counts) ignored: the same failure counts once
        let key: String = msg.chars().filter(|c| !c.is_ascii_digit()).collect();
        if seen.contains_key(&key) || seen.len() > 50 {
            return false;
        }
        seen.insert(key, now);
        true
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn token_from_command() {
            assert_eq!(super::parse_token("cloudflared tunnel run --token abc"), "abc");
            assert_eq!(super::parse_token("  abc "), "abc");
        }
    }
}
