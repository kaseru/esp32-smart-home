# Plan Đa camera + widget Tuya

## Mục tiêu

1. Trang web có danh sách camera lấy từ đầu thu, mỗi camera hiện một ảnh chụp mẫu; bấm chọn camera nào thì màn hình
   thiết bị chuyển sang camera đó ngay (không khởi động lại), trong khoảng 3 giây.
2. 3 nút cố định Mở/Dừng/Đóng được thay bằng **widget** cấu hình trên web: rèm/cửa cuốn, công tắc bật/tắt, cảm biến
   (nhiệt độ, độ ẩm, cửa mở/đóng…). Cảm biến hiện dạng chữ nổi trên video, nút điều khiển nằm ở thanh dưới.
3. Có cài đặt ẩn/hiện camera: khi ẩn thì thiết bị ngừng kéo luồng (đỡ nóng) và cả màn hình dành cho widget.

Đo bằng: chọn kênh trên web → thiết bị đổi hình; thêm 1 công tắc + 1 cảm biến nhiệt độ trên web → thiết bị bấm
được công tắc và hiện số nhiệt độ đúng với app Tuya; tắt camera → fps = 0, màn hình hiện bảng widget.

## Ràng buộc chung

- Không ảnh hưởng thiết bị đang chạy: cấu hình cũ (kênh, công tắc cửa cuốn, cảm biến cửa) phải tự chuyển thành
  widget khi nạp bản mới, người dùng không phải nhập lại.
- Sửa ít nhất, dùng lại thứ đã có: client HTTP digest (`src/http.rs`), gọi đầu thu (`src/nvr.rs`), khởi động lại
  luồng camera (`cam::restart`), phiên Tuya (`src/tuya.rs`), API áp dụng ngay không reboot kiểu `/api/tune`.
- Không polling mới ở trang web: ảnh camera chỉ tải khi mở trang hoặc bấm "Tải lại", tải lần lượt từng ảnh. Giá trị
  widget đi kèm `/api/status` đang có, không thêm vòng hỏi riêng.
- RAM: ảnh chụp chuyển thẳng từ đầu thu sang trình duyệt theo từng khúc, không giữ cả ảnh trong RAM; tối đa 1 lượt
  chụp cùng lúc.
- Giới hạn số widget (đề xuất 12) để vòng hỏi Tuya và bộ nhớ không phình.
- Sửa giao diện web theo skill `ui-design-system`, có chụp màn hình trước khi commit.

## Không làm

- Không xem nhiều camera cùng lúc trên thiết bị (chỉ 1 bộ giải mã H.264), không xem video trực tiếp trên web.
- Không đăng nhập Tuya Cloud, không tự dò thiết bị Tuya (giao thức LAN không liệt kê được thiết bị con); thông tin
  thiết bị nhập tay hoặc dán file `devices.json` của tinytuya.
- Không hỗ trợ Tuya 3.4/3.5, không hỗ trợ nhiều gateway/nhiều thiết bị Wi-Fi rời ở bản này (xem câu hỏi 1).
- Không ngữ cảnh/tự động hoá (hẹn giờ, "nếu nhiệt độ > X thì bật…").
- Không đụng phần tối ưu nhiệt, OTA, pin, đăng nhập.

## Các giai đoạn

### Giai đoạn 1 — API danh sách camera + ảnh mẫu + đổi kênh ngay

**Việc làm**
- Thêm vào `src/nvr.rs`: đọc số kênh và tên từng kênh từ đầu thu Dahua (cấu hình `ChannelTitle`, số kênh lấy theo
  số mục trả về; kênh không có tín hiệu vẫn liệt kê, đánh dấu được nếu đầu thu báo).
- API mới (đều kiểm tra đăng nhập như các API khác trong `src/web.rs`):
  - `GET /api/cameras`: danh sách `{kênh, tên}` + kênh đang xem.
  - `GET /api/snapshot?ch=N`: chuyển tiếp ảnh JPEG từ `snapshot.cgi` của đầu thu (digest), trả từng khúc; đang có
    lượt chụp khác thì trả 429. Lỗi đầu thu trả mã lỗi + thông báo tiếng Việt như `/api/nvr`.
  - `POST /api/camera {ch}`: lưu kênh, gọi khởi động lại luồng camera, **không** reboot thiết bị.

**Cách kiểm tra**
- `curl` 3 API trên với thiết bị thật: danh sách đúng tên kênh như trên app đầu thu; ảnh mở được; đổi kênh thì màn
  hình thiết bị đổi hình trong ~3 giây, uptime trong `/api/status` không reset.
