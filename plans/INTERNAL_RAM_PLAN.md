# Plan lấy lại RAM trong

## Mục tiêu

Panel có lại chỗ trống trong RAM trong (internal DRAM) bằng cách đưa những thứ không cần RAM trong sang PSRAM, để
thêm tính năng không bị tràn hay treo. Đo bằng `/api/status` (`heap_int`, `heap_int_min`, `heap_int_largest`) và lệnh
`heap` trên console UART0: sau 2 giờ chạy camera, **đáy RAM trong (`heap_int_min`) ≥ 40 KB**, camera giảm không quá
1 fps, không lần khởi động lại nào. Đã đạt ở giai đoạn 1 (đáy 65 KB).

Phần mở rộng (giai đoạn 3–7, chốt 18/12/2026): chuyển tiếp những thứ còn lại không cần RAM trong, chấp nhận camera chậm
hơn một chút. Đích: **`heap_int_min` ≥ 120 KB**, camera **≥ 11 fps** ở cùng kênh / cùng độ sáng (gốc 14–15 fps), CPU
nhân 1 không chạm 95%.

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
- Task nào ghi flash / NVS (web, HAP, flog, touch, main) giữ stack ở RAM trong: ghi flash tắt cache, task có stack ở
  PSRAM lúc đó sẽ chết. Console chỉ được chuyển sang PSRAM sau khi việc ghi NVS của nó đã giao cho task khác
  (giai đoạn 5).
- Chỉ nạp qua OTA. Nếu panel reset liên tục không OTA được thì nạp qua cổng CH340: `esptool --before usb_reset`, ghi
  vào phân vùng app đang chạy, sau đó `--before no_reset --after hard_reset` để thoát chế độ nạp.
- Không bật heap task tracking của IDF (`CONFIG_HEAP_TASK_TRACKING`): trên IDF 5.5 nó làm panel panic liên tục (đã
  thử ở v0.7.32).
- Sửa xong mỗi dòng trong `sdkconfig.defaults` thì viết lại ghi chú của dòng đó (lý do, số đo trước / sau).

## Không làm

- Đổi vùng dự trữ DMA 32 KB, cache lệnh / dữ liệu, kích thước PSRAM.
- Đổi bộ giải mã H.264 hay độ phân giải camera; sửa code bên trong tinyh264 (chỉ đổi chỗ nó xin bộ nhớ, giai đoạn 7).
- Thu nhỏ bộ đệm DMA màn hình (dải 16 dòng → 8 dòng) và giảm buffer RX tĩnh Wi-Fi (10 → 6): đã cân nhắc, bỏ.
- Đưa bộ đệm DMA màn hình sang PSRAM: driver SPI của IDF 5.5 tự chép sang bộ đệm tạm trong RAM trong mỗi lần gửi,
  không lợi gì.
- Giảm stack HAP (đã đo đỉnh 6,7 KB / 9 KB ở v0.7.29) hay stack web server.
- Chuyển stack các task ghi flash / NVS sang PSRAM.
- Thêm trang hiển thị RAM mới trên web (đã có mục "Chẩn đoán" và lệnh `heap`).

## Các giai đoạn

### Giai đoạn 1 — Cấp phát nhỏ sang PSRAM

**Trạng thái**: xong ở v0.7.33, đã đo (xem "Số đo"). Đã soát `src/`: bộ đệm DMA màn hình và lệnh SPI xin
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
cuối plan. Lấy số này làm gốc cho các giai đoạn sau.

### Giai đoạn 3 — Thu nhỏ stack hệ thống còn dư nhiều (~5 KB)

**Việc làm**: giảm stack của ba task còn trống nhiều theo số đo (giữ lại ít nhất 1,5 KB trống mỗi task):
- task main 8 KB → 6 KB (đang trống 4,2 KB);
- esp_timer 4 KB → 3 KB (đang trống 3,5 KB);
- sys_evt 4 KB → 3 KB (đang trống 2,4 KB).

**Cách kiểm tra**: lệnh `heap` hoặc mục "Chẩn đoán" sau 30 phút, có lưu cấu hình một lần trên web và OTA một lần: ba
task này còn ≥ 1,5 KB trống; `heap_int` tăng khoảng 5 KB; không reboot.

### Giai đoạn 4 — mDNS sang PSRAM (~5–6 KB)

**Việc làm**: trong `sdkconfig.defaults`, cho component mDNS tạo task của nó với stack ở PSRAM và cấp phát bộ nhớ của
nó ở PSRAM (hai lựa chọn có sẵn của component, hiện đang để RAM trong). mDNS không ghi flash nên không vướng ràng buộc
stack.

**Cách kiểm tra**: lệnh `heap`: task `mdns` không còn trong danh sách stack RAM trong; `heap_int` tăng khoảng 5 KB; mở
`http://nvr-panel.local` từ máy tính và điện thoại được; Apple Home vẫn thấy panel (HomeKit tìm bridge qua mDNS) sau khi
khởi động lại panel; gateway Zigbee `zgw.local` vẫn kết nối.

### Giai đoạn 5 — Console sang PSRAM (~4 KB)

**Việc làm**
- Lệnh `cfg {...}` và `hw {...}` trên console hiện tự ghi NVS. Đổi thành: console kiểm tra JSON, gửi phần lưu cho task
  main (stack ở RAM trong) làm, chờ kết quả rồi in `OK` / `ERR` như cũ.
- Sau đó tạo task console với stack ở PSRAM; sửa ghi chú cạnh chỗ tạo task (hiện ghi "writes NVS -> internal RAM").

