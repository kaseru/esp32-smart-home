# Plan camera trên bo P4: có người thì bật màn

> Viết ngày 18/12/2026, đọc ở commit `3ef60f9` (v0.7.42). Trạng thái: **giai đoạn 1–4 đã chạy (v0.7.87)**, còn giai đoạn 5; xem mục cuối. Plan này làm **sau**
> plans/P4_7INCH_PLAN.md: cần bản P4 đã có màn, cảm ứng và video (giai đoạn 1–5 bên đó). Bo dự kiến là Guition
> JC1060P470C (bản có camera, cắm khe MIPI-CSI, chưa biết cảm biến), xem mục "Thông số bo" của plan kia.

## Mục tiêu

Màn 7" treo tường tự giảm sáng hoặc tắt khi không có ai. Khi có người đi tới trước màn, camera nhỏ trên bo nhận ra
và màn sáng lại, không cần chạm.

Đo bằng:
- Người bước vào trước màn ở khoảng cách 0,5–2 m (phòng có đèn): màn sáng lại trong **≤ 1 giây**, đạt ít nhất
  **9/10 lần thử**.
- Phòng không người: màn tự bật sai **≤ 2 lần mỗi đêm** (đếm trong log), kể cả khi bật/tắt đèn phòng.
- Có tính năng này, video camera Dahua trên màn giảm **≤ 1 khung/giây** so với khi tắt tính năng.
- Chạm vào màn đang tối thì màn sáng lên trong **≤ 200 ms**. Lần chạm đó chỉ làm màn sáng, không bấm widget.

## Ràng buộc chung

- Ảnh từ camera trên bo **không rời khỏi panel**:
  - không lưu ra flash;
  - không gửi Telegram;
  - không phát qua mạng.

  Ngoại lệ duy nhất: ảnh xám cỡ nhỏ trên trang web để chỉnh hướng camera. Ảnh đó chỉ hiện khi người dùng bấm xem,
  chỉ trong mạng nhà, và cần cùng mật khẩu với trang cài đặt.
- Mặc định **tắt**. Panel đang chạy (S3 và P4) nạp OTA bản mới vẫn sáng màn liên tục như cũ, cho tới khi người dùng
  bật trong cài đặt.
- Phần giảm sáng / tắt màn khi không dùng (giai đoạn 1) chạy trên **mọi bo**: S3 đánh thức bằng chạm hoặc nút cứng,
  P4 đánh thức bằng chạm hoặc camera. Phần camera chỉ có ở bản P4. Bo không có camera thì trang web ẩn mục camera.
- Mức đèn nền vẫn do `src/tune.rs` quyết định, gồm cả bộ giảm nhiệt. "Không có người" chỉ là thêm một giới hạn trên
  cho mức đèn nền, không ghi vào cấu hình đã lưu. Câu "màn không bao giờ tắt" ở đầu `src/tune.rs` phải sửa theo.
- Khi màn tối, luồng camera Dahua chuyển sang chế độ chỉ giải mã khung khoá (chế độ "Tiết kiệm" đang có). Vì vậy khi
  sáng lại có hình ngay, không phải đợi kết nối lại.
- Phát hiện người chỉ dùng cách so khác biệt giữa các ảnh xám cỡ nhỏ: rẻ, không cần mô hình AI.
- Mỗi bản tăng version, ghi README như các commit trước. Trang web theo skill `ui-design-system`.

## Không làm

- Không nhận diện khuôn mặt hay người cụ thể. Không đếm người.
- Không thêm "có người trước màn" vào Tự động (bật đèn khi có người…). Để plan sau, khi đã biết tỉ lệ báo sai.
- Không tự chỉnh độ sáng màn theo ánh sáng phòng (dùng camera làm cảm biến ánh sáng). Để plan sau.
- Không dùng camera trên bo làm camera an ninh, chuông cửa hay gọi video.
- Không dùng đèn hồng ngoại. Phòng tối hẳn thì chỉ đánh thức được bằng chạm (xem mục rủi ro).

## Các giai đoạn

### Giai đoạn 0 — 👤 Người làm: kiểm tra camera trên bo

**Việc làm:**
- Ghi tên cảm biến camera: xem trong log firmware mẫu hoặc chữ in trên module.
- Ghi hướng nhìn và góc nhìn của camera khi treo màn ở chỗ định treo.
- Chụp một ảnh bằng firmware mẫu (nếu có chức năng chụp) để xem góc nhìn có phủ chỗ người hay đứng không.

**Cách kiểm tra:** đã biết tên cảm biến và vị trí treo. Ảnh thử thấy được người đứng cách 0,5–2 m. Ghi vào mục
"Thông số camera" cuối plan.