- Gọi 2 lần `snapshot` song song: lần thứ hai nhận 429; RAM trong (heap_int) không tụt quá 10 KB lúc chụp.

**Đã làm** (chưa compile được: máy agent không có toolchain Xtensa): `nvr::cameras` đọc `ChannelTitle`,
`nvr::snapshot`; `/api/cameras`, `/api/snapshot?ch=N` (chuyển tiếp từng khúc 4 KB, bận → 429),
`POST /api/camera` (lưu kênh + `cam::restart`, không reboot).

### Giai đoạn 2 — Trang web: thẻ "Camera" dạng lưới ảnh

**Việc làm**
- Thêm thẻ "Camera" ở trang chính `src/web/index.html`: lưới ảnh mẫu, mỗi ô có tên kênh; ô đang xem có viền nhấn +
  nhãn "Đang xem"; bấm ô khác → gọi đổi kênh, cập nhật ngay trên trang (không tải lại trang).
- Ảnh tải lần lượt từng kênh, có trạng thái đang tải / lỗi từng ô / danh sách trống (chưa cấu hình đầu thu) và nút
  "Tải lại ảnh".
- Ô "Kênh" trong Cài đặt › Đầu thu Dahua giữ nguyên để nhập tay khi đầu thu không trả được danh sách.

**Cách kiểm tra**
- Chụp màn hình Playwright (desktop + mobile) với dữ liệu giả: đủ trạng thái tải, lỗi, trống, có ảnh.
- Trên thiết bị thật: chọn kênh trên web → thiết bị đổi hình, ô "Đang xem" chuyển theo.

**Đã làm**: thẻ "Camera" trên trang chính (lưới ảnh, 2 cột trên mobile, nhãn "Đang xem" trên ảnh, bấm để đổi kênh,
nút "Tải lại ảnh"); đủ trạng thái đang tải / chưa cài đầu thu / lỗi + "Thử lại" / ảnh lỗi từng ô. Đã chụp bằng mock.

### Giai đoạn 3 — Mô hình widget, lưu trữ, chuyển cấu hình cũ

**Việc làm**
- Widget gồm: tên hiển thị, loại, `cid` (rỗng = thiết bị Wi-Fi trực tiếp đang cấu hình), DP, và tham số theo loại:
  - **Rèm/cửa cuốn**: 3 giá trị lệnh mở/dừng/đóng (như hiện tại).
  - **Công tắc**: DP kiểu bật/tắt.
  - **Cảm biến số**: DP, hệ số chia (vd 10 → 235 thành 23,5), đơn vị (°C, %…).
  - **Cảm biến bật/tắt**: DP, chữ cho 2 trạng thái (vd "Cửa mở"/"Cửa đóng").
  - Cờ "hiện nổi trên video" cho cảm biến.
- Lưu danh sách widget trong NVS thành khoá riêng (không nhét vào bảng cấu hình cố định trong `src/config.rs`).
- Lần đầu chạy bản mới, chưa có danh sách widget: tạo từ cấu hình cũ — công tắc cửa cuốn → widget rèm; cảm biến
  cửa (nếu có) → widget cảm biến bật/tắt "Cửa mở/Cửa đóng".
- API `GET/POST /api/widgets`: đọc / thay cả danh sách, áp dụng ngay không reboot. Hỗ trợ nhập file `devices.json`
  của tinytuya để lấy sẵn `cid`, tên và danh sách DP (người dùng chọn DP nào thành widget nào).

**Cách kiểm tra**
- Nạp lên thiết bị đang có cấu hình cũ: `GET /api/widgets` trả đúng widget rèm (+ cảm biến cửa nếu có), các nút
  vẫn mở/dừng/đóng được như trước.
- `POST` danh sách mới rồi reboot: danh sách còn nguyên.

**Đã làm**: `src/widgets.rs` (4 loại shutter/switch/sensor/contact, tối đa 12, lưu NVS khoá `widgets`, chưa có thì
dựng từ cấu hình cửa cuốn + cảm biến cửa cũ, không ghi đè NVS); `GET|POST /api/widgets` áp dụng ngay. Phần nhập
`devices.json` làm ở trình duyệt (giai đoạn 7), không cần API riêng.

### Giai đoạn 4 — Tuya nhiều thiết bị con trên cùng gateway

