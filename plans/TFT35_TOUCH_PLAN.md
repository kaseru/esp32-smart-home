# Plan màn 3.5" 480×320 cảm ứng (ILI9488 + XPT2046)

> Trạng thái (17/12/2026): giai đoạn 1–5 đã làm trong v0.7.27 (build không lỗi, trang web chụp bằng dữ liệu giả).
> Chưa chạy trên máy thật: còn giai đoạn 0 (đi dây), kiểm tra trên máy ở giai đoạn 2–5 và giai đoạn 6.
> Khác so với bản plan đầu: video phủ cả màn 480×320 như bản 1.54" (nút widget nằm dọc mép phải, chạm được) thay vì
> video 480×270 + hàng nút; mỗi trang tối đa 3 công tắc như nút cứng; ngưỡng lệch khi hiệu chỉnh 10 px; bỏ "lần chạm
> đầu chỉ bật đèn" (màn chưa có chế độ tắt đèn).
>
> Đọc ở commit `86c115f` (v0.7.26). Màn: module SPI 3.5" 480×320 dòng MSP3520/MSP3521 (lcdwiki), chip màn
> **ILI9488**, cảm ứng điện trở **XPT2046**. Chân: VCC, GND, CS, RESET, DC/RS, SDI(MOSI), SCK, LED, SDO(MISO),
> T_CLK, T_CS, T_DIN, T_DO, T_IRQ, SD_* (thẻ nhớ, không dùng).

## Mục tiêu

**Một firmware duy nhất** chạy được cả bo zhengchen 1.54" lẫn bo gắn màn 3.5" nằm ngang. Loại bo và chân cắm chọn
trên trang web, không phải build lại. Trên màn 3.5": xem camera, bấm widget bằng cách chạm; mọi chức năng khác (web,
Tuya, Zigbee, Telegram, Tự động, OTA) giữ nguyên. Panel 1.54" đang chạy nạp OTA bản mới thì vẫn chạy như cũ.

Đo bằng:
- Video cả màn 480×320 đạt **≥ 10 khung/giây** với luồng phụ 640×360 (hoặc 640×480), SPI 40 MHz. Số đo lấy ở mục
  "Chẩn đoán" trên trang web.
- Sau khi hiệu chỉnh, chạm lệch **≤ 10 điểm ảnh** so với điểm đích ở cả 4 góc và giữa màn.
- Chạm vào ô widget thì ô sáng lên trong **≤ 100 ms**, và lệnh được gửi đi như khi bấm nút cứng.
- Ảnh chụp màn hình trên trang web (thẻ "Màn hình thiết bị") ra đúng 480×320.

## Ràng buộc chung

- Không ảnh hưởng máy đang chạy. Chưa lưu cấu hình phần cứng thì firmware coi là bo zhengchen 1.54" với đúng chân
  hiện tại, nên panel đang dùng nạp OTA xong không phải cài gì thêm.
- Chỉ một file firmware. Cấu hình phần cứng lưu ở NVS khoá mới `app`/`hw` và được đọc **trước** khi bật màn, nút, pin.
  Cấu hình gồm:
  - loại bo (chọn sẵn: "zhengchen 1.54"", "ESP32-S3 + màn 3.5" ILI9488");
  - chân màn, chân cảm ứng, chân 3 nút;
  - có pin / có chốt nguồn hay không.

  Đổi cấu hình thì khởi động lại để áp dụng.
- Mọi khác biệt phần cứng gom trong `src/board.rs`, giờ là cấu hình đọc lúc chạy chứ không còn là hằng số. Code khác
  chỉ hỏi `board.rs`, không rải điều kiện theo bo khắp nơi.
- Kích thước màn đọc lúc chạy. Khung hình và bộ đệm cấp phát theo màn thật, nên bo 1.54" không tốn thêm RAM. Firmware
  chứa cả font cũ lẫn font lớn (flash còn dư nhiều).
- Chân sai không được làm hỏng hay khoá máy. Lúc lưu, trang web và API chặn các trường hợp sau:
  - chân flash/PSRAM (26–37);
  - chân USB (19/20) khi đang dùng USB;
  - một chân dùng hai việc.

  Dù màn không lên hình, Wi-Fi, trang web và AP cài đặt vẫn chạy để sửa lại. Ngoài trang web còn sửa được qua lệnh
  trên cổng serial (`src/console.rs`).
- Giữ cách gửi ảnh ra màn đang có trong `src/lcd.rs`: SPI polling, giữ bus luôn, mọi lần chờ đều có giới hạn thời gian
  (lý do: bản v0.7.7 bị treo trong esp_lcd). Không quay lại dùng esp_lcd.
