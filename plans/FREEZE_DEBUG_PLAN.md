# Plan tìm và sửa lỗi màn hình đứng hình

## Mục tiêu

Màn hình thiết bị (ST7789) thỉnh thoảng đứng nguyên một khung hình trong khi web vẫn vào được. Cần tìm đúng chỗ treo
rồi sửa tận gốc. Kết quả đo được: thiết bị chạy liên tục 24 giờ, có xem camera, mà màn hình không đứng lần nào, và
web không hiện cảnh báo "Thiết bị đang kẹt".

## Hiện trạng (đến v0.7.7)

- Bằng chứng từ lần treo trước, lúc còn chạy firmware cũ: trong bảng tác vụ ở trang Chẩn đoán, tác vụ `cam` và
  `h264FilterTask` dùng 0% CPU, vòng lặp chính dùng 0,2%, còn httpd, wifi và tuya vẫn chạy. RAM thấp nhất từng xuống
  31 KB. Như vậy tác vụ cam đang bị chặn chứ không phải chạy vòng vô hạn. Vòng lặp chính vẫn sống nhưng tưởng camera
  còn đang phát nên không vẽ lại, và màn hình giữ nguyên khung cuối.
- Giả thuyết chính: tác vụ cam kẹt trong driver SPI của esp_lcd, tức là chờ DMA truyền xong mà không bao giờ xong,
  trong lúc đang giữ khoá màn hình.
- Các bản v0.7.3 đến v0.7.7 đã thêm những thứ sau, **chưa được biên dịch lần nào** vì máy viết code không có toolchain:
  - Chờ DMA màn hình có giới hạn thời gian.
  - Tự kết nối lại khi đầu thu ngừng gửi hình.
  - Theo dõi ai đang giữ màn hình và đang ở bước nào.
  - Mỗi giây kiểm tra xem có gì bị kẹt không (chạy trên tác vụ sysmon).
  - Lưu nhật ký 120 dòng gần nhất trong RAM.
  - Thêm `/api/screen` để chụp màn hình qua web.
- Cách lấy bằng chứng qua LAN, không cần cắm cáp. Thiết bị ở `192.168.1.4`, các API đều nhận Basic auth:
  - `GET /api/status`:
    - trường `stuck` cho biết cái gì đang kẹt, ở bước nào, đã bao lâu;
    - trường `last_reset` cho biết lý do khởi động lại lần trước.
  - `GET /api/diag`:
    - trường `log` là nhật ký thiết bị;
    - trường `tasks` là danh sách tác vụ và % CPU.
  - `GET /api/screen`: ảnh BMP của framebuffer. Trả 503 nếu màn hình đang bị khoá.

## Ràng buộc chung

- **Không tự khởi động lại thiết bị** để chữa treo, dù bằng watchdog, esp_restart hay reset panel theo kiểu reboot.
  Người dùng đã từ chối cách này. Firmware chỉ được báo lỗi. Riêng việc khởi tạo lại panel LCD hoặc bus SPI mà không
  reboot cả máy thì được phép.
- Không cắm USB/serial. Mọi bằng chứng đều lấy qua web hoặc curl.
- Không ghi mật khẩu admin vào file, plan hay commit. Trong lệnh thì dùng `<mật khẩu admin>`.
- Mỗi thay đổi firmware phải tăng version trong `Cargo.toml` và `Cargo.lock`, sau đó commit và push lên `main`.
- Sửa ít nhất có thể, chỉ đụng tới chỗ đã có bằng chứng.

## Không làm

- Không làm tính năng "Xem trực tiếp" trên web. Người dùng chưa chốt việc này.
- Không viết lại luồng video, bộ giải mã H.264 hay RTSP nếu bằng chứng không chỉ vào đó.
- Không đổi giao diện web, chỉ được sửa chữ thông báo lỗi khi cần.
- Không tăng thêm socket lwIP hoặc bộ nhớ nếu không có bằng chứng thiếu.

## Các giai đoạn

### 1. Biên dịch được v0.7.7

**Việc làm.** Chạy `bash tools/build.sh` ở gốc repo. Lần đầu script sẽ tự gọi `tools/setup.sh`. Nếu lỗi biên dịch
thì sửa trong các file đã đổi từ commit 6d741cc đến 55ac6a5: `src/lcd.rs`, `src/cam.rs`, `src/rtsp.rs`,
`src/main.rs`, `src/weblog.rs`, `src/web.rs`, `src/sysmon.rs`. Chỉ sửa cho hết lỗi, không đổi hành vi. Riêng phần
logger tự viết trong `src/weblog.rs`: nếu log của ESP-IDF (C) mất hoặc trùng dòng thì cứ giữ nguyên, ghi chú lại để
xử lý sau, vì không phải lỗi chặn.

