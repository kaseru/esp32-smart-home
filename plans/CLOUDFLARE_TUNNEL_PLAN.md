# Plan Truy cập từ xa qua Cloudflare Tunnel

## Mục tiêu

Anh mở `https://<tên-miền-của-anh>` từ Internet (4G, mạng khác) là vào được web quản trị Domus, đăng nhập bằng tài
khoản admin hiện có. Không mở port trên router, không cần máy trung gian. Cách làm theo camrelay
(github.com/kaseru/camrelay, file `src/tunnel.rs`): thiết bị tự kết nối ra Cloudflare bằng thư viện `libcfd`, kiểu
`h2-edge` (HTTP/2 qua TCP, không QUIC). Đo bằng: vào được trang từ 4G; `heap_int_min` vẫn ≥ 40 KB sau 2 giờ chạy
camera có bật tunnel.

## Ràng buộc chung

- Chỉ chở web quản trị (trang + API JSON + OTA). Không làm luồng camera qua tunnel.
- Máy agent có toolchain `esp` (build được, chưa flash được): agent tự build cả bản thường lẫn bản tunnel; anh
  nạp và chạy thử.
- Mọi bộ đệm và stack của tunnel nằm ở PSRAM (cấu hình `SPIRAM_MALLOC_ALWAYSINTERNAL=16` đã có). Task tunnel có stack
  PSRAM giống task `notify`/`print`.
- RAM trong (SRAM) và CPU được ưu tiên hơn dung lượng flash và tốc độ tunnel. Không có token thì không có task,
  không có runtime (chỉ còn khoảng 4 KB biến tĩnh trong SRAM khi build có tunnel). Task tunnel chạy ở ưu tiên 2,
  ghim core 0, thấp hơn camera, giải mã H.264, nút bấm và màn hình, nên chỉ dùng CPU lúc rảnh.
- Tunnel chỉ được bật khi đã đặt mật khẩu admin. Không có mật khẩu thì web đang mở cho mọi người (`src/web.rs`), đưa
  ra Internet là ai cũng vào được.
- Sửa ít nhất có thể: request từ tunnel chuyển thẳng vào web server sẵn có (gọi `127.0.0.1:80`), không viết router
  thứ hai.

## Không làm

- Không làm DDNS, không mở port, không tự tạo tunnel hay DNS qua API Cloudflare (anh tạo tunnel và route trên
  dashboard, thiết bị chỉ nhận token).
- Không đẩy camera, MJPEG hay luồng RTSP qua tunnel.
- Không đổi cơ chế đăng nhập sẵn có, trừ phần chặn dò mật khẩu ở giai đoạn 4.
- Không đổi bảng phân vùng, trừ khi giai đoạn 2 cho thấy bin vượt 3,8 MB.

## Các giai đoạn

### Giai đoạn 1 — Bản build thử libcfd (chưa gắn web)

**Việc làm**: thêm `libcfd` (feature `named-tunnel`, `h2-edge`) và các crate nó cần sau một cargo feature riêng
(tắt mặc định), để bản build thường không đổi. Module `src/tunnel.rs` mới: đọc token từ một hằng số tạm hoặc lệnh
console, kết nối, mọi request trả về một trang "Domus tunnel OK". Ghi log mỗi phút: trạng thái kết nối,
`heap_int`, `heap_int_min`, PSRAM trống. Xử lý ba chỗ chưa chắc chạy trên Xtensa:
- `ring` không hỗ trợ Xtensa: thử bộ crypto RustCrypto cho rustls. Nếu `libcfd` buộc phải dùng ring thì ghi lại chỗ
  cần fork.
- tokio trên esp-idf: chạy runtime một luồng trong task tunnel, bật eventfd của esp-idf nếu tokio cần.
- Edition 2024 của `libcfd`: kiểm tra toolchain `esp` hiện tại có đủ Rust ≥ 1.85 không.

**Cách kiểm tra**: agent soát code xong và ghi "chưa build".

