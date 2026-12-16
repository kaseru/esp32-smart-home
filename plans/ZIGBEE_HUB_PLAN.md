# Plan Hub Zigbee (ESP32-C6) thay gateway Tuya

> Trạng thái: firmware hub làm ở repo riêng `kaseru/esp32-zigbee-router` (Rust, API `/api/v1` + khoá API, xem
> `docs/API.md` bên đó) thay cho thư mục `hub/` dự kiến dưới đây. Giai đoạn 6 (S3 dùng hub) đã làm ở v0.7.20:
> `src/zgw.rs`, widget nguồn `zgw`, `/api/zgw/things`, `/api/zgw/command`. Còn thử với mạch thật.

## Mục tiêu

1. Một mạch **ESP32-C6-DevKitC-1-N16** làm hub Zigbee riêng: tự tạo mạng Zigbee, ghép công tắc, cảm biến cửa, cảm
   biến cháy, cảm biến nhiệt độ/độ ẩm mà **không cần app Tuya, gateway Tuya hay cloud**.
2. Hub có trang web riêng: ghép thiết bị, đặt tên, xem trạng thái, bật/tắt.
3. Màn hình S3 hiện tại (firmware trong repo này) hiện và điều khiển thiết bị của hub như widget hiện nay, nhận
   thay đổi **ngay khi xảy ra** qua WebSocket (không hỏi định kỳ).
4. Có khói, cửa mở (thiết bị được bật báo) → tin nhắn Telegram.

Đo bằng: bấm công tắc thật → trang web hub và màn hình S3 đổi trong ≤ 1 s; mở cửa → Telegram nhận tin trong ≤ 5 s;
rút điện router 5 phút rồi cắm lại → hub vẫn giữ mạng Zigbee, S3 tự nối lại.

## Đã chốt

- Phần cứng hub: ESP32-C6-DevKitC-1-N16 (Wi-Fi + Zigbee trong 1 chip, 16 MB flash, không PSRAM).
- Firmware hub viết bằng **C / ESP-IDF** + thư viện Zigbee của Espressif (`esp-zigbee-lib`), đặt trong thư mục
  `hub/` của repo này (dự án ESP-IDF riêng, không đụng build Rust của S3).
- S3 giữ vai màn hình, nói chuyện với hub qua Wi-Fi nhà bằng WebSocket.
- Hub có trang web riêng; S3 chỉ dùng API của hub.
- Cảnh báo qua bot Telegram (cần internet; mất internet thì chỉ mất tin nhắn, hub vẫn chạy).

## Ràng buộc chung

- Không ảnh hưởng hệ thống đang chạy: widget Tuya trên S3 giữ nguyên, chạy song song với widget hub tới khi chuyển
  xong; gateway Tuya để nguyên cho tới giai đoạn cuối.
- Không polling ở tầng nào: hub đẩy sự kiện khi thiết bị Zigbee báo; trang web hub và S3 nhận qua WebSocket. Thiết bị
  "mất kết nối" xác định bằng hẹn giờ một lần theo từng thiết bị, đặt lại mỗi khi nhận tin, không quét định kỳ.
- Dùng lại cách làm đã có ở S3 cho hub, chép sang C cho giống hành vi: Wi-Fi STA + AP cài đặt khi chưa cấu hình,
  mDNS, đăng nhập bằng cookie, OTA qua trang web, font Be Vietnam Pro nhúng, giao diện theo skill `ui-design-system`.
- Bí mật (mật khẩu Wi-Fi, mật khẩu quản trị, token Telegram, khoá kết nối S3) chỉ lưu NVS, API trả `***`, không
  nằm trong repo.
- RAM S3 đang căng (xem `plans/HEAT_RAM_PLAN.md`): client WebSocket trên S3 tối đa ~8 KB RAM trong (stack + bộ đệm),
  không chạm phần camera.
- Kênh Zigbee chọn tránh kênh Wi-Fi nhà (mặc định kênh 25; trang web hub cho đổi trước khi ghép thiết bị đầu tiên).
- Máy agent **không có ESP-IDF** (`idf.py`) và toolchain Xtensa: agent viết code, build/nạp/thử thật là bước 👤.

## Không làm

- Không tự động hoá kiểu "nếu A thì B" (hẹn giờ, ngữ cảnh) ở bản này; làm plan riêng khi hub đã chạy ổn.
- Không hỗ trợ thiết bị ngoài 4 loại: công tắc (1–4 nút), cảm biến cửa, cảm biến khói, cảm biến nhiệt độ/độ ẩm.
- Không Zigbee OTA cho thiết bị, không Thread/Matter, không Zigbee2MQTT/Home Assistant.
- Không xoá code Tuya LAN trên S3 (vẫn dùng cho thiết bị Wi-Fi Tuya, cửa cuốn).
- Không app điện thoại; điện thoại dùng trang web hub.
- Không truy cập hub từ ngoài mạng nhà.

## Các giai đoạn

### Giai đoạn 0 — 👤 Người làm: chuẩn bị

