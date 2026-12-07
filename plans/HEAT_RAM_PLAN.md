# Plan giảm nhiệt và thêm RAM trong

## Mục tiêu

Mạch chạy mát hơn khi xem camera 24/7 và có thêm RAM trong, màn hình luôn bật. Đo bằng biểu đồ nhiệt 2 giờ và mục
"Chẩn đoán" trên trang web (RAM trong trống / đáy, CPU từng nhân), so trước và sau trên cùng một thiết bị, cùng kênh
camera, cùng độ sáng.

Số gốc trước khi làm (v0.7.1): RAM trong trống 74 KB, đáy 38.5 KB. Nhiệt độ gốc chưa có số, lấy ở giai đoạn 0.

## Ràng buộc chung

- Màn hình không bao giờ tắt và không dừng xem camera để giảm nhiệt; độ sáng thấp nhất là 15%.
- Mọi việc giảm tải làm trong firmware, không phụ thuộc và không ghi cấu hình lên đầu thu.
- Cài đặt mới áp dụng ngay, không khởi động lại (trừ thay đổi `sdkconfig.defaults`, vốn nằm trong bản build).
- Mặc định của cài đặt mới giữ nguyên hành vi hiện tại, trừ chế độ tự động theo nhiệt (mặc định bật).
- Không thêm vòng chờ mới: phần tự động dùng mẫu nhiệt độ 1 giây đã có trong `src/sysmon.rs`.
- Cấu hình cũ trong NVS vẫn đọc được; khoá mới thiếu thì lấy mặc định.
- Máy viết code không có toolchain Rust/ESP-IDF: agent không build được, mọi kiểm tra trên thiết bị do người làm.
- Trang web: theo skill `ui-design-system`, chụp màn hình bằng dữ liệu giả như plan trước.

## Không làm

- Light sleep, tắt màn hình theo giờ, tự giảm sáng theo thời gian không bấm nút.
- Giảm cache lệnh / cache dữ liệu (đổi RAM lấy CPU chậm hơn, nóng hơn).
- Ghi hay đọc cấu hình luồng phụ của đầu thu cho mục đích giảm nhiệt (tính năng đang có giữ nguyên, không đụng).
- Đổi bộ giải mã H.264 hay đổi độ phân giải hiển thị.
- Cho người dùng chỉnh ngưỡng nhiệt trên web (ngưỡng là hằng số trong code).

## Các giai đoạn

### 👤 Người làm — Giai đoạn 0: lấy số gốc

**Việc làm**: với bản đang chạy, để camera phát 2 giờ ở độ sáng đang dùng, cắm sạc như bình thường. Ghi lại: nhiệt
độ ổn định, CPU hai nhân, RAM trong trống / đáy, RSSI Wi-Fi, fps camera (trang web, mục "Chẩn đoán" và biểu đồ nhiệt).

**Cách kiểm tra**: có đủ 6 con số trên, dán vào cuối plan này (mục "Số đo").

### Giai đoạn 1 — RAM trong (chỉ `sdkconfig.defaults`)

**Việc làm**
- Đưa hàm FreeRTOS, heap, ring buffer từ RAM sang flash.
- Tắt tối ưu IRAM của Wi-Fi (cả chiều nhận).
- Buffer phát tĩnh Wi-Fi 16 → 8.
- Tắt IPv6.
- Ngưỡng cấp phát luôn dùng RAM trong 4096 → 1024 byte.
- Mỗi dòng có ghi chú lý do và mức lợi dự kiến, để dễ gỡ từng dòng nếu có vấn đề.

**Cách kiểm tra** (sau khi build, nạp): RAM trong trống tăng ít nhất 25 KB so với giai đoạn 0; camera giữ nguyên fps;
OTA một lần vẫn xong; mDNS `nvr-panel.local` vẫn mở được; chạy 2 giờ không reboot.

**Đã làm**: 7 dòng trong `sdkconfig.defaults`, có ghi chú từng dòng. Chưa build được ở máy viết code; nếu build báo
lỗi liên quan IPv6 thì bỏ dòng `CONFIG_LWIP_IPV6=n` trước.

### Giai đoạn 2 — Giới hạn công suất phát Wi-Fi

**Việc làm**: thêm cài đặt công suất phát 3 mức (20 / 14 / 8 dBm, mặc định 20), lưu NVS, nhận qua `/api/tune`, có
trong `/api/status`, áp dụng ngay và áp lại sau khi Wi-Fi khởi động. Khi đang phát Wi-Fi cài đặt (AP) luôn dùng 20 dBm.

**Cách kiểm tra**: đổi mức qua `/api/tune`, log thiết bị in mức mới; ở 8 dBm camera vẫn đủ fps khi RSSI tốt hơn
−65 dBm; so nhiệt độ sau 30 phút giữa 20 và 8 dBm.