**Việc làm**
- `src/tuya.rs`: thay phần chỉ nhận cửa cuốn + cảm biến cửa bằng bảng trạng thái chung theo (`cid`, DP) cho mọi
  widget; hỏi trạng thái mọi `cid` có trong danh sách widget (giữ nhịp 5 s hiện tại, gom các cid trong một lượt).
- Lệnh gửi chung: "đặt DP X của cid Y = giá trị" (rèm gửi chuỗi lệnh, công tắc gửi true/false đảo trạng thái).
- `/api/status` thêm mảng giá trị widget; `POST /api/widget/<id>` để bấm widget từ web. `/api/door` giữ lại cho
  script cũ, chuyển vào widget rèm đầu tiên.

**Cách kiểm tra**
- Có 1 công tắc + 1 cảm biến nhiệt độ trên gateway: bấm công tắc trên app Tuya → `/api/status` đổi trong ≤ 5 s;
  bấm qua `POST /api/widget` → đèn bật/tắt thật; số nhiệt độ khớp app Tuya.
- Log không có lỗi giải mã khung; mất kết nối gateway thì mọi widget hiện "mất kết nối".

**Đã làm**: `src/tuya.rs` nhớ mọi DP theo (cid, DP) (tối đa 64), hỏi mỗi cid có trong widget một lần mỗi 5 s và ngay
khi danh sách widget đổi; lệnh chung "đặt DP" (JSON dựng bằng serde, không ghép chuỗi). `widgets::text/is_on/run`
(định dạng "23,5°C", bật/tắt, lệnh rèm/công tắc); `/api/status.widgets`, `POST /api/widget`, `/api/door` chuyển
vào widget rèm đầu tiên. Màn hình thiết bị tạm nối nút cũ vào widget rèm đầu tiên (giai đoạn 5 làm lại).

### Giai đoạn 5 — Màn hình thiết bị: thanh widget + chữ nổi

**Việc làm** (`src/ui.rs`, `src/main.rs`)
- Thanh dưới vẽ 3 widget điều khiển của trang hiện tại (rèm chiếm cả thanh với Mở/Dừng/Đóng như cũ; công tắc hiện
  tên + trạng thái bật/tắt).
- Nút: bấm trái/giữa/phải = bấm widget ở ô tương ứng; **giữ phải 1 s = sang trang widget tiếp theo** (chỉ khi có
  hơn 1 trang); giữ giữa 1 s vẫn là bảng thông số. Khi chỉ có 1 widget rèm thì hành vi giống hệt bản cũ
  (giữ phải = đóng).
- Cảm biến có cờ "hiện nổi": chữ nổi góc trên trái video (vd "23,5°C · 68%"), xếp dưới nhãn cửa hiện có, không
  đè huy hiệu pin; màn hình không video (`draw_info`) cũng hiện các giá trị này.

**Cách kiểm tra**
- Chụp màn hình qua `tools/capture.py` các trường hợp: 1 widget rèm (giống bản cũ), 3 công tắc, 5 widget (2 trang),
  có 2 cảm biến nổi trên video.
- Bấm thật từng nút đúng widget; fps video không giảm quá 1 so với trước khi có chữ nổi.

**Đã làm**: `src/ui.rs` chia trang (rèm 1 trang, công tắc 3/trang), nút bấm theo ô, giữ phải sang trang (1 trang
rèm thì vẫn Đóng), chấm trang dưới thanh nút, công tắc xanh khi bật; cảm biến "hiện nổi" thành các nhãn góc trên
trái (tối đa đến trên vùng toast, chừa chỗ huy hiệu pin), màn không video hiện "tên: giá trị". Thanh nút vẽ lại khi
danh sách widget / giá trị Tuya / trang đổi. Chụp màn hình thiết bị thật để ở bước 👤.

### Giai đoạn 6 — Ẩn/hiện camera

**Việc làm**
- Thêm cài đặt "Hiện camera" (mặc định bật), áp dụng ngay như các mục ở `/api/tune`.
- Tắt: luồng camera dừng hẳn và đóng bộ giải mã (trạng thái "Camera đang tắt"); vùng trên màn hình thành bảng widget
  cỡ chữ lớn: cảm biến dạng ô số, công tắc dạng ô bật/tắt; ô đang chọn theo nút bấm như giai đoạn 5.
- Bật lại: luồng chạy lại không cần reboot.
- Trên web: công tắc này đặt trong thẻ "Camera" (giai đoạn 2); khi tắt thì lưới ảnh vẫn xem được.

