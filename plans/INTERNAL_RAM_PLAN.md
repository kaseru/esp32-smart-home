# Plan lấy lại RAM trong

## Mục tiêu

Panel có lại chỗ trống trong RAM trong (internal DRAM) bằng cách đưa những thứ không cần RAM trong sang PSRAM, để
thêm tính năng không bị tràn hay treo. Đo bằng `/api/status` (`heap_int`, `heap_int_min`, `heap_int_largest`) và lệnh
`heap` trên console UART0: sau 2 giờ chạy camera, **đáy RAM trong (`heap_int_min`) ≥ 40 KB**, camera giảm không quá
1 fps, không lần khởi động lại nào. Đã đạt ở giai đoạn 1 (đáy 65 KB).

Phần mở rộng (giai đoạn 3–7, chốt 18/12/2026): chuyển tiếp những thứ còn lại không cần RAM trong, chấp nhận camera chậm
hơn một chút. Đích ban đầu: `heap_int_min` ≥ 120 KB, camera ≥ 11 fps, CPU nhân 1 không chạm 95%. **Đổi 18/12: CPU
trước, RAM sau**: giai đoạn 6 và 7 làm giải mã chậm ~13% nên đã trả về (xem "Số đo"); đích còn `heap_int_min` ≥ 70 KB
và CPU không cao hơn bản v0.7.34.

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

**Cách kiểm tra**: không reboot; `heap_int_min` ≥ 70 KB; fps ≥ 11; `dec_us` quanh 37 ms; ghi số vào mục "Số đo".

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
- Mốc trước giai đoạn 3 (v0.7.34): `heap_int` 71,7 KB, min 70 KB, block lớn nhất 31,8 KB; 15,4 fps; CPU nhân 1 69%.
- Giai đoạn 3 (v0.7.35): `heap_int` 75,4 KB (+3,7), min 73,9. sys_evt để 3,5 KB thay vì 3 KB (dùng ~1,65 KB, cần giữ
  ≥ 1,5 KB trống). Trống: main 1.880 B, esp_timer 2.528 B, sys_evt 1.944 B. 14,6 fps.
- Giai đoạn 4 (v0.7.36): `heap_int` 80,6 KB (+5,2), min 78,7; task `mdns` ở PSRAM. `ping nvr-panel.local` được, HomeKit
  (4 controller) kết nối lại sau khởi động, `zgw.local` kết nối. 15,2 fps.
- Giai đoạn 5 (v0.7.37): `heap_int` 81–85 KB (+1–4; lệnh `heap`: RAM trong đã dùng 243,9 → 234,5 KB), min 81,7; task
  `console` ở PSRAM, trống 2.424 B. Phần lưu NVS chạy trên task main qua `on_main()`. Thử trên CH340: `cfg`, `hw`,
  `heap` in đúng; `cfg {"bl_level":35}` in `OK 1 keys`, panel khởi động lại, cấu hình giữ nguyên.
- Giai đoạn 6 (v0.7.38): `heap_int` 105,7 KB (+21), min 103,5, block lớn nhất 63,8 KB; 14,1 fps (như trước); CPU nhân 1
  79% (trước 74%).
- Giai đoạn 7 (v0.7.39): `heap_int` 159–161 KB (+55), min 156–159, block lớn nhất 119 KB. Lệnh `heap`: hai block
  15.616 B và các block 8.704 B của bộ giải mã đã rời RAM trong; RAM trong đã dùng 233 → 177 KB. Camera 13,2–13,6 fps
  (12,3–14,3), `frame_ms` 14,9. **CPU nhân 1 ~91% (89–92%), sát ngưỡng 95%**: nếu panel nóng và bộ điều nhiệt hạ xuống
  160 MHz thì fps sẽ giảm, cần để ý ở giai đoạn 8. Chụp ảnh kênh 1 và 4 (`/api/snapshot`) ra hình sạch, không vỡ.
  Cảnh báo "đã chặn kẹt bộ giải mã H.264" đã có từ trước (v0.7.38: 27 lần / 15 phút), không phải lỗi mới.
