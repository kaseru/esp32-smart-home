# Plan ESP32-P4 + màn 7" cảm ứng điện dung

> Viết ngày 18/12/2026, đọc ở commit `e8f43ce` (v0.7.42, nhánh `tft35-touch`). Chưa có bo trong tay: chưa biết chip
> màn, chip cảm ứng, chân cắm. Giả định theo các bo P4 7" phổ biến: màn MIPI-DSI 1024×600, cảm ứng điện dung qua I2C,
> Wi-Fi do một con ESP32-C6 trên bo đảm nhận (P4 không có Wi-Fi), nối với P4 qua SDIO.
>
> Trạng thái (21/12/2026): đã có bo. Giai đoạn 0 xong. Giai đoạn 1 đã build và chạy được trên bo, trừ bước OTA bản S3
> lên hai bo đang dùng (chưa làm). Wi-Fi qua C6 (giai đoạn 2) đã lên một phần, xem ghi chú ở giai đoạn 2. Giai đoạn
> 3–4 (màn DSI, cảm ứng GT911) đã chạy trên bo ở v0.7.53. Người dùng chưa xác nhận màu, hướng màn và độ lệch chạm.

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

**Đã làm (21/12/2026):**
- ESP-IDF v5.5.1 chỉ hỗ trợ P4 tới revision v1.99, nên bản P4 build bằng ESP-IDF **v5.5.7** (`~/esp/esp-idf-v5.5.7`,
  `tools/env.sh` tự chọn theo `CHIP`). Bản S3 vẫn dùng v5.5.1.
- `tools/build.sh --chip esp32p4` ra file trong `build/esp32p4/`. `CHIP=esp32p4 tools/flash_serial.sh` nạp qua
  cổng USB của bo, bootloader ở 0x2000. Bootloader P4 quá 24 KB nên log bootloader hạ xuống mức WARN.
- sdkconfig tách 3 phần. Phần chung cộng phần S3 ra đúng các dòng `CONFIG_` như trước (đã so).
- Thêm preset bo `p4_7`: mọi chân của S3 đặt -1. `Panel::Dsi` tạm thời chỉ vẽ vào bộ nhớ, 480×320.
- P4 v3 lấy xung từ PLL 400 MHz nên chỉ chạy được 400/200/100 MHz, không có 360. Mức "240" ứng với 400 MHz, "160"
  ứng với 200 MHz, chế độ tự động hạ xuống 100 MHz.
- Console đọc lệnh qua USB-Serial/JTAG. Tên AP lấy MAC của C6.
- Kết quả trên bo: khởi động được, lệnh `hw` trên console chạy, AP `Domus-5A91` hiện ra, web server chạy. Không có
  panic sau 1 phút. Chưa làm: OTA bản S3 lên hai bo đang dùng.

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

**Ghi chú (21/12/2026):** đã thêm `components/p4_hosted` (kéo `esp_wifi_remote` + `esp_hosted` chỉ cho target P4).
`src/net.rs` chạy nguyên qua lớp remote. AP cài đặt đã hiện ra. Còn lại:
- host esp_hosted **3.1.0**, trong khi C6 chạy **2.13.1**. Log báo `major version mismatch — OTA coprocessor from host`
  nhưng AP vẫn chạy. Chọn một trong hai: ghim esp_hosted về 2.x cho khớp C6, hoặc nâng firmware C6.
- AP mở ở 192.168.71.1 (mặc định của esp-idf-svc), trong khi log và màn hình ghi 192.168.4.1. Đã sửa ở v0.7.54 cho
  cả hai chip: địa chỉ đọc từ netif AP (`net::ap_url`). Màn 7" hiện hướng dẫn cài đặt trong ô camera khi đang phát AP.
- v0.7.55: Wi-Fi qua C6 nối được mạng nhà (người dùng tự cài, log thấy đã nối "DHome"). Cấu hình lưu xong áp dụng ngay
  cho cả hai chip, không khởi động lại (`web::apply_live`: Wi-Fi đổi trực tiếp, đầu thu, Tuya, gateway nối lại).
