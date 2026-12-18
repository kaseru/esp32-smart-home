# Plan lấy lại RAM trong

## Mục tiêu

Panel có lại chỗ trống trong RAM trong (internal DRAM) bằng cách đưa những thứ không cần RAM trong sang PSRAM, để
thêm tính năng không bị tràn hay treo. Đo bằng `/api/status` (`heap_int`, `heap_int_min`, `heap_int_largest`) và lệnh
`heap` trên console UART0: sau 2 giờ chạy camera, **đáy RAM trong (`heap_int_min`) ≥ 40 KB**, camera giảm không quá
1 fps, không lần khởi động lại nào.

## Số đo gốc (v0.7.32, bo zc154, 17/12/2026)

- `heap_int` 22–25 KB, `heap_int_min` 14 KB, block trống lớn nhất 14–15 KB; camera 14–15 fps, `frame_ms` 15.
- Lệnh `heap`: tổng ~294 KB, trong đó:

| Khoản | Khoảng | Ghi chú |
|---|---|---|
| Cấp phát ≤ 1 KB | ~85 KB, ~1.500 block | Bị ép vào RAM trong vì ngưỡng `SPIRAM_MALLOC_ALWAYSINTERNAL=1024` (String, Vec, JSON của Rust) |
| Stack task ở RAM trong | ~70 KB | Web 8 KB, HAP 9 KB, main 8 KB, wifi 6,5 KB, esp_timer / sys_evt / mdns / console 4 KB… |
| Bộ giải mã H.264 | ~40–60 KB | Thư viện đóng (tinyh264) tự ưu tiên RAM trong, thiếu thì tự lấy PSRAM |
| Buffer Wi-Fi tĩnh (10 RX + 8 TX) | ~30 KB | Bắt buộc RAM trong (DMA) |
| Vùng dự trữ DMA (`SPIRAM_MALLOC_RESERVE_INTERNAL`) | 32 KB | Không mất, các cấp phát DMA dùng lại |
| Buffer DMA màn hình | 15 KB | 2 × 7,5 KB |

Ngoài heap, code bộ giải mã H.264 nằm trong IRAM (`ESP_H264_DECODER_IRAM=y`) tốn ~17,7 KB SRAM. Ghi chú trong
`sdkconfig.defaults` đã dặn tắt nó khi `heap_int_min` dưới ~30 KB.

## Ràng buộc chung

- Không ảnh hưởng panel đang chạy: mỗi giai đoạn một bản build riêng, có số version riêng, OTA rồi đo mới làm tiếp.
- Mỗi giai đoạn chỉ đổi một thứ, để biết thay đổi nào gây lỗi; gỡ được bằng cách bỏ đúng dòng đó.
- Task nào ghi flash / NVS (web, HAP, console, flog, touch, main) giữ stack ở RAM trong: ghi flash tắt cache, task
  có stack ở PSRAM lúc đó sẽ chết.
- Chỉ nạp qua OTA. Nếu panel reset liên tục không OTA được thì nạp qua cổng CH340: `esptool --before usb_reset`, ghi
  vào phân vùng app đang chạy, sau đó `--before no_reset --after hard_reset` để thoát chế độ nạp.
- Không bật heap task tracking của IDF (`CONFIG_HEAP_TASK_TRACKING`): trên IDF 5.5 nó làm panel panic liên tục (đã
  thử ở v0.7.32).
- Sửa xong mỗi dòng trong `sdkconfig.defaults` thì viết lại ghi chú của dòng đó (lý do, số đo trước / sau).

## Không làm

- Đổi vùng dự trữ DMA 32 KB, cache lệnh / dữ liệu, kích thước PSRAM.
- Can thiệp cách tinyh264 cấp phát (thư viện đóng), đổi bộ giải mã hay độ phân giải camera.
- Giảm stack HAP (đã đo đỉnh 6,7 KB / 9 KB ở v0.7.29) hay stack web server.
- Chuyển stack các task ghi flash / NVS sang PSRAM.
- Thêm trang hiển thị RAM mới trên web (đã có mục "Chẩn đoán" và lệnh `heap`).

## Các giai đoạn

### Giai đoạn 1 — Cấp phát nhỏ sang PSRAM

**Trạng thái**: đã làm ở v0.7.33 (chưa đo trên thiết bị). Đã soát `src/`: bộ đệm DMA màn hình và lệnh SPI xin
`MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL` riêng, cảm ứng XPT2046 bitbang, pin dùng ADC oneshot (không DMA), camera /
RTSP chỉ dùng socket; không có bộ đệm `Vec` / `String` nào đi DMA hay vào hàm ngắt.

**Việc làm**
- Hạ ngưỡng `CONFIG_SPIRAM_MALLOC_ALWAYSINTERNAL` từ 1024 xuống 16 (mặc định của IDF): mọi `malloc` thường trên
  16 byte đi PSRAM; thư viện nào cần RAM trong đã tự xin bằng cờ riêng (DMA màn hình, Wi-Fi, FreeRTOS, mbedTLS).
