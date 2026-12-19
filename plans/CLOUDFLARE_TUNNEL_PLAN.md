# Plan Truy cập từ xa qua Cloudflare Tunnel

## Mục tiêu

Anh mở `https://<tên-miền-của-anh>` từ Internet (4G, mạng khác) là vào được web quản trị Domus, đăng nhập bằng tài
khoản admin hiện có. Không mở port trên router, không cần máy trung gian. Cách làm theo camrelay
(github.com/kaseru/camrelay, file `src/tunnel.rs`): thiết bị tự kết nối ra Cloudflare bằng thư viện `libcfd`, kiểu
`h2-edge` (HTTP/2 qua TCP, không QUIC). Đo bằng: vào được trang từ 4G; `heap_int_min` vẫn ≥ 40 KB sau 2 giờ chạy
camera có bật tunnel.

## Ràng buộc chung

- Chỉ chở web quản trị (trang + API JSON + OTA). Không làm luồng camera qua tunnel.
- Máy agent không có toolchain ESP (xem memory): code chỉ soát bằng mắt, anh build rồi dán log.
- Mọi bộ đệm và stack của tunnel nằm ở PSRAM (cấu hình `SPIRAM_MALLOC_ALWAYSINTERNAL=16` đã có). Task tunnel có stack
  PSRAM giống task `notify`/`print`.
- Tunnel không có token thì không chạy, không tốn gì.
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

### Giai đoạn 2 — 👤 Người làm: build và chạy thử bản ở giai đoạn 1

**Việc làm**: anh build với feature tunnel, dán log lỗi nếu có (agent sửa, lặp lại). Build qua thì tạo tunnel trên
dashboard Cloudflare (Networking › Tunnels › Create Tunnel, chép token; tab Routes › Published application: subdomain
+ domain, Service URL `http://localhost:80`), nạp token, flash.

**Cách kiểm tra**: mở tên miền từ 4G thấy "Domus tunnel OK". Ghi vào mục "Số đo": kích thước `domus.bin` trước/sau,
`heap_int_min` và PSRAM trống trước/sau khi bật tunnel. Nếu không build được sau 3 vòng sửa, hoặc `heap_int_min`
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

**Cách kiểm tra**: agent soát code, chụp mục mới bằng mock `.ui-review/mock.py` (sáng/tối, mobile), ghi "chưa build".

### Giai đoạn 4 — Chặn dò mật khẩu

**Việc làm**: web hiện cho thử mật khẩu không giới hạn. Thêm khóa tạm: sai 5 lần liên tiếp thì khóa đăng nhập 5
phút (áp dụng cả `/api/login` lẫn Basic auth), ghi một dòng vào log web.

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

## Số đo

(điền sau giai đoạn 2 và 5)