- Tên mDNS của bản P4 là `domus7.local` (không tranh `domus.local` của bo S3), không có tên cũ `nvr-panel`.
- Đo 21/12/2026 (v0.7.55, 5 phút, luồng phụ 640×368 qua RTSP, giao diện lưới 1024×600): giải mã **~21 ms/khung**
  (S3 ~42 ms), show_us **~53 ms**, 14–18 khung/giây, CPU lõi 0 ~20 %, lõi 1 55–65 % (tác vụ cam 57 %), RAM trong còn
  ~220 KB (heap_int_min 126 KB, đứng yên suốt 5 phút), PSRAM còn 28,3/32 MB, 33 °C, RSSI -23 dBm. Show_us là chỗ
  nghẽn: phóng bằng phần mềm + đảo byte sang framebuffer DPI. Giai đoạn 5 (PPA) nhắm < 10 ms.
- OTA qua Wi-Fi chạy được (v0.7.55 → v0.7.56 bằng `curl --data-binary @build/esp32p4/domus.bin http://domus7.local/ota`).
  Chưa thử Telegram, Apple Home.
- v0.7.57, dồn sang PSRAM + bớt CPU:
  - Code chạy từ PSRAM (`CONFIG_SPIRAM_XIP_FROM_PSRAM`), nên ghi flash không tắt cache. Vì vậy mọi luồng
    (`crate::spawn` trên P4) và httpd đặt ngăn xếp trong PSRAM.
  - `SPIRAM_MALLOC_ALWAYSINTERNAL=16`.
  - esp_hosted: ngăn xếp tác vụ và bộ đệm SDIO 2×30 KB ở PSRAM.
  - lcd vẽ thẳng vào framebuffer DPI: không còn bộ đệm 1,2 MB thứ hai, không chép, không đảo byte (`gfx::fb_px`: P4
    giữ thứ tự byte gốc). Flush chỉ còn ghi cache xuống.
  - Phóng ảnh camera: dòng / cột nguồn lặp lại thì chép, không tính lại.
  - Đo, mỗi lần 1 phút:

    | | Trước | Sau |
    |---|---|---|
    | RAM trong còn trống | ~223 KB (min 122 KB) | ~376 KB (min 338 KB) |
    | Camera toàn màn: show_us | 141 ms | 58 ms |
    | Camera toàn màn: CPU lõi 1 | 94 % | 63 % |
    | Lưới: show_us | 53 ms | 40 ms |
    | Lưới: CPU lõi 1 | ~58 % | ~55 % |

  - Còn ở RAM trong: tác vụ hệ thống IDF (tiT, main, esp_timer, ipc, IDLE) và h264FilterTask (thư viện đóng gói sẵn).
- v0.7.68: bỏ `CONFIG_SPIRAM_XIP_FROM_PSRAM`. Khi code chạy từ PSRAM, màn thỉnh thoảng nháy cả màn: không báo
  underrun, không vẽ lại toàn màn, đổi nguồn vẫn nháy, các bản trước v0.7.57 không bị.
  - Ghi flash lại tắt cache, nên các luồng có ghi flash dùng ngăn xếp RAM trong: flog, touch, httpd. Các luồng
    còn lại vẫn để ngăn xếp ở PSRAM (`spawn_psram`).
  - v0.7.67 panic lúc khởi động và tự quay về bản cũ. Nguyên nhân: hàm `rom_putc2` (bắt chữ "underrun") nằm trên
    flash. Bản v0.7.68 đặt hàm này vào IRAM.
  - Đo trên giao diện lưới: show_us 43 ms (trước 40), giải mã 23 ms (trước 21), vẫn 15 khung/giây, CPU lõi 1
    51–60 %. RAM trong còn 342 KB (min 308 KB), PSRAM còn trống thêm 4,9 MB.
