# Plan ESP32-P4 + màn 7" cảm ứng điện dung

> Viết ngày 18/12/2026, đọc ở commit `e8f43ce` (v0.7.42, nhánh `tft35-touch`). Chưa có bo trong tay: chưa biết chip
> màn, chip cảm ứng, chân cắm. Giả định theo các bo P4 7" phổ biến: màn MIPI-DSI 1024×600, cảm ứng điện dung qua I2C,
> Wi-Fi do một con ESP32-C6 trên bo đảm nhận (P4 không có Wi-Fi), nối với P4 qua SDIO.
>
> Trạng thái: **chờ có mạch**. Chưa làm giai đoạn nào; bắt đầu từ giai đoạn 0 khi có bo.

## Mục tiêu

Cùng một mã nguồn build ra **hai firmware**: bản S3 như hiện tại (bo zhengchen 1.54" và bo 3.5" ILI9488, chạy y như
v0.7.42) và bản P4 cho bo 7". Trên bản P4 mọi chức năng đều có: xem camera, widget chạm, web, Tuya, Zigbee, Telegram,
Tự động, Apple Home, OTA.

Đo bằng:
- Bản P4: video phủ cả màn 1024×600 đạt **≥ 15 khung/giây** với luồng phụ 640×360. Đọc số ở mục "Chẩn đoán" trên
  trang web và ở `/api/status` (dec_us, show_us).
- Bản P4: chạm vào ô widget thì ô sáng lên trong **≤ 100 ms**. Chạm lệch **≤ 5 điểm ảnh** ở 4 góc và giữa màn, không
  cần hiệu chỉnh.
- Bản P4 chạy liền **2 giờ** không khởi động lại. Wi-Fi không rớt.
- Bản S3 sau mỗi giai đoạn: hai bo S3 đang dùng nạp OTA vẫn chạy như cũ, camera vẫn đạt số fps như trước.

## Ràng buộc chung

- Không ảnh hưởng các panel S3 đang chạy. Code riêng của P4 không được làm bản S3 tốn thêm RAM trong hay chậm đi.
- Chọn chip lúc build (target Rust + sdkconfig riêng cho từng chip). Trên cùng một chip, loại bo vẫn chọn lúc chạy như
  hiện tại (`src/board.rs`, NVS `app`/`hw`). Trên P4, khi chưa lưu cấu hình thì mặc định là preset bo 7".
- Mọi khác biệt phần cứng vẫn gom trong `src/board.rs`, `src/lcd.rs`, `src/touch.rs`. Code mạng và logic (RTSP, NVR,
  Tuya, Zigbee, Telegram, Tự động, Apple Home, web) không rải điều kiện theo chip.
- sdkconfig tách làm ba phần: phần chung, phần riêng S3, phần riêng P4. Phần riêng S3 giữ nguyên các dòng đang có cùng
  lời giải thích. Các dòng chỉnh RAM trong đã đo cho S3 (plans/INTERNAL_RAM_PLAN.md) không tự động chép sang P4.
- Quy tắc "không dùng esp_lcd" trong plans/TFT35_TOUCH_PLAN.md chỉ áp dụng cho đường SPI của S3. Màn DSI dùng
  esp_lcd (DSI không có cách nào khác). Mọi lần chờ màn vẫn phải có giới hạn thời gian.
- Làm theo thứ tự giai đoạn. Mỗi giai đoạn: build lại cả hai bản, tăng version, ghi README như các commit trước.
- Sửa ít nhất có thể, dùng lại thứ đã có. Đã có sẵn: bộ giải mã H.264, khung vẽ, font, bộ mô phỏng màn của trang web,
  luồng OTA.

## Không làm

- Không dùng bộ mã hoá H.264 phần cứng của P4. Panel chỉ giải mã.
- Không xem luồng chính (1080p / 4 MP): giải mã bằng phần mềm không kịp. Vẫn dùng luồng phụ như bản S3.
- Không làm Ethernet, loa, micro, thẻ nhớ, dù bo có sẵn. Camera MIPI-CSI (bật màn khi có người) làm sau, ở
  plans/P4_PRESENCE_PLAN.md.