**Đã làm (2026-12-19)**: `src/tunnel.rs` + feature `tunnel` trong `Cargo.toml`; lệnh console `tunnel` (xem trạng
thái), `tunnel <token>` (nhận cả nguyên dòng `cloudflared ... --token xxx`, giữ trong RAM), `tunnel off` (task và
runtime kết thúc); hoặc build với biến môi trường `DOMUS_TUNNEL_TOKEN`. Không có mật khẩu admin thì không kết nối.
Build qua trên máy agent, cả bản thường lẫn bản tunnel. Ba chỗ chưa chắc đã có lời giải:
- ring chạy được trên Xtensa (không cần fork): bật feature `less-safe-getrandom-espidf` của ring (dùng
  `esp_fill_random`); C của ring phải build bằng `xtensa-esp32s3-elf-gcc` với `-mlongcalls` (đặt trong
  `.cargo/config.toml`, nếu không sẽ ra object big-endian và lỗi `call8 out of range`).
- tokio: runtime một luồng trong task `tunnel` (stack 32 KB PSRAM), mount eventfd; luồng DNS của tokio
  (`cfd-dns`, 8 KB) cũng có stack PSRAM.
- Toolchain `esp` hiện tại là Rust 1.100, đủ cho edition 2024.

Chi phí đã biết khi build: SRAM tĩnh +3,9 KB (biến tĩnh của tunnel, tracing, tokio; không chuyển sang PSRAM được).
Chưa biết, phải đo ở giai đoạn 2: SRAM khi tunnel đang chạy (cấp phát ≤ 16 B của tokio/h2/rustls vẫn vào SRAM, bộ
đệm Wi-Fi TX khi gửi) và CPU lúc bắt tay TLS, lúc tải trang quản trị (~250 KB), lúc OTA. AES-GCM của ring trên
Xtensa là mã C thuần, không dùng khối AES phần cứng của ESP32-S3.

**Chặn**: bản tunnel nặng 4,30 MB, vượt slot OTA 4 MB (bản thường 3,18 MB). Đã build riêng các crate tunnel ở
`opt-level = "z"` (từ 4,79 MB xuống 4,30 MB); phần tăng là rustls, libcfd, h2, ring... (đo x86 với cấu hình của
camrelay, libcfd cũng thêm 1,54 MB). Theo mục "Không làm", trường hợp này được phép đổi bảng phân vùng: anh chọn
trước khi sang giai đoạn 2 (xem Rủi ro). Đã đổi sang 2 slot 6 MB ở v0.7.46; bản tunnel 4 310 208 B.

### Giai đoạn 2 — 👤 Người làm: build và chạy thử bản ở giai đoạn 1

**Việc làm**: anh build với feature tunnel, dán log lỗi nếu có (agent sửa, lặp lại). Build qua thì tạo tunnel trên
dashboard Cloudflare (Networking › Tunnels › Create Tunnel, chép token; tab Routes › Published application: subdomain
+ domain, Service URL `http://localhost:80`), nạp token, flash.

**Cách kiểm tra**: mở tên miền từ 4G thấy "Domus tunnel OK". Ghi vào mục "Số đo": `heap_int_min` và PSRAM trống
trước/sau khi bật tunnel (log mỗi phút của task `tunnel`), CPU từng core trên trang Chẩn đoán khi tunnel nhàn rỗi
và khi tải lại trang qua 4G, fps camera trong lúc đó. Nếu tải một trang làm camera tụt quá 1 fps, hoặc SRAM giảm
quá 8 KB khi tunnel chạy: làm giai đoạn 2b trước giai đoạn 3.

### Giai đoạn 2b — Giảm SRAM / CPU (chỉ làm nếu số đo ở giai đoạn 2 vượt ngưỡng)