- v0.7.70–0.7.73: tìm ra nguyên nhân màn chớp. Mỗi khung hình cần một ngắt để nạp DMA cho khung sau; ngắt đến trễ
  quá ~0,9 ms là màn mất khung. Đo bằng `dsi::on_frame` (xem mục `dsi` của /api/diag).
  - Nguyên nhân chính: `sysmon::task_snapshot` chạy 5 giây một lần, tắt ngắt để đếm từng byte ngăn xếp còn trống
    (~170 KB, phần lớn ở PSRAM từ v0.7.57). Mọi lần mất khung đều rơi đúng bội số của 5 giây. Sửa ở v0.7.73: chỉ
    chạy khi mở mục tác vụ trên web (/api/diag?tasks=1), và chạy ngay sau khi một khung vừa bắt đầu.
  - Nguyên nhân phụ: xoá flash tắt cache nên giữ luôn ngắt này. Sửa ở v0.7.71: `CONFIG_LCD_DSI_ISR_CACHE_SAFE=y`.
    Lúc xoá phân vùng OTA: từ 80 lần hở (lâu nhất 163 ms) còn 1 lần.
  - Kết luận của v0.7.68 (do chạy code từ PSRAM) là sai. Con số "0 underrun" của v0.7.64–0.7.69 cũng không có giá
    trị: esp_lcd không báo gì kể cả khi mất 80 khung.
  - Chốt ngày 22/12/2026: vẫn để code chạy từ flash, không bật lại `CONFIG_SPIRAM_XIP_FROM_PSRAM`. Thứ tự ưu tiên khi
    tối ưu: CPU, rồi RAM trong, rồi PSRAM.
- v0.7.74: trang web có số liệu bộ nhớ flash (chip, ngăn firmware, NVS), đọc một lần lúc khởi động
  (`sysmon::read_flash`). Đo trên máy: firmware 4,8 / 6,0 MB, NVS 4,4 / 19,7 KB.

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

**Đã làm (21/12/2026, v0.7.53):** `src/dsi.rs` (esp_lcd DSI + DPI, framebuffer DPI 1 bộ ở PSRAM). `flush` đảo byte từng
vùng chép sang framebuffer DPI rồi ghi cache xuống. Màn dùng ngay giao diện lưới 1024×600 của plans/P4_DASHBOARD_PLAN.md,
không qua bước tạm 480×320. Giữ `MAX_W` = 480: cam.rs đã tự cấp phát trên heap khi màn rộng hơn. Đèn nền PWM 20 kHz.
Log: `dsi: JD9165 1024x600 on`. Chưa kiểm: màu, hướng màn, rách hình, heap_int_min.

### Giai đoạn 4 — Cảm ứng điện dung

**Việc làm:**
- Trong `src/touch.rs` thêm đường đọc cảm ứng qua I2C cho đúng chip ở giai đoạn 0. Có chân INT thì dùng ngắt, không
  có thì đọc định kỳ mỗi 20 ms.
- Kết quả đưa ra đúng loại sự kiện chạm mà giao diện đang dùng, nên `src/ui.rs` không phải sửa.
- Bỏ hiệu chỉnh: toạ độ chỉ cần xoay theo hướng màn. Trên P4 ẩn nút "Hiệu chỉnh cảm ứng" của trang web.

**Đã làm (21/12/2026, v0.7.53):** đọc GT911 bằng driver I2C master, hỏi mỗi 15–25 ms, mọi lần đọc giới hạn 20 ms. Không
tìm thấy chip ở 0x5D/0x14 thì reset một lần (INT thấp → 0x5D). Ánh xạ đồng nhất thay cho hiệu chỉnh. Trang web ẩn nút
"Hiệu chỉnh cảm ứng". Log khi người dùng chạm thử: chạm, nhấn và vuốt ra đúng sự kiện, tọa độ nằm trong 1024×600.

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

**Đã làm (22/12/2026, v0.7.94):** `src/ppa.rs` + `components/ppa_shim`. PPA không nhận I420 của bộ giải mã, nên CPU xếp
lại thành YUV420 xen kẽ (chỉ phần ảnh được hiện), PPA phóng và đổi màu. PPA chỉ phóng theo bước 1/16: ảnh cắt thêm vài
phần trăm, mép phải / dưới thiếu tối đa vài điểm ảnh thì lặp lại mép. PPA lỗi hoặc không trả lời thì CPU vẽ như cũ (`scaler` trong
/api/status: `ppa` / `cpu`). Cảnh đứng yên thì vẽ thưa đi (v0.7.93, `Motion` trong cam.rs, trước chỉ bo S3 có).