### Giai đoạn 1 — Tự giảm sáng / tắt màn khi không dùng (mọi bo)

> Đã code ở v0.7.43 (`idle_min` / `idle_bl`, `tune::wake`, `tune::idle_tick`). Chưa build / kiểm trên bo.

**Việc làm:**
- Thêm hai cài đặt, sửa trên trang web và áp dụng ngay, không khởi động lại:
  - "Giảm sáng sau … phút không dùng" (0 = tắt tính năng);
  - "Mức sáng khi nghỉ" (0% = tắt hẳn đèn nền, hoặc 5–30%).
- Mỗi lần chạm hay bấm nút cứng thì đếm lại thời gian. Lần chạm / bấm khi màn đang tối chỉ đánh thức màn, không gửi
  lệnh widget.
- Khi màn tối: chuyển luồng camera Dahua sang chế độ chỉ giải mã khung khoá, không vẽ ra màn. Khi sáng lại: trả về
  chế độ người dùng đã chọn.
- Thông báo trên màn (toast, cảnh báo khói/cửa của Tự động) cũng đánh thức màn.
- Mục "Chẩn đoán" hiện trạng thái màn (sáng / nghỉ) và lý do lần đánh thức gần nhất.

**Cách kiểm tra:**
- Trên bo 3.5" (S3), đặt 1 phút: không chạm 1 phút thì màn giảm về mức đã đặt.
- Chạm vào màn đang tối: màn sáng ≤ 200 ms, widget dưới ngón tay không đổi trạng thái.
- Trên bo 1.54": bấm nút cứng đánh thức màn, không gửi lệnh.
- CPU lõi 1 lúc màn tối thấp hơn lúc sáng (mục "Chẩn đoán").
- Cài đặt = 0 (mặc định): màn sáng liên tục như v0.7.42.

### Giai đoạn 2 — Đọc ảnh xám cỡ nhỏ từ camera (P4)

**Việc làm:**
- Bật camera qua khe MIPI-CSI bằng driver camera của ESP-IDF cho P4 (`esp_video`), với cảm biến ở giai đoạn 0.
- Để bộ ISP phần cứng thu nhỏ ảnh. Chỉ giữ kênh độ sáng (ảnh xám), cỡ khoảng 160×120, khoảng 5 ảnh/giây.
- Bộ đệm ảnh camera nằm ở PSRAM. RAM trong tăng ≤ 16 KB.
- Trang web, mục "Cảm biến người": nút "Xem ảnh camera" hiện ảnh xám mới nhất để chỉnh hướng treo, tự làm mới mỗi
  giây khi đang mở, theo ràng buộc riêng tư ở trên.
- Camera hỏng hoặc không có thì ghi một dòng log, ẩn mục camera, máy chạy bình thường.

**Cách kiểm tra:**
- Ảnh xám trên web đúng hướng, không lật, thấy rõ người đứng cách 2 m.
- `/api/status` báo đều khoảng 5 ảnh/giây từ camera.
- Video Dahua giảm ≤ 1 khung/giây, CPU tăng ≤ 5% (so với khi tắt camera).
- heap_int_min không giảm quá 16 KB.

### Giai đoạn 3 — Nhận ra có người

**Việc làm:**
- So ảnh mới với một ảnh nền được cập nhật chậm, để ánh sáng thay đổi từ từ không tính là chuyển động.
- "Có người" khi phần ảnh thay đổi vượt ngưỡng và kéo dài liên tiếp vài ảnh. Một ảnh lẻ (nhiễu, côn trùng bay qua)
  không tính.
- Thay đổi đột ngột trên cả ảnh (bật/tắt đèn phòng) không tính: làm mới ảnh nền rồi bỏ qua 2 giây.
- Ngay sau khi chính màn hình đổi độ sáng (sáng lên hoặc tối đi), bỏ qua 2 giây, để ánh sáng của màn không tự
  đánh thức chính nó.
- Cài đặt độ nhạy 3 mức (thấp / vừa / cao), mặc định "vừa".
- Mục "Cảm biến người" trên web hiện:
  - trạng thái có người / không;
  - mức thay đổi hiện tại so với ngưỡng (để chỉnh độ nhạy);
  - số lần báo có người trong 24 giờ.

  Mỗi lần báo có người ghi một dòng vào log.

**Cách kiểm tra:**
- Đi vào trước màn ở 0,5 m, 1 m và 2 m, mỗi khoảng 10 lần: báo có người ≤ 1 giây, đạt ≥ 9/10 lần mỗi khoảng cách.
- Phòng không người, bật/tắt đèn phòng 10 lần: không báo có người lần nào.
- Màn đang chiếu video Dahua: không tự báo có người.