**Cách kiểm tra**: qua cổng CH340 gõ `cfg` (in cấu hình), `cfg {"<khoá bất kỳ>": <giá trị đang có>}` (in `OK`, panel
khởi động lại, cấu hình không đổi), `hw` (in phần cứng), `heap` (chạy bình thường); task `console` hiện ở PSRAM;
`heap_int` tăng khoảng 4 KB.

### Giai đoạn 6 — Code H.264 về flash (~17 KB)

**Việc làm**: đặt `CONFIG_ESP_H264_DECODER_IRAM=n` như ghi chú trong `sdkconfig.defaults` đã dặn: trả ~17,7 KB SRAM
cho heap, đổi lại bộ giải mã chạy từ cache flash. Viết lại ghi chú của dòng đó với số đo trước / sau.

**Cách kiểm tra**: `heap_int` tăng khoảng 15 KB; so fps và CPU nhân 1 với số của giai đoạn 5 (cùng kênh, cùng độ sáng,
đo 5 phút). Camera vẫn ≥ 11 fps và CPU nhân 1 không chạm 95%; nếu không thì trả lại `y` và ghi số đo vào plan.

### Giai đoạn 7 — Bộ đệm làm việc của tinyh264 sang PSRAM (~50–60 KB)

**Việc làm**
- tinyh264 (thư viện đóng trong component `espressif/esp_h264`) xin bộ đệm bằng hai hàm "ưu tiên RAM trong, thiếu thì
  PSRAM" của IDF. Wi-Fi, lwIP, mbedTLS cũng dùng hai hàm này nên không chặn chung được.
- Chép component `esp_h264` vào `components/` (như đã làm với HomeKit, ghi phiên bản gốc và chỗ đã sửa trong README
  của nó), đổi tên hai lời gọi đó trong file thư viện tinyh264 (đổi tên ký hiệu của file `.a`, không sửa mã máy) sang
  hai hàm của mình: xin PSRAM trước, thiếu mới lấy RAM trong.
- Ghi số block > 4 KB trong lệnh `heap` trước và sau, để biết chắc phần nào của bộ giải mã đã rời RAM trong.

**Cách kiểm tra**: lệnh `heap`: hai block ~15,6 KB và các block của bộ giải mã biến mất khỏi RAM trong; `heap_int` tăng
40 KB trở lên; camera ≥ 11 fps, CPU nhân 1 không chạm 95%, không vỡ hình khi đổi kênh và khi chụp ảnh các kênh khác
(snapshot dùng lại bộ giải mã). Không đạt thì trả về component gốc và ghi số đo vào plan.

### 👤 Người làm — Giai đoạn 8: chạy thử 2 giờ bản cuối

**Việc làm**: như giai đoạn 2, với bản sau giai đoạn 7 (hoặc bản cuối còn giữ).

**Cách kiểm tra**: không reboot; `heap_int_min` ≥ 120 KB; fps ≥ 11; ghi số vào mục "Số đo".

## Rủi ro / câu hỏi còn mở

- Cấp phát nhỏ ở PSRAM chậm hơn RAM trong; phần nóng nhất (giải mã, đổi màu) không dùng `malloc` nhỏ nên dự kiến không
  đổi fps, nhưng phải đo ở giai đoạn 1.
- Thư viện C nào đó dùng `malloc` thường cho bộ đệm DMA thì sẽ lỗi ngay khi chạy (màn hình đen, mất Wi-Fi, lỗi SPI);
  gặp thì trả ngưỡng về 1024 và tìm thư viện đó trước khi thử lại.
- Giai đoạn 6 và 7 cùng làm chậm bộ giải mã; chưa biết mỗi bước mất bao nhiêu fps. Làm 6 trước vì rẻ và gỡ dễ; nếu 6
  đã kéo fps xuống sát 11 thì cân nhắc trả 6 lại trước khi làm 7 (7 lấy lại nhiều RAM hơn).
- Tên hai hàm cấp phát mà tinyh264 gọi có thể đổi khi nâng phiên bản `esp_h264`: bản chép trong `components/` phải ghi
  rõ phiên bản và cách sửa để làm lại được.

## Số đo

(điền sau mỗi giai đoạn)

- Giai đoạn 1 (v0.7.33, OTA 18/12 08:00; v0.7.34 cùng cấu hình), 5 phút sau khởi động: `heap_int` 68–70 KB (gốc
  22–25), `heap_int_min` 65 KB (gốc 14), block trống lớn nhất 31,7 KB (gốc 15); camera 12–17 fps, `frame_ms` 14–15,
  CPU nhân 1 52–80% (như cũ). Lệnh `heap`: block ≤ 1 KB còn ~40 KB / ~1.040 block (gốc ~85 KB / ~1.500). Web, HomeKit
  (4 accessory, 4 controller) chạy bình thường. Đã đạt mục tiêu ≥ 40 KB; còn chờ chạy 2 giờ (giai đoạn 2).
- v0.7.33 panic một lần, nhưng do lệnh `heap` chứ không do giai đoạn 1: sort ổn định của Rust (driftsort) đặt mảng tạm
  4 KB trên stack khi sắp xếp quá 20 phần tử, tràn stack 4 KB của task console. v0.7.34 đổi mọi chỗ sort trong `src/`
  sang sort không ổn định (sắp tại chỗ); stack trống của sysmon tăng từ ~2 KB lên 5,1 KB nhờ vậy.