**Cách kiểm tra.** Lệnh build kết thúc không có lỗi và có file `build/nvr-panel.bin`.

### 2. Nạp v0.7.7 lên thiết bị

**Việc làm.** Chạy `OTA_AUTH='<mật khẩu admin>' tools/ota.sh 192.168.1.4`. Script tự pull, build rồi đẩy lên thiết
bị. Nếu chưa có mật khẩu thì hỏi người dùng.

**Cách kiểm tra.**
- Đầu trang web hiện v0.7.7.
- `curl -su admin:'<mật khẩu admin>' http://192.168.1.4/api/status` trả JSON có trường `stuck` (rỗng) và
  `last_reset`.
- `curl -su admin:'<mật khẩu admin>' http://192.168.1.4/api/diag` có trường `log` chứa vài dòng.
- `/api/screen` trả về một ảnh xem được, giống những gì đang hiện trên kính.

### 3. 👤 Người làm: chờ lỗi xảy ra và báo cho agent

**Việc làm.**
- Để thiết bị chạy bình thường và xem camera như mọi ngày.
- Khi thấy màn hình thật đứng hình thì báo agent ngay, và **không** tắt nguồn hay bấm khởi động lại.
- Ghi lại vài thông tin: có bấm nút được không, đèn nền còn sáng không, và hình đứng là hình camera hay màn hình
  trạng thái.

**Cách kiểm tra.** Agent nhận được thông báo trong lúc thiết bị vẫn đang treo.

### 4. Thu bằng chứng lúc đang treo

**Việc làm.**
1. Lưu kết quả `/api/status` và `/api/diag` vào hai file JSON.
2. Gọi `/api/screen` hai lần, cách nhau 5 giây, và lưu cả hai ảnh.
3. Gọi lại `/api/status` sau 30 giây để xem trạng thái kẹt còn hay đã tự hết.
4. Trong `tasks`, ghi lại % CPU của các tác vụ: `cam`, `main`, `h264FilterTask`, `sysmon`, `httpd`.
5. Trong `log`, ghi lại các dòng có các chữ sau:
   - `stuck:`
   - `sem_take` hoặc `timeout` (chờ DMA màn hình quá hạn)
   - `stall` / `ngừng gửi hình`
   - `reconnect`
   - `esp_lcd`

   Ghi thêm khoảng 20 dòng ngay trước dòng `stuck:` đầu tiên.
6. Hỏi người dùng hình trên kính có giống ảnh chụp không.

**Cách kiểm tra.** Có đủ 2 file JSON và 2 ảnh, kèm một đoạn tóm tắt bốn ý: cái gì kẹt, ở bước nào, bao lâu, và
ảnh chụp có đổi giữa hai lần không. Cả hai ảnh đều là 503 cũng là một kết quả, vì nó cho biết màn hình đang bị giữ.

### 5. Đọc bằng chứng và chọn hướng sửa

**Việc làm.** Đối chiếu kết quả của giai đoạn 4 với bảng dưới đây và chọn **một** hướng. Ghi lựa chọn và lý do
vào mục "Kết quả" ở cuối plan này.

1. **`stuck` báo "Màn hình bị giữ … đang gửi lệnh SPI" hoặc "đang chờ SPI truyền xong".**
   - Kết luận: driver esp_lcd/SPI kẹt.
   - Thử lần lượt, mỗi lần một thay đổi và chạy ít nhất 12 giờ:
     - (a) Trong thẻ "Tối ưu nhiệt độ" trên web, đặt "Xung CPU" = 240 MHz thay cho "Tự động" và tắt "Tự động giảm
       nhiệt". Nếu hết treo thì lỗi do đổi xung CPU (DFS) giữa lúc SPI đang truyền. Cách sửa trong firmware là giữ
       khoá PM trong lúc gửi một khung, ở `src/lcd.rs`.
     - (b) Giảm tốc SPI của LCD từ 80 xuống 40 MHz, ở `src/lcd.rs` dòng khoảng 205.
     - (c) Khi chờ quá hạn, khởi tạo lại panel và bus SPI rồi vẽ tiếp. Không reboot.