### Giai đoạn 4 — Có người thì bật màn

**Việc làm:**
- Thêm cài đặt "Bật màn khi có người" (chỉ trên bo có camera).
- Có người thì màn sáng lại như khi chạm (giai đoạn 1). Còn người thì thời gian chờ giảm sáng được đếm lại, nên
  người đứng xem camera mà không chạm thì màn không tối.
- Lý do đánh thức ("chạm", "nút", "thông báo", "có người") hiện ở mục "Chẩn đoán" và trong log.

**Cách kiểm tra:**
- Màn đang tối, bước tới trước màn: sáng ≤ 1 giây.
- Đứng xem 5 phút không chạm (cài đặt giảm sáng 1 phút): màn không tối.
- Đi khỏi: màn tối sau đúng thời gian đã đặt.
- Tắt cài đặt "Bật màn khi có người": chỉ chạm mới đánh thức được.

### Giai đoạn 5 — 👤 Người làm: treo thật, chạy 24 giờ

**Việc làm:** treo màn ở chỗ định dùng, bật tính năng ở độ nhạy "vừa", sinh hoạt bình thường trong 24 giờ.

**Cách kiểm tra:**
- Log có ≤ 2 lần đánh thức "có người" trong đêm khi không ai đi qua.
- Không lần nào người đi tới mà màn không sáng (hỏi người trong nhà).
- Không khởi động lại. heap_int_min không giảm dần.
- Nếu báo sai nhiều: ghi lại giờ và hoàn cảnh để chỉnh ngưỡng.

## Rủi ro / câu hỏi còn mở

- **Phòng tối hẳn:** camera thường không thấy gì, nên mức "tắt hẳn" (0%) sẽ không đánh thức bằng camera được. Đề
  xuất để mức nghỉ 5–10%: ánh sáng màn đủ để camera thấy người ở gần. Cần thử ở giai đoạn 5.
- Camera và ISP dùng chung băng thông PSRAM với bộ giải mã và màn DSI. Nếu video giảm quá 1 khung/giây thì hạ xuống
  3 ảnh/giây hoặc nhỏ hơn 160×120.
- Rèm bay, quạt trần, thú nuôi, cây trước cửa sổ lọt vào khung hình có thể gây báo sai. Có thể cần thêm vùng bỏ qua
  (vẽ trên ảnh xám ở trang web). Chỉ làm nếu giai đoạn 5 báo sai nhiều.
- Chưa biết cảm biến camera, nên chưa biết driver ESP-IDF có hỗ trợ sẵn không. Biết ở giai đoạn 0.

## Thông số camera

Đọc trên bo thật ngày 22/12/2026:

| Mục | Giá trị |
|---|---|
| Cảm biến | **OV02C10**, I2C 0x36 trên bus cảm ứng (SDA 7 / SCL 8), mã chip 0x300A/B = 0x5602 |
| Đường ảnh | MIPI-CSI 1 lane, 750 Mbps, RAW10; bảng lệnh 1288×728 ở 0x73f70 trong bản sao flash gốc |
| Kết quả thử | Có ảnh, tự chỉnh phơi sáng được, màn không nháy; có người thì nhận ra (128 và 45 trên 880 ô thay đổi) |

**Chạy được từ v0.7.87** (`src/presence.rs`, `src/motion.rs`, `components/eye_shim`): ~4,4 ảnh/giây, nhiễu nền 1–4,5
trên ngưỡng 9, video Dahua vẫn ~15 khung/giây, màn không nháy. Hai lỗi đã làm panel treo (22/12/2026):

- **Driver CSI của ESP-IDF 5.5.7** (`esp_cam_ctlr_csi`): ngắt của nó chạy cả khi đang ghi flash, nhưng gọi
  `dw_gdma_channel_config_transfer()` nằm trong flash. Không dùng driver này; `eye_shim` tự chụp từng ảnh, không ngắt,
  và giữ khoá flash trong lúc chụp.
- **Kênh DW_GDMA có ngắt bật sẵn sau reset**, driver chỉ tắt khi đăng ký hàm xử lý. Không tắt thì ảnh đầu tiên xong là
  ngắt kêu mãi, kẹt lõi 0. Phải gọi `dw_gdma_ll_channel_enable_intr_propagation(..., false)`.

Còn thiếu: xem ảnh thử trên web để chỉnh hướng, và chạy thật 24 giờ (giai đoạn 5).