**Việc làm**
- Mua ESP32-C6-DevKitC-1-N16 (bản hàn sẵn chân), cáp USB-C, cục sạc 5V.
- Cài ESP-IDF v5.3+ trên máy build.
- Liệt kê thiết bị đang có trong app Tuya: tên, loại, model (mục "Thông tin thiết bị"), gửi agent để làm bảng
  thiết bị ở giai đoạn 3.
- Tạo bot Telegram (BotFather) lấy token, lấy chat id của mình.

**Cách kiểm tra**
- Nạp ví dụ `blink` của ESP-IDF lên C6 qua cổng UART chạy được.

### Giai đoạn 1 — Khung firmware hub

**Việc làm**
- Tạo dự án ESP-IDF trong `hub/`: bảng phân vùng cho 16 MB (2 khu OTA, NVS, 2 vùng lưu của Zigbee), bật chung sóng
  Wi-Fi + Zigbee (coexistence).
- Wi-Fi: như S3 (nối lại tự động; chưa cấu hình hoặc mất Wi-Fi 45 s thì phát AP `Zigbee-Hub-XXXX` để cài đặt tại
  192.168.4.1), mDNS `zigbee-hub.local`.
- Web: trang quản trị (đăng nhập, cài Wi-Fi, mật khẩu quản trị, kênh Zigbee, tình trạng hub: uptime, RAM, Wi-Fi,
  số thiết bị), OTA qua trang web có rollback như S3.
- Zigbee: chạy vai coordinator, lập mạng lần đầu, khởi động lại thì nạp lại mạng cũ (thiết bị không phải ghép lại).
- Ghi README `hub/README.md`: cách build, nạp, cài đặt lần đầu.

**Cách kiểm tra**
- 👤 `idf.py build` không lỗi, ảnh firmware < 2 MB; nạp lên C6, vào AP cài Wi-Fi, mở `http://zigbee-hub.local`
  thấy trang đăng nhập; tình trạng hub báo "Mạng Zigbee: đang chạy, kênh 25".
- 👤 Rút điện cắm lại: cùng PAN ID / kênh như trước (hiện trên trang).

### Giai đoạn 2 — Ghép thiết bị + cluster chuẩn + trang thiết bị

**Việc làm**
- Nút "Cho phép ghép" trên web (mở 120 s, đếm ngược trên trang, bấm lần nữa để đóng sớm).
- Thiết bị mới vào: đọc thông tin cơ bản (hãng, model; thiết bị Tuya đời cũ cần đọc đúng bộ thuộc tính này lúc vào
  mạng mới chịu gửi dữ liệu), dò các cluster, tự đoán loại, cài báo cáo (reporting) cho thuộc tính cần.
- Lưu bảng thiết bị trong NVS (địa chỉ IEEE, tên do người đặt, loại, model, endpoint) — tối đa 32 thiết bị.
- Đọc theo chuẩn Zigbee:
  - Công tắc: bật/tắt từng nút (mỗi nút một endpoint), gửi lệnh bật/tắt/đảo.
  - Cảm biến cửa, khói: IAS Zone (bit báo động, pin yếu, bị tháo).
  - Nhiệt độ / độ ẩm: cluster đo nhiệt độ, độ ẩm.
  - Pin: % pin nếu thiết bị có.
- Mỗi thiết bị nhớ lúc nhận tin cuối; quá hạn (cắm điện 10 phút, chạy pin 6 giờ) thì báo "mất kết nối".
- Trang web: danh sách thiết bị theo phòng/loại, trạng thái, pin, lần cuối thấy; bấm công tắc; đổi tên, bật
  "báo Telegram khi mở" cho cảm biến cửa, xoá thiết bị (gửi lệnh rời mạng). Đủ trạng thái đang tải / trống / lỗi.

**Cách kiểm tra**
- 👤 Ghép 1 công tắc + 1 cảm biến cửa: hiện đúng loại; bấm trên web → đèn bật; mở cửa → trang đổi ngay.
- 👤 Khởi động lại hub: thiết bị còn nguyên, không phải ghép lại.

### Giai đoạn 3 — Thiết bị Tuya dùng kênh riêng (cluster `0xEF00`)

**Việc làm**
- Thêm bảng ánh xạ theo tên hãng Zigbee (dạng `_TZE200_xxx`) + model: số DP nào là nhiệt độ, độ ẩm, khói, pin,
  hệ số chia. Lấy số liệu từ bộ chuyển đổi Zigbee2MQTT cho đúng các model anh gửi ở giai đoạn 0.
- Nhận gói DP Tuya → đổi về cùng dạng trạng thái như cluster chuẩn (trang web, WebSocket, Telegram không cần biết
  thiết bị dùng kiểu nào). Trả lời gói đồng bộ giờ thiết bị Tuya hay hỏi.
- Thiết bị `0xEF00` chưa có trong bảng: vẫn ghép được, trang hiện "Chưa hỗ trợ model X" + các DP thô nhận được để
  bổ sung bảng sau.