2. **`stuck` báo "đang vẽ (chưa gửi ra màn hình)".**
   - Kết luận: kẹt khoá ở lớp vẽ đè (overlay), tức là một trong các khoá widgets, tuya, battery, sysmon hoặc toast
     bị giữ chéo với khoá màn hình.
   - Hướng sửa: tìm cặp khoá lấy ngược thứ tự trong `src/ui.rs` và `src/cam.rs`, rồi sửa thứ tự lấy khoá hoặc chép
     dữ liệu ra trước khi vẽ.
3. **`stuck` báo "đổi hướng xoay màn hình".** Kẹt lúc đổi hướng. Xem `src/lcd.rs` ở phần xoay.
4. **Chỉ có "Camera báo đang xem nhưng … không ra hình", không có tác vụ nào giữ màn hình.**
   - Kết luận: kẹt ở mạng hoặc bộ giải mã. Bản v0.7.3 lẽ ra đã phải tự kết nối lại sau 20 giây.
   - Hướng sửa: tìm lời gọi đọc/ghi socket hoặc bộ giải mã đang chặn mà không có timeout, trong `src/cam.rs`,
     `src/rtsp.rs` và `src/http.rs`.
5. **Chỉ có "Vòng lặp chính … đứng".** Xem vòng lặp chính đang chờ khoá nào, trong `src/main.rs` và `src/ui.rs`.
6. **Không có gì trong `stuck`, ảnh `/api/screen` vẫn đổi giữa hai lần chụp, nhưng kính đứng hình.**
   - Kết luận: phần mềm vẫn vẽ bình thường, còn panel thì không nhận. Đó là lỗi chip màn hình, dây nối hoặc nhiễu
     nguồn.
   - Hướng sửa: định kỳ gửi lại lệnh khởi tạo panel (sleep-out, display-on, hướng quét), ở `src/lcd.rs`.
7. **Không có gì trong `stuck` và ảnh chụp cũng đứng.** Vòng lặp chính tưởng camera đang phát nên không vẽ. Đối
   chiếu trạng thái camera trong `/api/status` với số giây kể từ khung hình cuối.

**Cách kiểm tra.** Mục "Kết quả" ghi đúng một dòng của bảng, kèm trích dẫn bằng chứng là dòng log hoặc giá trị
`stuck`.

### 6. Sửa, nạp và theo dõi

**Việc làm.**
- Làm thay đổi đã chọn ở giai đoạn 5, tăng version, build, rồi nạp bằng `tools/ota.sh`.
- Commit và push lên `main`. Commit message ghi rõ bằng chứng dẫn đến cách sửa.
- Nếu là thử cài đặt (dòng 1a) thì không cần sửa code, chỉ ghi lại cài đặt đã đổi.

**Cách kiểm tra.**
- Sau 24 giờ có xem camera:
  - `/api/status` có `stuck` rỗng;
  - `last_reset` rỗng;
  - `log` không có dòng `stuck:`;
  - người dùng xác nhận màn hình không đứng lần nào.
- Nếu vẫn treo thì quay lại giai đoạn 4 với bằng chứng mới và thử hướng tiếp theo trong cùng dòng của bảng.

## Rủi ro / câu hỏi còn mở

- Nhật ký chỉ giữ 120 dòng. Nếu treo lâu mới phát hiện, log có thể đã bị đẩy mất, nhưng dòng `stuck:` chỉ ghi một
  lần. Khi đó dựa vào trường `stuck` trong `/api/status`, vì trường này vẫn còn.
- Nếu tác vụ httpd cũng bị kẹt vì chờ khoá màn hình thì web sẽ không trả lời. Hiện tại `/api/screen` có giới hạn
  thời gian 1 giây nên lẽ ra không bị.
- Tác vụ sysmon có vẽ gì lên màn hình không? Nếu có thì nó cũng có thể kẹt và không báo được gì. Kiểm tra lại khi
  đọc `src/sysmon.rs`.

## Kết quả

### Lần treo 1 (2026-12-09, v0.7.7)

- Giai đoạn 1–2: build v0.7.7 không lỗi; thiết bị đã chạy sẵn v0.7.7 (`last_reset` rỗng).
- Giai đoạn 4, lúc uptime 4258 s:
  - `stuck` = `Màn hình bị giữ 4067 s bởi tác vụ "cam", đang gửi lệnh SPI (esp_lcd_panel_draw_bitmap); Camera
    báo đang xem nhưng 4067 s không ra hình`. Sau 30 s vẫn y nguyên, tức treo từ giây ~190 sau khi khởi động.
  - `tasks`: `cam` 0 %, `h264FilterTask` 0 %, `main` 0,2 %, `sysmon` 0,1 %, `httpd` 0 %. Tác vụ cam bị chặn chứ
    không chạy vòng vô hạn.
  - `/api/screen` trả 503 cả hai lần chụp, nghĩa là màn hình đang bị giữ.
  - `log`: cả 120 dòng đều là `tuya: rx cmd 10`, mỗi 5 giây có 2 dòng, nên các dòng `lcd:` / `stuck:` đã bị đẩy
    mất.
  - Lúc treo: CPU "Tự động" (80–240 MHz), mức nhiệt 0, nhiệt độ 61 °C và đang giảm.