**Việc làm**: theo chỗ tốn mà số đo chỉ ra. Ứng viên rẻ nhất: gửi trang (260 KB) đã nén gzip, giảm 4–5 lần lượng phải
mã hoá (cần chuyển thêm header `accept-encoding`), có lợi cả trong LAN. CPU mã hoá: thay AES-128-GCM của ring bằng khối AES phần cứng
(mbedTLS của ESP-IDF đã có sẵn trong firmware), cắm vào rustls như camrelay làm với AES cho MIPS. CPU bắt tay: giữ
kết nối lâu, không để kết nối lại liên tục. SRAM: tìm cấp phát nhỏ ≤ 16 B bằng lệnh console `heap` trước/sau.

**Cách kiểm tra**: đo lại như giai đoạn 2, ghi vào "Số đo". Nếu không build được sau 3 vòng sửa, hoặc `heap_int_min`
dưới 40 KB: dừng plan, chuyển sang DDNS Cloudflare (cần mở port, không có HTTPS).

### Giai đoạn 3 — Gắn tunnel vào web quản trị

**Việc làm**:
- Cấu hình thêm khóa token tunnel (`src/config.rs`), API trả token dạng `***` như token Telegram.
- Request từ tunnel đi vào web server sẵn có qua `127.0.0.1:80`, giữ nguyên header `Cookie`/`Authorization` để đăng
  nhập chạy như ở LAN. Body tối đa 64 KB mỗi gói; upload OTA và in LAN đi theo gói như hiện tại.
- Trang cấu hình (`src/web/index.html`) thêm mục **Truy cập từ xa**: ô dán token (nhận cả nguyên dòng lệnh
  `cloudflared ... --token xxx`), nút Kết nối / Ngắt, dòng trạng thái (đang kết nối / đã kết nối / lỗi: sai token,
  không ra được mạng). Không có mật khẩu admin thì khóa ô này và ghi lý do. Trạng thái cập nhật theo kênh sẵn có của
  trang, không thêm polling mới.
- Đổi token thì tunnel tự kết nối lại, không cần khởi động lại thiết bị.

**Đã làm một phần (2026-12-20, theo yêu cầu, trước giai đoạn 2)**: mục **Truy cập từ xa** ở trang Hệ thống (ô token,
Lưu và kết nối, Ngắt và xoá token, trạng thái + tên miền qua `/api/status`, khóa khi chưa có mật khẩu). Token lưu
riêng trong NVS (khóa `tunnel`), API `/api/tunnel`, không bao giờ trả token ra ngoài; đổi token áp dụng ngay, không
khởi động lại. Đã OTA lên máy thật và chụp màn hình.

**Đã làm (2026-12-20)**: request từ tunnel chuyển vào web server qua `127.0.0.1:80`, thân request/response truyền
từng đoạn (không giữ cả file trong RAM), tối đa 2 request cùng lúc. Chỉ chuyển các header `cookie`, `authorization`,
`content-type`, `accept` (web server chỉ nhận 1024 byte header). Đã thử qua tên miền thật: trang giống hệt bản LAN,
đăng nhập bằng cookie và Basic auth chạy, chưa đăng nhập bị 401, OTA 4,36 MB qua tunnel thành công (83 s). Lỗi gặp khi dùng
trình duyệt thật (đã sửa): qua HTTP/2 mỗi cookie là một header riêng và Cloudflare chèn thêm cookie của nó, web server
chỉ đọc dòng `Cookie` đầu nên mất phiên (401 ngay sau đăng nhập); giờ tunnel gộp lại một dòng chỉ còn `sid=`. Đã thử
đăng nhập bằng Chrome qua tên miền: vào trang, không còn request lỗi.

**Đổi theo yêu cầu (2026-12-20, v0.7.47)**: qua tên miền chỉ dùng được Widget, Tự động, In (điều khiển nhà từ xa),
không có camera, màn hình, chẩn đoán, cài đặt, OTA, khởi động lại. Tunnel gắn header `X-Domus-Remote: 1` vào mọi
request (khách không tự gửi được vì tunnel chỉ chuyển danh sách header cố định); `src/web.rs` `remote_allowed()` trả
403 cho API ngoài danh sách; `/api/session` báo `remote`, trang ẩn các mục khác.
Đã thử qua tên miền: API được phép trả 200, API khác 403, trong LAN vẫn đủ; Chrome (desktop + mobile) chỉ thấy 3 mục,
không có request lỗi. Chuyển mục từ xa giờ chỉ tải vài trăm byte đến 2 KB (trước: ảnh màn hình 113 KB, chẩn đoán 13 KB).