- Trước khi đổi, soát lại trong `src/` không có chỗ nào đưa bộ đệm cấp phát thường (Vec, String) cho DMA hay cho hàm
  ngắt. Đã xem: màn hình dùng bộ đệm DMA riêng, cảm ứng XPT2046 bitbang GPIO; còn lại soát `src/cam.rs`, `src/rtsp.rs`,
  `src/battery.rs` (ADC).
- Sửa hai ghi chú cũ nhắc ngưỡng này (`src/cam.rs` bộ đệm nhận, `src/lcd.rs` framebuffer) cho đúng ngưỡng mới.

**Cách kiểm tra** (OTA, đợi 5 phút)
- Lệnh `heap`: dòng `<=64` và `<=256` giảm mạnh; `heap_int` tăng ít nhất 40 KB so với số gốc.
- Camera 14–15 fps, `frame_ms` không tăng quá 2 ms, CPU nhân 1 không tăng quá 5 điểm.
- Web mở được, đổi cấu hình lưu được, HomeKit điều khiển được Ổ cắm, Telegram gửi được tin thử, OTA lần nữa vẫn xong.

### 👤 Người làm — Giai đoạn 2: chạy thử 2 giờ

**Việc làm**: để panel xem camera 2 giờ như bình thường, bấm thử vài lần trên Apple Home và web.

**Cách kiểm tra**: `/api/log` không có dòng khởi động vì panic / watchdog; ghi `heap_int_min` và fps vào mục "Số đo"
cuối plan. Nếu `heap_int_min` ≥ 40 KB thì dừng ở đây, bỏ qua giai đoạn 3–4.

### Giai đoạn 3 — Thu nhỏ stack còn dư nhiều (chỉ làm nếu giai đoạn 2 chưa đạt)

**Việc làm**: giảm stack của các task hệ thống còn trống nhiều theo số đo (giữ lại ít nhất 1,5 KB trống mỗi task):
- task main 8 KB → 6 KB (đang trống 4,2 KB);
- esp_timer 4 KB → 3 KB (đang trống 3,5 KB);
- sys_evt 4 KB → 3 KB (đang trống 2,4 KB).

**Cách kiểm tra**: lệnh `heap` hoặc mục "Chẩn đoán" sau 30 phút: ba task này còn ≥ 1,5 KB trống; `heap_int` tăng
khoảng 5 KB; không reboot.

### Giai đoạn 4 — Code H.264 về flash (chỉ làm nếu giai đoạn 3 vẫn chưa đạt)

**Việc làm**: đặt `CONFIG_ESP_H264_DECODER_IRAM=n` như ghi chú trong `sdkconfig.defaults` đã dặn: trả ~17 KB SRAM cho
heap, đổi lại bộ giải mã chạy từ cache flash.

**Cách kiểm tra**: `heap_int` tăng khoảng 15 KB; camera giảm không quá 1 fps và CPU nhân 1 không tăng quá 10 điểm
(cùng kênh, cùng độ sáng). Giảm hơn mức đó thì bỏ giai đoạn này, trả lại `y`.

## Rủi ro / câu hỏi còn mở

- Cấp phát nhỏ ở PSRAM chậm hơn RAM trong; phần nóng nhất (giải mã, đổi màu) không dùng `malloc` nhỏ nên dự kiến không
  đổi fps, nhưng phải đo ở giai đoạn 1.
- Thư viện C nào đó dùng `malloc` thường cho bộ đệm DMA thì sẽ lỗi ngay khi chạy (màn hình đen, mất Wi-Fi, lỗi SPI);
  gặp thì trả ngưỡng về 1024 và tìm thư viện đó trước khi thử lại.
- Giảm buffer RX tĩnh Wi-Fi (10 → 6, ~6,5 KB) để ngoài plan; chỉ xét nếu cả 4 giai đoạn vẫn chưa đạt.

## Số đo

(điền sau mỗi giai đoạn)

- Giai đoạn 1 (v0.7.33, OTA 18/12 08:00; v0.7.34 cùng cấu hình), 5 phút sau khởi động: `heap_int` 68–70 KB (gốc
  22–25), `heap_int_min` 65 KB (gốc 14), block trống lớn nhất 31,7 KB (gốc 15); camera 12–17 fps, `frame_ms` 14–15,
  CPU nhân 1 52–80% (như cũ). Lệnh `heap`: block ≤ 1 KB còn ~40 KB / ~1.040 block (gốc ~85 KB / ~1.500). Web, HomeKit
  (4 accessory, 4 controller) chạy bình thường. Đã đạt mục tiêu ≥ 40 KB; còn chờ chạy 2 giờ (giai đoạn 2).
- v0.7.33 panic một lần, nhưng do lệnh `heap` chứ không do giai đoạn 1: sort ổn định của Rust (driftsort) đặt mảng tạm
  4 KB trên stack khi sắp xếp quá 20 phần tử, tràn stack 4 KB của task console. v0.7.34 đổi mọi chỗ sort trong `src/`
  sang sort không ổn định (sắp tại chỗ); stack trống của sysmon tăng từ ~2 KB lên 5,1 KB nhờ vậy.