**Đã làm**: khoá cấu hình `wifi_txp` (20 / 14 / 8, mặc định 20) trong NVS, `/api/tune`, `/api/status`; áp dụng ngay,
áp lại sau khi Wi-Fi chạy và mỗi lần AP cài đặt mở / đóng (AP luôn 20 dBm). Ô chọn trên web làm ở giai đoạn 7.

### Giai đoạn 3 — Xung CPU tự động

**Việc làm**: thêm lựa chọn "Tự động" cạnh 240 / 160 MHz trong `src/tune.rs`: tối đa 240, hạ về 80 MHz khi cả hai
nhân rảnh. Mặc định vẫn 240.

**Cách kiểm tra**: chọn "Tự động", camera giữ nguyên fps, đèn nền không nháy, console UART vẫn nhận lệnh `cfg`; so
nhiệt độ sau 30 phút với 240 cố định.

**Đã làm**: `cpu_mhz = 0` nghĩa là tự động (80–240 MHz, không light sleep); 240 / 160 giữ như cũ. Nút chọn trên web
làm ở giai đoạn 7.

### Giai đoạn 4 — Đổi màu YUV → RGB bằng bảng tra

**Việc làm**: trong `src/cam.rs`, thay phép nhân và kẹp giá trị từng điểm ảnh bằng bảng tra tính sẵn (bảng nằm trong
flash hoặc PSRAM, không tốn RAM trong). Hình ảnh ra giống hệt hiện tại.

**Cách kiểm tra**: hình không lệch màu so với trước (chụp `tools/capture.py` hoặc nhìn mắt); CPU nhân 1 giảm so với
giai đoạn 0 ở cùng kênh camera.

**Đã làm**: 8 bảng hằng trong flash (~11 KB): nhân hệ số, kẹp 0..255 và đóng gói RGB565 đều tra bảng; kết quả từng
điểm ảnh giống hệt công thức cũ. Mức giảm CPU chưa đo.

### Giai đoạn 5 — Giảm tải giải mã ngay trên thiết bị

**Việc làm**
- Thêm cài đặt "Chế độ xem" 2 mức: *Mượt* (giải mã mọi khung, mặc định) và *Tiết kiệm* (chỉ giải mã khung chính,
  bỏ các khung phụ trước khi đưa vào bộ giải mã; hình cập nhật theo nhịp khung chính của đầu thu).
- Chuyển từ *Tiết kiệm* về *Mượt*: tiếp tục bỏ khung cho tới khung chính kế tiếp rồi mới giải mã lại, để không vỡ hình.
- Mục "Chẩn đoán" hiện thêm khoảng cách giữa hai khung chính (giây) để biết *Tiết kiệm* sẽ cho mấy hình/giây.
- Lưu NVS, nhận qua `/api/tune`, áp dụng ngay không nối lại camera.

**Cách kiểm tra**: bật *Tiết kiệm*, hình vẫn cập nhật đều theo nhịp khung chính, không vỡ; CPU nhân 1 giảm rõ; tắt
đi thì hình mượt lại trong vòng một nhịp khung chính, không có khung vỡ.

**Đã làm**: khoá cấu hình `view_mode` (0 mượt, 1 tiết kiệm) trong NVS, `/api/tune`, `/api/status`; task camera bỏ khung
phụ trước bộ giải mã, đổi chế độ không nối lại camera. `/api/status` có `key_int` (giây giữa hai khung chính). Ô chọn
và dòng "Chẩn đoán" trên web làm ở giai đoạn 7.

### Giai đoạn 6 — Tự động theo nhiệt độ

**Việc làm**
- Thêm công tắc "Tự động giảm nhiệt" (mặc định bật), lưu NVS, nhận qua `/api/tune`.
- Khi bật, firmware tự chọn mức theo nhiệt độ chip. Cài đặt của người dùng là mức trần; tự động chỉ hạ xuống thấp
  hơn rồi trả lại, không ghi đè cài đặt đã lưu.

| Mức | Vào khi | Hành động |
|---|---|---|
| 0 | bình thường | dùng đúng cài đặt của người dùng |
| 1 | ≥ 65°C | độ sáng tối đa 40%, vẽ tối đa 8 khung/giây, công suất phát 14 dBm |
| 2 | ≥ 72°C | độ sáng tối đa 25%, vẽ tối đa 5 khung/giây, xung CPU tối đa 160 MHz, công suất phát 8 dBm |
| 3 | ≥ 78°C | độ sáng 15%, chế độ xem *Tiết kiệm* |

- Lên mức khi nhiệt độ vượt ngưỡng liên tục 30 giây; xuống mức khi thấp hơn ngưỡng 5°C liên tục 2 phút.
- Công suất phát chỉ hạ khi RSSI tốt hơn −65 dBm; RSSI xấu hơn −75 dBm hoặc camera mất luồng thì trả về mức người
  dùng đặt.