Sửa lỗi cùng lúc: thỉnh thoảng (khoảng 1/7 lần khởi động) panel panic ngay sau khi bật, trước khi có Wi‑Fi (tokio
`assertion failed: prev.is_running()` khi luồng DNS `cfd-dns` xong một lần tra). Luồng DNS chạy ở core 1 còn task tunnel ở
core 0; nay ghim luồng DNS vào core 0 và nâng stack lên 16 KB (PSRAM). Bản OTA đầu của v0.7.47 dính panic 2 lần liền nên
bootloader quay về bản trước; sau khi sửa, khởi động lại 11 lần liền không lỗi.

**Cách kiểm tra**: agent soát code, chụp mục mới bằng mock `.ui-review/mock.py` (sáng/tối, mobile), ghi "chưa build".

### Giai đoạn 4 — Chặn dò mật khẩu

**Việc làm**: web hiện cho thử mật khẩu không giới hạn. Thêm khóa tạm: sai 5 lần liên tiếp thì khóa đăng nhập 5
phút (áp dụng cả `/api/login` lẫn Basic auth), ghi một dòng vào log web.

**Đã làm (2026-12-19)**: `src/web.rs`, khóa dùng chung cho mọi người (qua tunnel mọi khách cùng một địa chỉ); khi
đang khóa, nhập đúng mật khẩu cũng bị từ chối; `/api/login` trả 429 kèm câu báo số phút còn lại. Phiên đã đăng nhập
(cookie) không bị ảnh hưởng. Build qua, chưa thử trên máy.

**Cách kiểm tra**: soát code; anh thử sai 5 lần trên web thì lần thứ 6 báo bị khóa, đợi 5 phút đăng nhập lại được.

### Giai đoạn 5 — 👤 Người làm: build, OTA và chạy 2 giờ

**Việc làm**: build bản thường (có tunnel), OTA, dán token trên web, để chạy 2 giờ có camera.

**Cách kiểm tra**: từ 4G đăng nhập, đổi một cấu hình, OTA một lần qua tunnel; `heap_int_min` ≥ 40 KB, không reboot
ngoài ý muốn, camera không tụt quá 1 fps so với trước. Ghi số vào mục "Số đo".

## Rủi ro / câu hỏi còn mở

- `libcfd` có thể gắn chặt với ring: khi đó phải fork để đổi bộ crypto, tốn thêm vài vòng build.
- Socket: tunnel dùng 1 socket ra Cloudflare + 1 socket nội bộ cho mỗi request đang chạy, trong giới hạn
  `LWIP_MAX_SOCKETS=24`. Nếu thiếu thì giảm số request tunnel chạy song song xuống 2.
- Cloudflare có thể đổi giao thức edge; khi đó phải nâng `libcfd`.
- Bin vượt slot OTA. Đã chọn (2026-12-20, v0.7.46): 2 slot OTA 6 MB (`ota_0` 0x20000, `ota_1` 0x620000, hết ở 0xC20000, không đè log
  flash ở 0xF00000; NVS giữ nguyên nên không mất cấu hình). Đổi bảng phân vùng phải nạp qua cáp một lần cho mỗi
  thiết bị (OTA không đổi được bảng). Cách khác: dùng chung mbedTLS thay rustls/ring (fork libcfd), bớt ~370 KB,
  bin còn ~3,9 MB, vẫn sát ngưỡng. Từ v0.7.97 (22/12/2026) bảng là 2 slot 7,44 MB; đã nạp cho domus.local, domus3 vẫn 6 MB.
- Khóa đăng nhập dùng chung nên người lạ có thể cố tình nhập sai để khóa anh 5 phút; phiên đang đăng nhập vẫn dùng
  được.