| Giao diện lưới, mỗi lần ~1 phút | v0.7.92 | v0.7.93 | v0.7.94 |
|---|---|---|---|
| show_us | 49,8 ms | 48,8 ms | 18,6 ms |
| CPU lõi 1, trung bình | 66–69 % | ~54 % (cảnh yên), 98 % (có chuyển động) | 43–45 % |
| CPU lõi 1, cao nhất | 85–88 % | 98 % | 57 % |

show_us chưa đạt mục tiêu < 10 ms. Không mất khung màn hình nào (`dsi`: late 0, lost 0).

### Giai đoạn 6 — Bố cục giao diện cho 1024×600

Giai đoạn này đã chuyển sang plan riêng: plans/P4_DASHBOARD_PLAN.md (màn lưới kiểu thẻ: chọn mẫu bố cục, gán thẻ
camera, nút, cảm biến, thời tiết, lịch, hệ thống). Giai đoạn 1–4 bên đó làm được trước khi có bo, nhờ bộ mô phỏng
trên bản S3.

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

Đọc ngày 21/12/2026 bằng esptool và log khởi động của firmware có sẵn trên bo (`lvgl_native` 5.0.0, ESP-IDF v6.1.1).

| Mục | Giá trị |
|---|---|
| Bo | Guition **JC1060P470C_I_W_Y** (người dùng xác nhận 21/12/2026) |
| Chip | ESP32-P4 **revision v3.2**, 400 MHz, thạch anh 40 MHz, MAC `1c:64:65:00:2a:8e` |
| Flash | 16 MB, hãng Boya (mã 0x68, thiết bị 0x4018) |
| PSRAM | 32 MB AP hex (16 đường), 200 MHz |
| Màn | **JD9165** panel bản **V2**, MIPI-DSI 2 lane 750 Mbps, 1024×600, xung điểm ảnh 52 MHz, hsync 24/136/160, vsync 2/21/12. Bảng lệnh khởi tạo trong flash gốc (0x40c00c) khớp từng byte với model `JC1060P470-V2` của ESPHome. Reset GPIO 0, đèn nền GPIO 23. Nguồn D-PHY: LDO kênh 3, 2,5 V |
| Cảm ứng | **GT911** ở địa chỉ 0x5D, I2C SDA 7 / SCL 8, INT 21, RST 22 (lấy từ cấu hình ESPHome của cộng đồng). Chip báo sẵn tọa độ ngang 1024×600 |
| Wi-Fi | ESP32-C6 qua SDIO 4 bit 40 MHz: CLK 18, CMD 19, D0 14, D1 15, D2 16, D3 17, reset C6 ở GPIO 54 |
| Firmware C6 | esp_hosted **2.13.1** (chỉ Wi-Fi + BLE) |
| Cổng nạp | USB-Serial/JTAG của P4 (`/dev/ttyACM0`), tự reset được |

Bản sao toàn bộ flash gốc trước khi nạp: `~/esp/backup/jc1060p470c-vendor-full.bin` (sha256 bắt đầu `90e83c914c53`).
Nạp lại firmware gốc: `esptool.py --chip esp32p4 write_flash 0 <file>`.

Dự kiến (18/12/2026, chưa kiểm trên bo thật): bo dòng Guition JC-P4. Người dùng gửi ảnh bản 10.1" `JC8012P4A1C`
(800×1280 màn dọc, chip P4 **v3.2**, firmware mẫu ESP-Brookesia, có camera, loa). Bản 7" cùng dòng nhiều khả năng là
`JC1060P470C`: 1024×600 nằm ngang, màn JD9165, cảm ứng GT911. Có bo thì đối chiếu lại từng dòng.