- Không đọc được nhiệt độ thì ở mức 0. Tắt công tắc thì về mức 0 ngay.
- `/api/status` có mức hiện tại; mỗi lần đổi mức ghi một dòng log; lịch sử 2 giờ lưu thêm mức để vẽ cùng biểu đồ nhiệt.

**Cách kiểm tra**: tạm hạ ngưỡng trong bản thử (vd 45 / 50 / 55°C) để thấy thiết bị lên từng mức và tự xuống lại;
màn hình không tắt ở mọi mức; tắt công tắc thì độ sáng, fps, công suất phát về đúng cài đặt; khởi động lại vẫn nhớ
công tắc.

**Đã làm**: bộ điều khiển trong `src/tune.rs`, chạy theo mẫu nhiệt 1 giây của `src/sysmon.rs` (không thêm vòng chờ).
Khoá cấu hình `heat_auto` (mặc định 1). `/api/status` có `heat_auto`, `heat_level` và `eff` (giá trị đang áp dụng);
lịch sử trong `/api/diag` có thêm mức ở cột thứ 6. Giữ công suất phát ở mức người dùng 10 phút sau khi sóng yếu
hoặc mất luồng để không nhảy qua lại. Ngưỡng là hằng số đầu file `src/tune.rs`.

### Giai đoạn 7 — Trang web

**Việc làm**: trong nhóm tối ưu nhiệt độ của `src/web/index.html`:
- Công tắc "Tự động giảm nhiệt" đặt đầu nhóm, kèm nhãn mức hiện tại (vd "Đang giảm nhiệt mức 2").
- Xung CPU thêm lựa chọn "Tự động"; thêm chọn công suất phát Wi-Fi 3 mức; thêm "Chế độ xem" Mượt / Tiết kiệm.
- Khi tự động đang hạ một cài đặt, hiện giá trị đang áp dụng cạnh giá trị người dùng đặt.
- Biểu đồ nhiệt 2 giờ tô nền theo mức tự động.
- Đủ trạng thái đang lưu (khoá nút) và lỗi lưu như các ô hiện có.

**Cách kiểm tra**: chụp màn hình Playwright desktop + mobile bằng dữ liệu giả cho mức 0 và mức 2; đổi từng ô, giá
trị gửi lên `/api/tune` đúng khoá.

**Đã làm**: công tắc "Tự động giảm nhiệt" + nhãn mức (lưu ngay khi bấm); ô "Công suất phát Wi‑Fi", "Chế độ xem",
lựa chọn "Tự động" cho xung CPU (lưu bằng nút "Áp dụng" sẵn có); dòng chú thích màu vàng dưới từng ô khi đang bị
hạ; biểu đồ tô nền lúc giảm nhiệt, bảng số liệu thêm cột "Giảm nhiệt"; "Chẩn đoán" thêm khoảng cách khung chính.
Đã chụp bằng máy chủ giả (mức 0 và mức 2, desktop + mobile + wide).

### 👤 Người làm — Build, nạp và đo

**Việc làm**: `tools/build.sh`, nạp `tools/ota.sh`; chạy các mục "Cách kiểm tra" của giai đoạn 1–6; để chạy 24 giờ;
cập nhật README và tăng version.

**Cách kiểm tra**: không reboot trong 24 giờ; nhiệt độ ổn định thấp hơn giai đoạn 0 ở cùng điều kiện; RAM trong
trống cao hơn giai đoạn 0; ghi số vào mục "Số đo".

## Rủi ro / câu hỏi còn mở

1. Ngưỡng 65 / 72 / 78°C là dự đoán; sau giai đoạn 0 có nhiệt độ thật thì chỉnh lại hằng số cho hợp.
2. Chế độ *Tiết kiệm* phụ thuộc nhịp khung chính của đầu thu: nếu đầu thu gửi 1 khung chính mỗi 2–4 giây thì hình
   chỉ đổi 2–4 giây/lần. Mức 3 chỉ để cứu khi quá nóng, không phải chế độ xem thường ngày.
3. Buffer phát tĩnh Wi-Fi có thể không nằm ở RAM trong; nếu đo thấy không lợi thì trả về 16.
4. Tắt tối ưu IRAM Wi-Fi làm Wi-Fi tốn CPU hơn một chút; nếu fps camera giảm thì bật lại chiều nhận.
5. Agent không build được: lỗi biên dịch chỉ lộ ra ở bước người làm cuối; cần anh dán log lỗi nếu có.

## Số đo

| | Nhiệt độ | CPU 0 / 1 | RAM trong trống / đáy | RSSI | fps |
|---|---|---|---|---|---|
| Trước (giai đoạn 0) | | | | | |
| Sau | | | | | |