- Không chạy Zigbee trên con C6 của bo 7". C6 chỉ làm Wi-Fi cho P4. Hub Zigbee vẫn là mạch C6 riêng
  (plans/ZIGBEE_HUB_PLAN.md), panel nói chuyện với hub qua `src/zgw.rs` như bản S3. Lý do: C6 chỉ có một bộ phát
  sóng dùng chung cho Wi-Fi và Zigbee, video sẽ bị giật. Ngoài ra phải tự viết firmware C6 gộp esp_hosted với Zigbee.
- Không làm lưới nhiều camera cùng lúc. Việc đó thuộc plans/MULTI_CAMERA_WIDGETS_PLAN.md.
- Không chạy một file firmware cho cả hai chip. Không đổi giao diện trang web, trừ phần cấu hình phần cứng và thẻ
  "Màn hình thiết bị".
- Không hỗ trợ cùng lúc nhiều loại màn 7". Chỉ làm đúng màn của bo đã mua. Màn khác để plan sau.

## Các giai đoạn

### Giai đoạn 0 — 👤 Người làm: chọn bo và ghi thông số

**Việc làm:**
- Mua bo. Ghi tên mẫu và link trang hãng.
- Ghi lại các thông số sau:
  - chip màn (EK79007, JD9165, ILI9881C…) và độ phân giải;
  - chip cảm ứng (GT911, FT5x06, CST…) và chân I2C, RST, INT của nó;
  - chân đèn nền;
  - revision của P4: đọc trong log khởi động của firmware mẫu, dòng `chip revision: v1.x` hoặc `v3.x`;
  - dung lượng flash và PSRAM;
  - chân SDIO nối sang C6 và phiên bản firmware esp_hosted đang có trên C6.
- Chạy thử firmware mẫu của hãng một lần để chắc bo không lỗi: màn lên hình, chạm được, có Wi-Fi.

**Cách kiểm tra:** đủ các thông số trên, ghi vào cuối plan này (mục "Thông số bo"). Firmware mẫu chạy đủ màn, chạm và
Wi-Fi.

### Giai đoạn 1 — Build được cho hai chip

**Việc làm:**
- Thêm target P4 (RISC-V) bên cạnh target S3 trong cấu hình cargo. Tách sdkconfig như mục ràng buộc. Trong
  `tools/build.sh`, `tools/flash_serial.sh`, `tools/ota.sh`, `tools/setup.sh` thêm lựa chọn chip; mặc định vẫn là S3.
  File ra mang tên chip, ví dụ `nvr-panel-esp32p4.bin`.
- Bộ giải mã H.264 (`components/esp_h264`): lấy thêm thư viện `libtinyh264.a` cho P4 từ upstream esp_h264 1.5.1, đúng
  bản theo revision chip. Đổi tên hai hàm cấp phát bằng objcopy của RISC-V như đã làm với bản S3, rồi cập nhật
  `components/esp_h264/README.md`. Đoạn mã assembly của S3 chỉ build cho S3.
- Phần chỉ có ở S3 (màn SPI, XPT2046, pin, chốt nguồn, nút cứng) chỉ chạy khi cấu hình bo cần đến. Trên P4 tạm thời
  không có màn, không có cảm ứng; firmware vẫn khởi động bình thường.
- Mức xung CPU trong `src/tune.rs` (160/240 MHz) đổi theo chip: P4 chạy 360/400 MHz.

**Cách kiểm tra:**
- Build cả hai bản không lỗi.
- Bản S3 nạp OTA lên hai bo đang dùng: chạy như v0.7.42, camera đạt số fps như trước.
- Bản P4 nạp qua cổng serial: khởi động được, lệnh trên cổng serial (`src/console.rs`) dùng được, log không báo lỗi
  ngoài lỗi "chưa có Wi-Fi".

### Giai đoạn 2 — Wi-Fi qua C6