**Cách kiểm tra**
- Tắt camera: `/api/status` cho `cam_fps` = 0, CPU nhân 1 giảm rõ, màn hình hiện bảng widget; bật lại: có hình sau
  ~3 giây; reboot vẫn giữ lựa chọn.

**Đã làm**: cấu hình `show_cam` (mặc định 1, nhận qua `/api/tune`, có trong `/api/status`); tắt thì task camera
đóng bộ giải mã và ngủ tới khi `cam::restart()` đánh thức (không vòng chờ); màn hình thành bảng 2×3 ô widget, ô
đang điều khiển bằng nút có viền xanh. Web: công tắc "Hiện camera trên thiết bị" trong thẻ Camera.

### Giai đoạn 7 — Trang web: thẻ widget + mục cài đặt widget

**Việc làm**
- Thẻ "Cửa cuốn" trên trang chính thay bằng thẻ "Thiết bị Tuya": mỗi widget một ô (rèm có 3 nút, công tắc có nút
  bật/tắt, cảm biến hiện số), cập nhật theo `/api/status` đang có.
- Cài đặt › "Cửa cuốn (Tuya LAN)" đổi thành "Tuya": giữ phần kết nối gateway (IP, id, local key); thêm danh sách
  widget có thêm / sửa / xoá / đổi thứ tự / nhập `devices.json`. Lưu áp dụng ngay, không reboot.
- Đủ trạng thái: chưa cấu hình gateway, danh sách trống, đang lưu (khoá nút), lỗi lưu.

**Cách kiểm tra**
- Chụp màn hình Playwright desktop + mobile các trạng thái trên.
- Thêm widget trên web → thanh nút trên thiết bị đổi ngay, không reboot.

**Đã làm**: thẻ "Thiết bị Tuya" thay thẻ "Cửa cuốn" (rèm 3 nút, công tắc dạng switch, cảm biến số, cảm biến bật/tắt
dạng nhãn; khoá khi mất kết nối; trạng thái chưa cài kết nối / chưa có widget). Cài đặt › "Tuya": giữ 4 ô kết nối,
bỏ các ô cửa cuốn cũ, thêm danh sách widget (đưa lên/xuống, sửa, xoá có xác nhận) + hộp thoại thêm/sửa + nhập
`devices.json` (chọn từng DP, đoán loại/hệ số/đơn vị). Mỗi thay đổi lưu ngay qua `/api/widgets`. Đã chụp bằng mock
(desktop, mobile, wide, sáng/tối).

### 👤 Người làm — Build, nạp và thử trên thiết bị thật

**Việc làm**: `tools/build.sh`, nạp OTA (`tools/ota.sh`) lên thiết bị đang có cấu hình cũ; thử các mục "Cách kiểm
tra" của giai đoạn 1, 3, 4, 5, 6 với đầu thu và gateway thật; cập nhật README (API mới) và tăng version (0.8.0).

**Cách kiểm tra**: thiết bị chạy liên tục 24 giờ không tự reboot, nhiệt độ chip không cao hơn bản cũ khi camera bật.

## Rủi ro / câu hỏi còn mở

1. Thiết bị Tuya của anh nằm cùng 1 gateway Zigbee hay có cả thiết bị Wi-Fi rời (ổ cắm, công tắc Wi-Fi)? Plan đang
   giả định cùng 1 gateway; thiết bị Wi-Fi rời thì mỗi cái 1 kết nối TCP + local key riêng, tốn RAM, để bản sau.
2. Lấy `cid`/DP: đề xuất dán `devices.json` (tinytuya wizard) + nhập tay; anh có sẵn file này chưa?
3. Ảnh `snapshot.cgi` lấy luồng chính, có đầu thu trả ảnh 1080p (~300 KB) mất 1–2 s/ảnh; 16 kênh tải lần lượt
   sẽ mất ~20 s. Nếu chậm quá thì thêm cache ảnh trên thiết bị (tốn PSRAM) — chưa đưa vào plan.
4. Cách bấm nút khi > 3 widget (giữ phải = sang trang) làm mất "giữ phải = đóng" ở trang có công tắc; anh thấy ổn
   không, hay muốn kiểu khác (vd trái/phải chọn, giữa bấm)?
5. Một số cảm biến Zigbee ngủ, gateway chỉ trả giá trị khi cảm biến tự gửi: lúc mới bật có thể hiện "–" vài phút.