**Cách kiểm tra**
- 👤 Ghép cảm biến khói + nhiệt độ thật: số đo khớp màn hình của thiết bị (nếu có) hoặc app Tuya trước khi chuyển;
  bấm nút test trên cảm biến khói → trạng thái "Có khói".

### Giai đoạn 4 — WebSocket cho trang web và S3

**Việc làm**
- `ws://zigbee-hub.local/ws`: kết nối xong gửi ảnh chụp toàn bộ thiết bị; sau đó mỗi thay đổi gửi 1 tin JSON
  (thiết bị, thuộc tính, giá trị). Nhận lệnh: bật/tắt/đảo công tắc. Tối đa 4 kết nối cùng lúc.
- Xác thực: trình duyệt dùng cookie đăng nhập; S3 dùng **khoá kết nối** tạo trên trang hub (hiện 1 lần, lưu NVS).
- Trang web hub chuyển sang nhận qua WebSocket, tự nối lại khi rớt (không hỏi định kỳ).
- Ghi định dạng tin nhắn vào `hub/README.md`.

**Cách kiểm tra**
- Mở 2 tab: bấm công tắc ở tab 1 → tab 2 đổi trong ≤ 1 s.
- 👤 `websocat` với khoá sai → bị từ chối; khoá đúng → nhận ảnh chụp đầu + sự kiện.

### Giai đoạn 5 — Cảnh báo Telegram

**Việc làm**
- Trang web hub: nhập token bot + chat id, nút "Gửi tin thử".
- Gửi tin khi: có khói (và khi hết khói), cửa có bật báo mở ra, thiết bị pin yếu, thiết bị mất kết nối.
- Hàng đợi gửi trong RAM (tối đa 20 tin); mất internet thì giữ và gửi lại khi có mạng, tin quá 30 phút thì bỏ và ghi
  log. Không gửi trùng: cùng cảnh báo cùng thiết bị cách nhau ≥ 1 phút.

**Cách kiểm tra**
- 👤 Bấm test cảm biến khói → Telegram nhận "🔥 Có khói: <tên>" trong ≤ 5 s.
- 👤 Rút dây mạng router (Wi-Fi vẫn có), mở cửa, cắm lại → tin tới sau khi có mạng.

### Giai đoạn 6 — S3: widget nguồn "hub"

**Việc làm**
- Cài đặt trên web S3: địa chỉ hub (mặc định `zigbee-hub.local`) + khoá kết nối.
- `src/widgets.rs`: widget thêm nguồn "hub" (thiết bị + thuộc tính) cạnh nguồn Tuya hiện có; 4 loại widget giữ
  nguyên (công tắc, cảm biến số, cảm biến bật/tắt). Tổng số widget vẫn tối đa 12.
- Thêm module client WebSocket (`src/hub.rs`) dùng `esp_websocket_client` của ESP-IDF: nối khi có cấu hình, tự nối lại
  khi rớt, cập nhật giá trị widget và báo màn hình vẽ lại giống cách Tuya đang làm; bấm nút → gửi lệnh qua WebSocket.
- Thẻ "Thiết bị" trên web S3 thêm chọn thiết bị từ danh sách của hub (lấy từ ảnh chụp đầu của WebSocket), không
  nhập tay.
- `/api/status` của S3 có trạng thái kết nối hub.

**Cách kiểm tra**
- 👤 Thêm widget công tắc hub + cảm biến nhiệt độ hub: bấm nút S3 → đèn bật; đổi trên web hub → S3 vẽ lại ≤ 1 s.
- 👤 Tắt hub → widget hub hiện "mất kết nối", camera và widget Tuya vẫn chạy; bật lại → tự nối.
- `heap_int` trong `/api/status` giảm không quá 8 KB so với bản trước.

### Giai đoạn 7 — 👤 Người làm: chuyển thiết bị khỏi Tuya

**Việc làm**
- Từng thiết bị: xoá khỏi app Tuya → reset (giữ nút ~5 s tới khi đèn nháy) → "Cho phép ghép" trên hub → đặt tên →
  đổi widget trên S3 từ nguồn Tuya sang nguồn hub.
- Thiết bị cắm điện (công tắc) chuyển trước để làm router nối dài mạng, cảm biến pin chuyển sau.
- Chuyển hết thì rút gateway Tuya.

**Cách kiểm tra**
- Theo dõi 3 ngày: không thiết bị nào "mất kết nối" quá 1 lần/ngày; Telegram báo đúng.

## Rủi ro / câu hỏi còn mở

- C6 chia một radio cho cả Wi-Fi và Zigbee: Espressif khuyên dùng 2 chip (S3 + H2) cho mạng lớn. Với ~10–30 thiết
  bị thì một C6 thường đủ; nếu giai đoạn 7 thấy rớt nhiều thì thêm H2 làm radio riêng.
- Một số cảm biến Tuya đời cũ chỉ ổn định khi nối qua router Tuya cùng hãng; gặp thì ghi model lại để xử lý riêng.
- Cảm biến khói tự kêu tại chỗ; hub + Telegram chỉ là lớp báo thêm, không thay thế.