- **Dòng đã chọn: 1** (driver esp_lcd/SPI kẹt).
  - Trong IDF 5.5, `esp_lcd_panel_io_spi.c:330`, hàm `tx_color` chờ các lần truyền màu còn dở bằng
    `spi_device_get_trans_result(..., portMAX_DELAY)`.
  - Một lần truyền DMA không bao giờ xong, nên lệnh `draw_bitmap` tiếp theo chờ mãi. Giới hạn 500 ms ở
    `src/lcd.rs` không cứu được vì chỗ chờ nằm trong driver.
- Đã thử đặt 1a (`cpu_mhz=240`, `heat_auto=0`) nhưng trả lại "Tự động" ngay. Người dùng không muốn bỏ giảm
  xung. Ngoài ra driver SPI vốn đã giữ khoá APB trong lúc truyền, nên khả năng lỗi do đổi xung CPU là thấp.
- Nghi phạm mới:
  - Commit 741d1c5 (2026-12-08) bật `CONFIG_HEAP_PLACE_FUNCTION_INTO_FLASH=y`.
  - Theo Kconfig của `esp_driver_spi`, tuỳ chọn này làm `SPI_MASTER_ISR_IN_IRAM` bị tắt. Ngắt báo "SPI truyền
    xong" và phần khoá bus vì thế không còn nằm trong IRAM.
- **Đã sửa ở v0.7.8**, gộp hướng (c) với việc bỏ hẳn chỗ chờ vô hạn:
  - `src/lcd.rs` không dùng esp_lcd nữa. Panel được điều khiển bằng `spi_device` giữ bus vĩnh viễn và chỉ dùng
    giao dịch polling, nên không cần ngắt, không cần hàng đợi.
  - Mỗi lần chờ tối đa 50 ms. Nếu bus thật sự kẹt thì bỏ qua khung đó, nhả khoá màn hình và báo lỗi trong
    `stuck`, ghi rõ "Bus SPI màn hình không truyền xong".
  - Log `tuya: rx cmd 10` hạ xuống mức debug để giữ được bằng chứng lâu hơn.
- Ghi nhận thêm:
  - Khi màn hình bị giữ, `/api/reboot`, OTA và lưu config đều không khởi động lại được. Lý do: vòng lặp chính gọi
    `ui::splash` trước `esp_restart` (`src/main.rs:216`), mà `ui::splash` cần khoá màn hình.
  - Log tuya quá nhiều, đẩy mất bằng chứng chỉ sau khoảng 5 phút.

### Lần treo 2 (2026-12-09 23:17, v0.7.13)

- Log flash: `E (6661396) stuck: Camera báo đang xem nhưng 60 s không ra hình`. Không có dòng lỗi RTSP hay
  `reconnect` nào, và không có tác vụ nào giữ màn hình (ảnh `/api/screen` vẫn đổi).
- `tasks`: `cam` 0 %, `h264FilterTask` 0 %. Cơ chế tự kết nối lại sau 20 s không chạy, vì tác vụ cam bị chặn
  luôn chứ không còn quay vòng.
- Nghi phạm: bộ giải mã esp_h264 kẹt trong lúc đồng bộ với `h264FilterTask` (`CONFIG_ESP_H264_DUAL_TASK`). Lần
  treo 1 cũng có đúng dấu hiệu hai tác vụ này cùng 0 %. Chưa chứng minh được.
- v0.7.14 thêm `cam::step_info()`, ghi tác vụ cam đang ở bước nào. Lần treo sau, dòng `stuck` sẽ có "tác vụ cam
  đang: …", nhờ đó biết chắc treo ở bước giải mã hay ở bước khác.
- Chưa tắt dual-task: cam đang dùng 83 % một nhân và filter 31 % nhân kia, gộp lại một nhân thì khả năng cao
  không giải mã kịp 15 hình/giây.
- Ghi nhận thêm: `sysmon` chỉ còn 280 B stack trống, nên tăng từ 6 lên 8 KB.

### Lần treo 3 (2026-12-10 09:04, v0.7.15)