**Việc làm:**
- Thêm hai component `esp_wifi_remote` và `esp_hosted` cho bản P4, cấu hình chân SDIO theo giai đoạn 0. Code Wi-Fi
  trong `src/net.rs` giữ nguyên nếu chạy được qua lớp remote. Nếu không được, chỉ thay phần khởi tạo, phần còn lại
  giữ nguyên.
- Kiểm tra các lệnh chỉnh Wi-Fi đang có: công suất phát, chế độ tiết kiệm điện, AP cài đặt, quét mạng. Lệnh nào C6
  không hỗ trợ thì bỏ qua và ghi một dòng cảnh báo, không được làm dừng máy.
- Firmware esp_hosted trên C6 phải khớp phiên bản với bản P4. Nếu không khớp, 👤 người làm nạp lại firmware C6 theo
  hướng dẫn của esp_hosted.

**Cách kiểm tra:**
- Bản P4 kết nối Wi-Fi nhà và mở được trang web.
- Nạp OTA qua web được.
- AP cài đặt hiện ra khi chưa có Wi-Fi.
- Telegram và Apple Home hoạt động.
- RTSP nhận và giải mã luồng phụ (chưa có màn): `/api/status` báo dec_us và fps. Ghi các số đó vào plan để so với S3
  (~42 ms/khung 640×368).

### Giai đoạn 3 — Màn DSI

**Việc làm:**
- Thêm loại màn DSI vào `src/board.rs` và preset bo 7" lấy chân từ giai đoạn 0. Nâng độ rộng màn tối đa lên 1024 (dùng
  cho mảng tạm có kích thước cố định).
- Trong `src/lcd.rs` thêm đường DSI bằng esp_lcd:
  - nạp chuỗi lệnh khởi tạo của chip màn;
  - bộ đệm khung nằm ở PSRAM, DMA tự đẩy ra màn;
  - đèn nền dùng lại cách điều khiển đang có.
- Khung vẽ, ảnh chụp màn hình (thẻ "Màn hình thiết bị") và giao diện hiện tại dùng nguyên. Tạm thời giao diện vẽ theo
  cỡ của màn 480×320, đặt ở giữa màn.

**Cách kiểm tra:**
- Màn trạng thái hiện đúng màu, không lật, không rách hình.
- Ảnh chụp trên trang web ra 1024×600.
- Chỉnh đèn nền trên web thì màn sáng/tối theo.
- RAM trong còn trống ≥ 120 KB (heap_int_min ở "Chẩn đoán").

### Giai đoạn 4 — Cảm ứng điện dung

**Việc làm:**
- Trong `src/touch.rs` thêm đường đọc cảm ứng qua I2C cho đúng chip ở giai đoạn 0. Có chân INT thì dùng ngắt, không
  có thì đọc định kỳ mỗi 20 ms.
- Kết quả đưa ra đúng loại sự kiện chạm mà giao diện đang dùng, nên `src/ui.rs` không phải sửa.
- Bỏ hiệu chỉnh: toạ độ chỉ cần xoay theo hướng màn. Trên P4 ẩn nút "Hiệu chỉnh cảm ứng" của trang web.

**Cách kiểm tra:**
- Chạm 4 góc và giữa màn, lệch ≤ 5 điểm ảnh. Xem toạ độ trong `/api/status` hoặc phần trạng thái cảm ứng.
- Chạm ô widget: ô sáng lên ≤ 100 ms và lệnh được gửi đi.
- Vuốt chuyển trang hoạt động như trên bo 3.5".

### Giai đoạn 5 — Video cả màn bằng PPA

**Việc làm:**
- Phóng khung hình đã giải mã lên 1024×600 bằng bộ PPA của P4 (phần cứng phóng to và đổi màu). Giữ tỉ lệ, cắt phần
  thừa như bản S3. Nếu PPA không nhận được YUV420 của bộ giải mã thì đổi màu bằng phần mềm ở cỡ gốc rồi để PPA phóng.
- Bản S3 giữ đường phóng bằng phần mềm đang có.
- Chuyển hai luồng giải mã sang hai lõi của P4 như cấu hình S3, rồi đo lại.