- Cảm ứng **không** dùng chung bus SPI với màn: 5 chân riêng, đọc bằng bit-bang. Lý do: bus màn bị giữ luôn, và chân
  SDO của ILI9488 không nhả đường dây nên sẽ làm sai dữ liệu cảm ứng. Không nối chân SDO của màn.
- RAM trong tăng thêm ≤ 24 KB cho bộ đệm DMA (giảm số dòng mỗi dải nếu cần). Khung hình 480×320 nằm ở PSRAM như hiện
  tại. Đo ở mục "Chẩn đoán", xem `plans/HEAT_RAM_PLAN.md`.
- Font mới tạo bằng `tools/genfont.py` từ Be Vietnam Pro như font 16/22 đang có.
- Trang web theo skill `ui-design-system`. Mỗi bản tăng version và ghi README như các commit trước.

## Không làm

- Không hỗ trợ màn khác (ST7796S, ILI9486 "cho Raspberry Pi", màn RGB song song). Chỉ ILI9488 qua SPI.
- Không dùng khe thẻ nhớ trên module.
- Không làm giao diện chạm kiểu ứng dụng (menu nhiều tầng, bàn phím ảo, sửa widget hay kịch bản trên màn). Cài đặt
  vẫn làm trên trang web.
- Không xoay dọc: chỉ nằm ngang và nằm ngang lật 180°.
- Không cảm ứng đa điểm, không cử chỉ ngoài chạm, giữ và vuốt ngang.
- Không đổi phần giải mã H.264 hay phần lấy luồng camera, ngoài việc co giãn ra khung lớn hơn.
- Không sửa giao diện bo 1.54" (ngoài việc chuyển chân và kích thước sang cấu hình đọc lúc chạy).
- Không tự nhận biết loại màn: ILI9488 không nối SDO nên không đọc được mã chip, phải chọn trên web.

## Các giai đoạn

### Giai đoạn 0 — 👤 Người làm: chọn bo và đi dây

- **Bo đề xuất: ESP32-S3 DevKit N16R8** (16 MB flash, 8 MB PSRAM octal, giống bo hiện tại nên bảng phân vùng và
  `sdkconfig.defaults` dùng lại được).
- Bảng chân **đề xuất**, không bắt buộc. Chân nào cũng nhập lại được trên web. Bảng này đã tránh chân strapping
  0/3/45/46, USB 19/20, flash/PSRAM 26–37, UART 43/44. SCK=12 và MOSI=11 là chân SPI gốc của chip, giúp dễ chạy SPI
  nhanh:

  | Module | GPIO |
  |---|---|
  | SCK | 12 |
  | SDI(MOSI) | 11 |
  | CS | 10 |
  | DC/RS | 9 |
  | RESET | 8 |
  | LED | 14 |
  | T_CLK | 4 |
  | T_CS | 5 |
  | T_DIN | 6 |
  | T_DO | 7 |
  | T_IRQ | 15 |
  | VCC / GND | 5V (hoặc 3V3) / GND |
  | SDO(MISO), SD_* | bỏ trống |

- Nút cứng không bắt buộc. Nếu muốn giữ 3 nút thì nối vào GPIO 16/17/18 (kéo xuống GND khi bấm). Bo này cấp nguồn
  qua USB: không có pin, không có chốt nguồn.
- Đi dây khác bảng trên thì cũng được, chỉ cần ghi lại để nhập trên web ở giai đoạn 1.
- Bo DevKit mới chưa có cấu hình nên lần nạp đầu sẽ chạy như bo zhengchen: màn chưa lên hình, nhưng AP
  `NVR-Panel-XXXX` vẫn phát. Vào http://192.168.4.1 để chọn bo và nhập chân.

**Cách kiểm tra:** đo thông mạch từng dây; cấp nguồn thì đèn nền module sáng trắng.

### Giai đoạn 1 — Cấu hình phần cứng đọc lúc chạy

**Việc làm:**
- `src/board.rs` đọc cấu hình phần cứng từ NVS lúc khởi động, chưa có thì dùng bộ zhengchen hiện tại. Bo không có
  pin / chốt nguồn / nút thì bỏ qua các phần đó.
- Bỏ các chỗ đang coi màn là 240×240 cố định:
  - `cam.rs`: vùng video cao 180;
  - `ui.rs`: toạ độ cố định;
  - `gfx.rs`: biên khung hình;
  - driver màn: phần bù 80 điểm ảnh khi xoay.

  Các chỗ này đọc kích thước từ `board.rs`.