- Giai đoạn 7 chỉnh lại (v0.7.40): CPU nhân 1 91% là quá sát, nên không đưa hết sang PSRAM. Ghi kích thước các lần xin
  bộ nhớ của bộ giải mã (640x368) rồi thử từng cách chia (bảng trong `components/esp_h264/port/src/tinyh264_psram.c`).
  Hai block 15.375 B là phần tốn CPU nhất khi ở PSRAM (~10% nhân 1). Giữ chúng cùng các block ≤ 4 KB ở RAM trong, phần
  còn lại sang PSRAM: `heap_int` 123,8 KB, min 121,7, block lớn nhất 82 KB; 15,5 fps; CPU nhân 1 ~81% (72–90).
- **Đổi ưu tiên (18/12): CPU trước, RAM sau.** v0.7.41 thêm `dec_us` / `show_us` vào `/api/status` (thời gian giải
  mã một khung / đổi màu + vẽ + đẩy một khung lên màn hình), ổn định hơn nhiều so với % CPU (nhảy 50–90% theo hình).
  Luồng phụ của đầu thu là 640x360 @ 15 fps (bộ giải mã ra 640x368). Đo `dec_us`:
  | Bộ giải mã | ms/khung | `heap_int` |
  |---|---|---|
  | block ≤ 16 KB ở RAM trong, code ở IRAM (như v0.7.34) | 37,4 | ~85 KB |
  | block ≤ 4 KB + cặp 15.375 B ở RAM trong, code ở IRAM | 40,1 | ~102 KB |
  | như trên, code chạy từ flash (v0.7.40) | 42,3 | ~124 KB |
  Giai đoạn 6 và 7 làm giải mã chậm ~13%, nên trả về như bản cũ: `CONFIG_ESP_H264_DECODER_IRAM=y`, block ≤ 16 KB ở RAM
  trong. Bản chép `components/esp_h264` vẫn giữ: nó cố định chỗ đặt, để các block ~57 KB không bao giờ chiếm RAM trong
  (thư viện gốc sẽ lấy RAM trong nếu lúc mở bộ giải mã còn đủ chỗ, mà giai đoạn 3–5 đã làm RAM trống nhiều hơn).
- `show_us` 45,8 ms, trong đó đổi màu YUV → RGB565 mất 23 ms cho 240x240 điểm (vẽ lớp phủ 4,6 ms, đẩy SPI 15 ms). Thử:
  bảng tra trong flash 25 ms; bảng tra chép vào RAM trong 20 ms (+11 KB); tính trực tiếp, bỏ kiểm tra biên trong vòng
  lặp 17 ms (giữ cách này). CPU chạy đúng 240 MHz trong lúc đó (đếm chu kỳ); stack task `cam` ở RAM trong cũng không
  nhanh hơn.
- Kết quả v0.7.41: `dec_us` 37,4 ms, `show_us` 37,8 ms (trước 45,8), CPU nhân 1 72% (58–88; v0.7.39 91%, v0.7.40 81%,
  v0.7.34 69% nhưng lúc đó chưa có số đo theo khung), 14,9 fps; `heap_int` 85 KB, min 83,5 KB, block lớn nhất 44 KB.
  Mục tiêu `heap_int_min` ≥ 120 KB bỏ, đổi thành ≥ 70 KB (mức sau giai đoạn 1).
- Còn lại, cách giảm CPU nhiều nhất nằm ở đầu thu, không ở panel: luồng phụ đang 640x360 @ 15 fps trong khi panel chỉ
  vẽ 10 khung/giây (`view_fps`) lên màn 240x240. Cấu hình panel lưu 320x240 @ 10 fps nhưng chưa được ghi xuống đầu thu.
  Hạ xuống 10 fps: giải mã ít đi 1/3; hạ độ phân giải: giải mã giảm theo số điểm ảnh.
- Giai đoạn 8 (v0.7.41, 18/12 11:56–14:16, 2 giờ 20 phút): không khởi động lại, camera không đứt; `heap_int` 82 KB,
  `heap_int_min` 75,9 KB (lúc mở xem ảnh các kênh, bộ giải mã đóng / mở lại nhiều lần), block trống lớn nhất 33,8 KB
  (lúc đầu 44 KB); 15 fps, `dec_us` 37,0 ms, `show_us` 38,2 ms, 53 °C. Đạt.
- v0.7.42: bỏ dòng log "đã chặn kẹt bộ giải mã H.264" (~1,5 lần / phút, làm đầy flash log); phần chặn vẫn chạy, lớp dự
  phòng (kẹt quá 2 s) vẫn ghi log và không chạy lần nào trong lần thử 2 giờ.