**Cách kiểm tra:**
- Luồng phụ 640×360 phủ cả màn đạt ≥ 15 khung/giây.
- show_us (thời gian đưa khung ra màn) dưới 10 ms.
- CPU lõi 1 dưới 80% (mục "Chẩn đoán").
- Hình không vỡ, không rách khi xem 10 phút.

### Giai đoạn 6 — Bố cục giao diện cho 1024×600

**Việc làm:**
- `src/ui.rs` đang vẽ theo cỡ 240×240 rồi nhân 1,5 cho màn 480×320. Đổi sang ba nhóm cỡ: nhỏ (240), vừa (480), lớn
  (1024). Kích thước và font chọn theo nhóm.
- Nhóm lớn:
  - hàng widget nhiều ô hơn mỗi trang, ô to cỡ ngón tay (≥ 80 điểm ảnh);
  - màn trạng thái và bảng CPU/RAM dàn theo bề ngang.
- Tạo thêm hai cỡ font lớn bằng `tools/genfont.py`. Hai cỡ này chỉ có trong bản P4, để flash của bản S3 không tăng.
- Bộ mô phỏng màn của trang web thêm cỡ 1024×600.

**Cách kiểm tra:**
- Ảnh chụp từ bộ mô phỏng ở cả ba cỡ: cỡ 240 và 480 giống hệt trước khi sửa (so từng điểm ảnh với ảnh chụp ở v0.7.42).
- Cỡ 1024 chữ đọc rõ từ 2 m, không chữ nào bị cắt.
- Trên máy thật bấm được mọi ô.

### Giai đoạn 7 — OTA không nạp nhầm chip

**Việc làm:** khi nhận file OTA (trang web và `tools/ota.sh`), đọc mã chip trong phần đầu file ảnh. Nếu khác chip đang
chạy thì từ chối ngay, trước khi ghi flash, và báo lỗi rõ trên trang web.

**Cách kiểm tra:**
- Tải bản S3 lên bo P4 và ngược lại: bị từ chối, máy vẫn chạy bản cũ.
- Tải đúng bản thì nạp bình thường.

### Giai đoạn 8 — 👤 Người làm: chạy thử dài

**Việc làm:** treo bản P4 chạy 2 giờ, xem camera liên tục, chạm widget vài lần. Sau đó nạp bản S3 cuối cùng lên hai bo
S3 và chạy 2 giờ.

**Cách kiểm tra:**
- Không khởi động lại: uptime liên tục, `/api/log` không có panic.
- heap_int_min không giảm dần theo thời gian.
- Bản P4 đạt ≥ 15 khung/giây. Bản S3 đạt số fps như v0.7.42.

## Rủi ro / câu hỏi còn mở

- Wi-Fi qua C6 là chỗ dễ vướng nhất: esp-idf-svc có thể không chạy được qua `esp_wifi_remote`. Giai đoạn 2 phải thử
  sớm, trước khi đầu tư vào màn.
- Toolchain Rust: cần kiểm tra bộ `esp` đang cài có build được target RISC-V với `build-std` không. Nếu không thì
  dùng nightly cho bản P4.
- Bản P4 revision v1.x và v3.x dùng thư viện tinyh264 và cấu hình khác nhau. Phải biết đúng revision ở giai đoạn 0.
- Chưa biết chip màn và chip cảm ứng: giai đoạn 3–4 có thể phải tìm chuỗi khởi tạo màn trong mã mẫu của hãng.
- Nếu màn là loại dọc (ví dụ 720×1280), cần xoay khung hình 90° bằng PPA, và giao diện nằm ngang phải thử lại.

## Thông số bo

(điền ở giai đoạn 0)

Dự kiến (18/12/2026, chưa kiểm trên bo thật): bo dòng Guition JC-P4. Người dùng gửi ảnh bản 10.1" `JC8012P4A1C`
(800×1280 màn dọc, chip P4 **v3.2**, firmware mẫu ESP-Brookesia, có camera, loa). Bản 7" cùng dòng nhiều khả năng là
`JC1060P470C`: 1024×600 nằm ngang, màn JD9165, cảm ứng GT911. Có bo thì đối chiếu lại từng dòng.