- **Trang web**, mục Cài đặt › Phần cứng:
  - chọn loại bo (chọn bo thì tự điền bảng chân đề xuất);
  - sửa từng chân;
  - nút "Lưu và khởi động lại".
- **API:** `GET|POST /api/hw`. `/api/status` có thêm trường `board`. Lệnh serial để xem và đặt lại cấu hình.
- Ở giai đoạn này chọn bo 3.5" thì màn vẫn chạy driver ST7789. Mục đích chỉ là kiểm tra đường cấu hình.

**Cách kiểm tra:**
- Build không lỗi, không cảnh báo mới.
- Lưu cấu hình có chân 33 hoặc hai việc cùng một chân thì bị từ chối, kèm lý do.
- 👤 Nạp OTA lên panel 1.54" đang chạy: màn, nút, pin chạy y như v0.7.26, ảnh chụp màn hình trên web giống trước,
  trang Phần cứng hiện "zhengchen 1.54"".

### Giai đoạn 2 — Driver ILI9488

**Việc làm:**
- Viết chuỗi lệnh khởi tạo ILI9488 trong `src/lcd.rs`, dùng khi cấu hình chọn màn 3.5":
  - màu 18-bit, nằm ngang 480×320;
  - xoay 0° hoặc 180° theo cài đặt "Xoay màn hình" đang có (trang web chỉ hiện 2 lựa chọn này với bản 3.5");
  - đúng thứ tự màu RGB/BGR.
- Lúc chép mỗi dải từ khung hình sang bộ đệm DMA, đổi màu 16-bit sang 3 byte. Khung hình trong PSRAM vẫn để 16-bit,
  nên phần vẽ (`gfx.rs`) và ảnh chụp màn hình không phải đổi.
- SPI chạy 40 MHz. Mục "Chẩn đoán" hiện thời gian gửi một khung đầy đủ gần nhất.
- Đèn nền dùng PWM như hiện tại, trên chân LED của bo mới.

**Cách kiểm tra (👤 trên máy thật):**
- Màn khởi động hiện đúng chữ, đúng màu: đỏ ra đỏ, xanh ra xanh, không bị đảo màu.
- Đổi "Xoay màn hình" thì hình lật 180°, không lệch, không có viền rác.
- Thời gian gửi một khung đầy đủ ≤ 100 ms.

### Giai đoạn 3 — Bố cục 480×320

**Việc làm:**
- Tạo font 28 px (Be Vietnam Pro SemiBold) và một font số lớn cho đồng hồ.
- **Màn xem camera:**
  - Video 480×270 ở trên (16:9), luồng 4:3 thì cắt giữa như cách co giãn hiện tại.
  - Dải 50 px dưới video là hàng ô widget:
    - rèm: 3 ô Mở / Dừng / Đóng;
    - công tắc: tối đa 4 ô mỗi trang;
    - chấm báo trang ở dưới cùng.
  - Đồng hồ, pin (nếu bo có pin), nhãn cảm biến "hiện nổi" và thông báo ngắn vẫn ở các góc như hiện tại, chữ lớn
    hơn.
- **Màn không có video** (chưa cấu hình đầu thu, mất Wi-Fi, đang OTA, đã tắt camera): bảng widget dạng lưới ô to
  (2 hàng × 3 cột) và dòng trạng thái.
- **Trang web:**
  - Khung "Màn hình thiết bị" lấy tỷ lệ theo kích thước ảnh thật, không cố định 240 vuông.
  - Câu gợi ý luồng phụ ghi theo kích thước vùng video của bo: 240×180 hoặc 480×270.
  - Thêm lựa chọn luồng phụ 640×360 (nếu đầu thu có).

**Cách kiểm tra:**
- 👤 Chụp màn hình từ trang web ở từng trạng thái (đang xem camera, có 1 rèm, có 5 công tắc, không có widget, mất
  Wi-Fi, đang OTA).
- Chữ không tràn ô, không chồng lên nhau.
- Bản 1.54" chụp ra giống trước.

### Giai đoạn 4 — Đọc cảm ứng và hiệu chỉnh

**Việc làm:**
- Module mới `src/touch.rs`, tác vụ riêng có stack ở PSRAM:
  - chờ T_IRQ xuống thấp;
  - đọc XPT2046 khoảng 60 lần/giây khi đang chạm;
  - lấy trung vị 5 mẫu, bỏ mẫu áp lực yếu;
  - đổi ra toạ độ màn theo hệ số hiệu chỉnh và hướng xoay;
  - phát sự kiện chạm / giữ (≥ 800 ms) / vuốt ngang (≥ 80 px) / nhả.
- **Màn hiệu chỉnh:**
  - Chạm lần lượt vào 4 dấu ở góc, rồi 1 dấu giữa để kiểm tra (lệch > 8 px thì làm lại).
  - Hệ số lưu ở NVS khoá mới `app`/`touch_cal`.
  - Tự mở khi chưa có hệ số.
  - Mở lại được bằng nút "Hiệu chỉnh cảm ứng" ở trang Cài đặt trên web, hoặc giữ ngón tay trên màn 10 s lúc khởi
    động.
- `/api/status` có điểm chạm gần nhất (toạ độ thô và toạ độ màn) để soát lỗi.
- Ở giai đoạn này cảm ứng chưa điều khiển gì.

**Cách kiểm tra (👤 trên máy thật):**
- Làm màn hiệu chỉnh xong thì chạm 4 góc và giữa, `/api/status` cho lệch ≤ 8 px.
- Không chạm thì không có sự kiện nào (để 10 phút, không có chạm ma).
- Khởi động lại vẫn giữ hệ số hiệu chỉnh.

### Giai đoạn 5 — Điều khiển bằng chạm

**Việc làm:**
- Chạm vào ô widget làm đúng việc của nút cứng tương ứng hiện nay:
  - rèm: Mở / Dừng / Đóng;
  - công tắc: đảo trạng thái.

  Ô sáng lên ngay khi chạm, rồi hiện thông báo ngắn như khi bấm nút.
- Vuốt ngang trên hàng ô = sang trang trước / sau.
- Giữ trên đồng hồ = bật / tắt bảng CPU / RAM / nhiệt độ, thay cho giữ nút giữa.
- Màn đang tắt đèn hoặc tối thì lần chạm đầu chỉ bật đèn, không gửi lệnh.
- Nút cứng (nếu bo có) vẫn chạy như cũ. Cả nút và chạm đi chung một đường xử lý trong `ui.rs`.

**Cách kiểm tra (👤 trên máy thật):**
- Chạm từng ô với 1 rèm Tuya, 1 rèm Zigbee và 5 công tắc: thiết bị chạy đúng, ô sáng ≤ 100 ms.
- Vuốt sang trang 2 rồi quay lại.
- Chạm vào video (ngoài ô) thì không làm gì.

### Giai đoạn 6 — 👤 Người làm: chạy thử thật

- Đặt luồng phụ 640×360 (hoặc 640×480), 10–15 khung/giây. Xem 30 phút, ghi số khung/giây, CPU, nhiệt độ ở mục
  "Chẩn đoán".
- Thử SPI 60 MHz và 80 MHz (đổi hằng số rồi build lại). Giữ mức cao nhất mà xem 30 phút không có sọc, nhiễu màu hay
  lỗi "SPI transfer not finished" trong `/api/log`.
- Để chạy qua đêm: không treo, không tự khởi động lại, cảm ứng vẫn nhận.

**Cách kiểm tra:** đạt hết các số trong mục Mục tiêu. Cập nhật trạng thái đầu file plan này.

## Rủi ro / câu hỏi còn mở

- ILI9488 qua SPI chính thức chỉ khoảng 20 MHz khi ghi. Nhiều module chạy được 40–80 MHz, nhưng không chắc. Nếu 40
  MHz đã lỗi thì video chỉ còn khoảng 5–6 khung/giây.
- Giải mã luồng 640×360/640×480 nặng hơn khoảng 3 lần so với 320×240. CPU có thể không đủ cho 15 khung/giây, khi đó
  hạ còn 10 hoặc dùng 352×288 phóng to (hình sẽ mờ hơn).
- Cảm ứng điện trở trên màn 3.5" phải bấm hơi mạnh, có thể trôi theo nhiệt độ. Nếu trôi nhiều thì phải hiệu chỉnh lại.
- Nếu người dùng chọn giữ bo zhengchen: phải tìm đủ 5 chân trống cho cảm ứng và kiểm tra nguồn pin có đủ cho đèn nền
  (khoảng 80–120 mA). Chỉ phải nhập chân khác trên web, code không đổi.
- Chân nhập sai mà vẫn hợp lệ (ví dụ đổi chỗ SCK và MOSI) thì màn chỉ không lên hình. Phải sửa lại qua trang web,
  AP cài đặt hoặc serial.