- Log flash: `stuck: … (tác vụ cam đang: giải mã H.264 (esp_h264_dec_process), đã 60 s)`, lúc uptime khoảng
  2711 s. Đồng hồ trên hình đứng theo. `cam` và `h264FilterTask` cùng 0 %. Không có lỗi RTSP, không có ai lấy
  ảnh kênh khác.
- Đã xác nhận nguyên nhân nằm trong `libtinyh264.a` (esp_h264 1.5.1, `h264bsd_slice_data.c`), đọc bằng
  objdump:
  - `h264bsdDecodeSliceDataMultiTask` mở đầu bằng `xTaskGenericNotify(filter, 0, -1, eSetValueWithoutOverwrite)`.
    Nếu thất bại thì chỉ in `Fail to sync decoder` (ESP_LOGE, chỉ ra UART) rồi vẫn chạy tiếp.
  - Ở hàng macroblock đầu tiên, hàm đó chờ `xEventGroupWaitBits(bit 2, portMAX_DELAY)`. Bit 2 chỉ được
    `filterThread` bật khi nhận được -1.
  - Việc gửi -1 thất bại khi filter còn một thông báo cũ chưa đọc. Thông báo cũ này sót lại khi một ảnh trước
    thoát giữa chừng vì lỗi macroblock mà không chờ filter. Filter có ưu tiên 4 ở nhân 0 nên dễ đọc chậm.
    Kết quả là cả hai tác vụ cùng chờ mãi.
- Sửa ở v0.7.16, không khởi động lại gì:
  - `cam::unstick_decoder()` được sysmon gọi mỗi giây. Nếu tác vụ cam ở trong `esp_h264_dec_process` quá 2 s
    thì gửi lại -1 cho `h264FilterTask` bằng `eSetValueWithOverwrite`, nhiều nhất 2 s một lần.
  - Mỗi lần gửi đều ghi log `bộ giải mã H.264 kẹt … ms, gửi lại tín hiệu cho h264FilterTask (lần n)`.
  - Bước của tác vụ cam được đặt lại ngay sau khi `esp_h264_dec_process` trả về, nên không bao giờ gửi tín
    hiệu lúc đang đóng hay mở bộ giải mã.
- Cần theo dõi:
  - Có dòng log trên mà hình vẫn chạy tiếp: đã sửa đúng.
  - Dòng log lặp lại mà hình không chạy: kẹt ở chỗ chờ khác (bit 1 ở cuối ảnh), cần xem lại.
- Theo dõi v0.7.16, 2026-12-10 09:36 → 2026-12-11 11:25 (khoảng 26 giờ): không treo lần nào.
  - 13:11:21 có một lần gỡ kẹt ("lần 1"), hình chạy tiếp ngay, không có dòng `stuck`.
  - Từ 05:25 đến 07:51 Tuya (192.168.1.16) mất kết nối. Mỗi 10 s một dòng `connection timed out`, tổng 874
    dòng, đẩy mất phần log flash trước 05:25, nên không đếm được số lần gỡ kẹt trong đêm.
- Sửa gốc ở v0.7.17:
  - `build.rs` thêm `-Wl,--wrap=xTaskGenericNotify`. `cam::__wrap_xTaskGenericNotify` gọi hàm thật như cũ.
    Chỉ khi lời gửi -1 bằng `eSetValueWithoutOverwrite` tới `h264FilterTask` thất bại thì gửi lại bằng
    `eSetValueWithOverwrite`, rồi tăng `SYNC_FIXES`. Mọi lời gọi khác đi thẳng qua.
  - Đã soát ELF: cả 3 chỗ gọi trong `h264bsdDecodeSliceDataMultiTask` trỏ tới `__wrap_xTaskGenericNotify`.
  - `unstick_decoder` vẫn giữ để phòng hờ. Sysmon ghi `đã chặn kẹt bộ giải mã H.264 ngay lúc gửi tín hiệu
    (tổng n lần)` mỗi khi số lần tăng.
  - Tuya chỉ ghi lần hỏng đầu tiên trong một chuỗi kết nối lỗi, để không đẩy mất log flash.
- Kết quả 6 phút đầu của v0.7.17: lời gửi -1 thất bại khoảng 1 lần/phút, nhiều hơn số lần treo rất nhiều
  (phần lớn trước đây thư viện tự vượt qua được). Hai lần trùng ngay sau `/api/screen`, tức là khi tác vụ cam
  bị chậm lại. Ảnh chụp màn hình sạch, không vỡ hình.
- Cần theo dõi: không còn dòng `gửi lại tín hiệu` (lớp phòng hờ) và không có `stuck`.