## Số đo

| Bản | `domus.bin` |
|---|---|
| Thường (v0.7.45, 2026-12-19) | 3 177 760 B |
| Tunnel, crate tunnel ở opt-level 3 | 4 788 832 B |
| Tunnel, crate tunnel ở opt-level "z" | 4 300 832 B |

Đã nạp qua cáp bản tunnel v0.7.46 (bảng 2 × 6 MB) vào bo zhengchen ngày 2026-12-20, cấu hình còn nguyên.
Gốc khi tunnel tắt (chưa dán token, uptime ~1 phút, camera đang xem): `heap_int` 76,8 KB, `heap_int_min` 74,6 KB,
khối lớn nhất 34,8 KB, PSRAM trống 6,68 MB, CPU core0 26 % / core1 57 %, camera 15,7 fps.

Đo A/B ngày 2026-12-20 (lệnh console `tunnel pause` / `tunnel resume`, cùng thời điểm, camera đang xem):

| | Tunnel chạy, nhàn rỗi | Tunnel dừng |
|---|---|---|
| SRAM trống | 67,1–68,3 KB | 74,2–74,9 KB |
| Khối SRAM ≤ 64 B / ≤ 256 B / ≤ 1 KB | +195 / +31 / +4 khối | |
| CPU core0 / core1 | không khác biệt rõ (dao động 28–42 % / 60–88 %) | |
| Camera | 15,2 fps | 15,0 fps |

Tunnel tốn ~7 KB SRAM (dưới ngưỡng 8 KB): phần lớn là mutex/hàng đợi FreeRTOS và các cấp phát ≤ 16 B, luôn nằm ở
SRAM. Stack task tunnel dùng tối đa ~30 KB (đã nâng lên 48 KB PSRAM; 32 KB chỉ còn trống 1,3 KB).

Khi tải trang liên tục qua tunnel (10 lần / 20 s, trang 260 KB): core0 lên 83–99 %, core1 và camera gần như giữ nguyên
(một mẫu 12,9 fps), SRAM không đổi. Tải trang một lần: 2,3 s. OTA qua tunnel: 52 KB/s.

Sau khi gửi trang nén gzip sẵn + ETag (2026-12-20, `build.rs` nén lúc build, `src/web.rs` gửi bản nén khi trình
duyệt nhận gzip, trả 304 khi trình duyệt đã có trang): trang 260 KB → 71,5 KB. Cùng bài thử 20 s: 29 lần tải thay vì
10, core0 ~80 %, tức CPU cho mỗi lần mở trang giảm khoảng 3,4 lần; tải một lần qua tunnel 0,65 s (trước 2,3 s), trong
LAN 0,09 s (trước 0,27 s). Trong LAN tải lại trang chỉ nhận 304 (0 byte). Qua tunnel Cloudflare bỏ ETag (kể cả dạng
weak) nên chưa có 304; có thể do Email Obfuscation / Automatic HTTPS Rewrites của tên miền sửa HTML. Bin 4 429 152 B.

CPU theo task khi mở trang qua tên miền (2026-12-20): `/api/status` (1,2 KB) gần như không tốn; tốn là các phản hồi
lớn — ảnh xem trước màn hình (BMP 113 KB), trang, OTA — khoảng 3 ms CPU cho mỗi KB trong task `tunnel`, do AES-GCM
của ring chạy bằng phần mềm. Đã thay AES-128-GCM của rustls bằng `esp_aes_gcm_*` (khối AES phần cứng, module
`hwgcm` trong `src/tunnel.rs`, tự kiểm tra bằng vector NIST lúc khởi động, lỗi thì quay về ring). Cùng bài thử tải ảnh
xem trước liên tục: task `tunnel` 35,4 % (22 request) → 24,5 % (25 request), tức CPU mỗi KB giảm ~35–40 %. Bỏ luôn
opt-level "z" (không thấy khác biệt CPU). `heap_int` 71,3 KB, `heap_int_min` 68,2 KB. Bin 4 926 048 B.
