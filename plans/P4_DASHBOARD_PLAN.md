# Plan màn hình lưới (dashboard) cho màn 7"

> Viết ngày 18/12/2026, đọc ở commit `0e62373` (v0.7.42). Trạng thái: **chờ có mạch**. Plan này thay giai đoạn 6
> ("Bố cục giao diện cho 1024×600") của plans/P4_7INCH_PLAN.md. Giai đoạn 1–4 dưới đây làm và kiểm được **trước khi
> có bo**, bằng bộ mô phỏng màn của trang web chạy trên bản S3. Giai đoạn 5 trở đi cần bo P4 đã chạy xong giai đoạn
> 1–5 của plan kia.

## Mục tiêu

Màn 7" (1024×600 nằm ngang) chia thành lưới các thẻ như màn Start của Windows:
- thẻ camera là lớn nhất;
- các thẻ khác hiện nút bấm, cảm biến, thời tiết ngoài trời, giờ và lịch, tình trạng hệ thống…

Người dùng chọn một trong vài **mẫu bố cục** trên trang web. Bấm **"+"** ở mỗi ô để chọn thẻ đặt vào đó. Lưu xong màn
đổi ngay, không khởi động lại.

Đo bằng:
- Thẻ camera 640×360 (đúng cỡ luồng phụ, không phải phóng) đạt **≥ 20 khung/giây** trên P4. Chạm vào thì camera phủ
  cả màn, chạm lần nữa quay lại lưới.
- Chạm thẻ công tắc: thẻ đổi màu trong **≤ 100 ms**, thiết bị thật bật/tắt như khi bấm trên web.
- Từ lúc bấm "Lưu" trên web đến lúc màn đổi bố cục: **≤ 2 giây**.
- Thời tiết ngoài trời khớp số liệu Open-Meteo trên trình duyệt (chênh ≤ 1 °C), tự cập nhật mỗi 30 phút. Mất mạng
  thì vẫn hiện số cũ kèm giờ cập nhật.
- Bản S3 (màn 1.54" và 3.5") hiện y như trước: ảnh chụp màn hình so từng điểm ảnh với v0.7.42.

## Ràng buộc chung

**Lưới**
- Màn chia thành 8 cột × 5 hàng, mỗi ô 128×120 điểm ảnh.
- Thẻ camera chiếm 5×3 ô, đúng 640×360. Thẻ khác chiếm 1×1, 2×1, 1×2, 2×2 hoặc 3×3 ô.
- Mỗi loại thẻ có cỡ nhỏ nhất. Trang web chỉ cho đặt thẻ vào ô đủ cỡ.

**Dùng lại thứ đã có**
- Thẻ nút / cảm biến dùng **widget đang có** (`src/widgets.rs`: rèm/cửa cuốn, công tắc, cảm biến số, cảm biến
  cửa/chuyển động; nguồn Tuya hoặc Zigbee). Không tạo kiểu thiết bị mới. Mỗi thẻ chỉ trỏ tới widget theo mã cố
  định của widget, như quy tắc Tự động đang làm.
- Giới hạn 12 widget giữ nguyên. Một widget được đặt vào nhiều thẻ.

**Lưu cấu hình**
- Bố cục lưu thành một chuỗi JSON trong NVS, khoá mới riêng. Chưa lưu gì thì dùng mẫu mặc định (mẫu A), đã gắn sẵn
  các widget đang có.
- Widget bị xoá thì thẻ trỏ tới nó hiện "Chưa gán", không làm lỗi màn.

**Bản S3 và bộ mô phỏng**
- Lưới chỉ dùng cho màn lớn (rộng ≥ 1024). Bản S3 vẫn vẽ giao diện cũ.
- Code lưới không phụ thuộc chip, build cả trong bản S3 để bộ mô phỏng của trang web vẽ được cỡ 1024×600. Khung vẽ
  mô phỏng chỉ cấp phát ở PSRAM trong lúc vẽ.
- File firmware S3 tăng ≤ 400 KB (hiện 2,9 MB trong ngăn OTA 4 MB).

**Vẽ lại màn**
- Mỗi thẻ chỉ vẽ lại khi dữ liệu của nó đổi.
- Thẻ camera vẽ theo khung hình. Các thẻ khác không được làm giảm số khung hình của camera.

**Thời tiết**
- Lấy từ Open-Meteo: miễn phí, không cần khoá API.
- Toạ độ nhà (vĩ độ, kinh độ) nhập trên trang web. Gợi ý cho người dùng lấy toạ độ từ Google Maps.
- Hỏi mỗi 30 phút, qua HTTPS như Telegram (bộ đệm mbedTLS ở PSRAM).
- Trang web ghi rõ toạ độ được gửi tới Open-Meteo.
- Chưa nhập toạ độ thì thẻ thời tiết hiện "Chưa đặt vị trí".

**Khác**
- Chữ trên thẻ đọc được từ 2 m. Font lớn tạo bằng `tools/genfont.py` từ Be Vietnam Pro như font đang có.
- Trang web theo skill `ui-design-system`, có chụp màn hình trước khi commit. Mỗi bản tăng version, ghi README.

## Không làm

- Không kéo thả tự do. Chỉ chọn mẫu rồi gán thẻ vào ô. (Từ v0.7.92 gộp được các ô cạnh nhau thành một ô lớn.)
- Không làm nhiều trang lưới vuốt qua lại. Một màn duy nhất. Nút nhiều hơn số ô thì dùng thẻ "Nhóm nút" (giai
  đoạn 2).
- Không xem nhiều camera trực tiếp cùng lúc (chỉ có 1 bộ giải mã). Camera khác chỉ hiện ảnh chụp (giai đoạn 6).
- Không bản đồ mưa. (Từ v0.7.79, chạm thẻ thời tiết mở dự báo hôm nay + 7 ngày tới, chạm thẻ giờ mở lịch tháng: `src/detail.rs`.)
- Không đổi lưới cho màn 1.54" và 3.5".
- Không làm giao diện ban đêm hay chủ đề màu. Dùng một bộ màu tối, hợp màn treo tường.

## Mẫu bố cục

Bốn mẫu đầu tiên. Từ v0.7.92 bỏ mẫu B, C, D, còn A và hai mẫu thêm sau (E, F). Cỡ thẻ ghi theo số cột × số hàng.

```
A. Camera + cột phải + hàng nút       B. Camera + 2 cột phải
┌───────────────┬────────┐            ┌───────────────┬───┬────┐
│               │  3×1   │            │               │1×1│ 2×1│
│  CAMERA 5×3   ├────────┤            │  CAMERA 5×3   ├───┼────┤
│               │  3×2   │            │               │1×1│ 2×1│
│               │        │            │               ├───┼────┤
├──┬──┬──┬──┬──┬┴─┬──┬──┤            │               │1×1│ 2×1│
│  8 thẻ 1×2 (nút)       │            ├──────┬──────┬─┴───┴────┤
└──┴──┴──┴──┴──┴──┴──┴──┘            │ 3×2  │ 3×2  │   2×2    │
                                      └──────┴──────┴──────────┘
C. Không camera                       D. Camera cả màn + thanh nút
   8 thẻ 2×2 (hai hàng 4 thẻ)            (như bản 3.5", nút nổi mép phải)
   + hàng dưới 4 thẻ 2×1
   (khi không cần xem camera)
```

Chạm thẻ camera ở mẫu A, B thì phóng cả màn như mẫu D. Bố cục chính xác của từng mẫu chốt ở giai đoạn 1, khi đã có
ảnh mô phỏng để xem.

## Các loại thẻ

| Thẻ | Dạng | Cỡ nhỏ nhất | Nội dung |
|---|---|---|---|
| Camera | hiển thị | 5×3 | Video trực tiếp; chạm = cả màn |
| Công tắc | bấm | 1×1 | Tên + trạng thái; chạm = bật/tắt (toggle) |
| Rèm / cửa cuốn | bấm | 2×1 | Tên + 3 nút Mở / Dừng / Đóng |
| Nhóm nút | bấm | 2×2 | 2–6 công tắc trong một thẻ |
| Cảm biến | hiển thị | 1×1 | Tên + số lớn + đơn vị (nhiệt độ, độ ẩm, công suất…) |
| Cửa / chuyển động | hiển thị | 1×1 | Tên + "Mở/Đóng" có màu cảnh báo |
| Trong nhà | hiển thị | 2×1 | 1–4 cảm biến trong phòng gộp một thẻ (nhiệt độ, độ ẩm…) |
| Thời tiết ngoài trời | hiển thị | 2×1 | Nhiệt độ, biểu tượng, cao/thấp; ở cỡ ≥ 3×2 thêm mưa vài giờ tới, độ ẩm, gió |
| Giờ và lịch | hiển thị | 2×1 | Giờ, thứ, ngày dương lịch và **ngày âm lịch** (mọi cỡ); ở cỡ ≥ 3×1 thêm tháng âm, năm can chi, đánh dấu mùng 1 / rằm |
| Hệ thống | hiển thị | 2×1 | Wi-Fi, CPU, RAM, nhiệt độ chip, fps camera |
| Tự động | bấm | 2×2 | Danh sách quy tắc Tự động; chạm để bật/tắt từng quy tắc |
| Camera phụ | hiển thị + bấm | 2×2 | Ảnh chụp kênh khác của đầu thu, làm mới mỗi 30 s; chạm = chuyển camera chính sang kênh đó |

## Các giai đoạn

### Giai đoạn 1 — Lưới, mẫu bố cục, thẻ camera

> Đã code ở v0.7.44 (`src/grid.rs`, thẻ "Màn hình 7"" ở trang Hệ thống). Chưa build, chưa kiểm bằng bộ mô phỏng
> trên thiết bị. Đường video vào thẻ camera tạm dùng `scale_i420` có stride; giai đoạn 5 của P4_7INCH_PLAN thay sau.

**Việc làm:**
- Trong `src/ui.rs`, khi màn rộng ≥ 1024 thì vẽ theo lưới thay cho giao diện cũ.
- Bố cục gồm mẫu đã chọn và danh sách thẻ theo ô. Đọc từ NVS lúc khởi động và khi web lưu.
- Thẻ camera vẽ video 640×360 không phóng. Chạm vào thẻ thì video phủ cả màn (dùng đường phóng của
  plans/P4_7INCH_PLAN.md giai đoạn 5; trong bộ mô phỏng dùng ảnh tĩnh). Chạm lần nữa quay lại lưới.
- Ô chưa gán thẻ thì để trống, viền mờ.
- Trang web, mục mới "Màn hình 7"":
  - chọn mẫu A–D, mỗi mẫu có hình xem trước;
  - "Lưu" áp dụng ngay;
  - nút "Xem trước" vẽ cỡ 1024×600 bằng bộ mô phỏng của firmware, giống hệt màn thật.

**Cách kiểm tra:**
- Trên bản S3, bộ mô phỏng vẽ được cả 4 mẫu ở cỡ 1024×600, ảnh khớp hình phác ở mục "Mẫu bố cục".
- Ảnh màn 240 và 480 giống hệt v0.7.42.
- File firmware S3 tăng ≤ 400 KB.

### Giai đoạn 2 — Thẻ nút và thẻ cảm biến (widget đang có)

> Đã code ở v0.7.44. Chưa build, chưa kiểm. Thẻ đã gán: bấm vào ô để đổi loại hoặc chọn "Để trống" để gỡ (một hộp
> thoại thay cho hai nút đổi / gỡ).

**Việc làm:**
- Các thẻ: công tắc, rèm / cửa cuốn, nhóm nút, cảm biến, cửa / chuyển động, trong nhà. Dữ liệu và lệnh đi qua widget
  như thanh nút hiện tại, nên Tuya, Zigbee, Telegram, Tự động, Apple Home không phải sửa.
- Trên trang web, mỗi ô trống có nút "+". Bấm vào thì chọn loại thẻ, chỉ hiện những loại vừa cỡ ô, rồi chọn widget
  cho thẻ. Thẻ đã gán có nút đổi và nút gỡ.
- Thẻ bấm: chạm vào thì thẻ sáng lên ngay, rồi đổi màu theo trạng thái thật khi thiết bị báo về. Widget mất kết nối
  thì thẻ xám, có chữ "Mất kết nối" như thanh nút hiện tại.

**Cách kiểm tra:**
- Trong bộ mô phỏng: đặt đủ 6 loại thẻ vào mẫu A, ảnh hiện đúng tên và trạng thái.
- Chạm mô phỏng vào thẻ công tắc thì thiết bị thật bật/tắt.
- Xoá một widget trên web thì thẻ của nó hiện "Chưa gán".

### Giai đoạn 3 — Thẻ giờ và lịch, thẻ hệ thống

> Đã code ở v0.7.44 (`src/lunar.rs`). Bản Python của thuật toán khớp lịch Việt Nam ở 6 ngày thử (Tết 2025, 2026,
> 2027; 1/6 nhuận và 1/7 năm 2025; 5/5 năm 2023). Chưa build trên thiết bị.

**Việc làm:**
- Thẻ giờ và lịch: giờ theo đồng hồ mạng (SNTP đang có), thứ, ngày dương lịch và ngày âm lịch ở mọi cỡ thẻ. Cỡ ≥ 3×1
  thêm tháng âm (có "nhuận"), năm can chi, và đánh dấu ngày mùng 1, ngày rằm. Âm lịch tính ngay trên máy theo múi
  giờ Việt Nam (UTC+7), không cần mạng, không gọi dịch vụ ngoài. Chưa có giờ mạng thì hiện "--:--".
- Thẻ hệ thống: Wi-Fi (dBm), CPU hai lõi, RAM, nhiệt độ chip, fps camera. Lấy từ phần đo đang có (`src/sysmon.rs`),
  vẽ lại mỗi 5 giây.

**Cách kiểm tra:**
- Ngày âm lịch đúng với lịch Việt Nam ở 5 ngày thử, gồm mùng 1 Tết 2027 và một ngày trong tháng nhuận gần nhất.
- Giờ đổi đúng phút.
- Số trên thẻ hệ thống khớp mục "Chẩn đoán".

### Giai đoạn 4 — Thẻ thời tiết ngoài trời

> Đã code ở v0.7.44 (`src/weather.rs`). Chưa build, chưa đo heap khi hỏi thời tiết.

**Việc làm:**
- Trang web thêm ô nhập vĩ độ / kinh độ, kèm ghi chú dữ liệu gửi tới Open-Meteo.
- Firmware hỏi Open-Meteo mỗi 30 phút, lấy:
  - nhiệt độ hiện tại, mã thời tiết, độ ẩm, gió;
  - cao/thấp hôm nay;
  - khả năng mưa 6 giờ tới.

  Lỗi mạng thì thử lại sau 5 phút, giữ số cũ, hiện "cập nhật lúc …".
- Một bộ biểu tượng thời tiết nhỏ vẽ sẵn trong firmware: nắng, nắng có mây, mây, mưa, mưa rào, giông, sương mù,
  ban đêm.
- Thẻ cỡ 2×1 chỉ hiện nhiệt độ, biểu tượng và cao/thấp. Cỡ ≥ 3×2 thêm mưa vài giờ tới, độ ẩm và gió.

**Cách kiểm tra:**
- Số trên thẻ khớp trang Open-Meteo cho cùng toạ độ (chênh ≤ 1 °C).
- Rút mạng 1 giờ: thẻ vẫn hiện số cũ và giờ cập nhật. Có mạng lại thì tự cập nhật trong ≤ 5 phút.
- heap_int_min không giảm quá 8 KB trong lúc hỏi thời tiết.

### Giai đoạn 5 — 👤 Người làm: chạy trên bo P4 thật

**Việc làm:**
- Nạp bản P4 (cần xong giai đoạn 1–5 của plans/P4_7INCH_PLAN.md).
- Chọn mẫu A, gán thẻ, dùng thử 1 ngày.
- Ghi lại thẻ nào chữ nhỏ quá, màu khó nhìn, hay bấm trượt.

**Cách kiểm tra:**
- Thẻ camera ≥ 20 khung/giây (mục "Chẩn đoán").
- Chạm thẻ công tắc phản hồi ≤ 100 ms.
- Đứng cách 2 m đọc được giờ, nhiệt độ, trạng thái nút.
- Danh sách góp ý gửi lại để chỉnh.

### Giai đoạn 6 — Thẻ Tự động và thẻ camera phụ

> Phần chạy được trên S3 đã code ở v0.7.44: thẻ Tự động, thẻ camera phụ hiện số kênh và chạm để đổi kênh chính.
> Ảnh chụp giải mã JPEG phần cứng chờ bo P4.

**Việc làm:**
- Thẻ Tự động: liệt kê các quy tắc trong `src/rules.rs`. Chạm vào một quy tắc thì bật/tắt nó, lưu như khi bật/tắt
  trên trang web.
- Thẻ camera phụ:
  - lấy ảnh chụp JPEG của một kênh khác từ đầu thu (`src/nvr.rs` đã có chức năng chụp ảnh);
  - giải mã bằng bộ giải mã JPEG phần cứng của P4, không đụng bộ giải mã H.264 đang chạy;
  - làm mới mỗi 30 giây; chạm vào thì camera chính chuyển sang kênh đó.

  Trên bản S3 (bộ mô phỏng) thẻ này chỉ hiện khung chữ "Camera phụ".

**Cách kiểm tra:**
- Tắt một quy tắc trên màn thì trang web hiện quy tắc đó đã tắt.
- Thẻ camera phụ đổi ảnh mỗi 30 giây.
- Video chính không giật khi thẻ camera phụ làm mới: fps không giảm quá 1.
- Chạm thẻ camera phụ thì camera chính đổi kênh trong ≤ 3 giây.

## Rủi ro / câu hỏi còn mở

- Âm lịch: thuật toán của Hồ Ngọc Đức là chuẩn hay dùng. Cần kiểm kỹ các tháng nhuận.
- Giới hạn 12 widget có thể chật khi màn 7" có nhiều ô. Nâng giới hạn thì phải đo lại vòng hỏi Tuya và kích thước
  chuỗi NVS. Để sau giai đoạn 5.
- Mẫu C không có camera: nên ngừng kéo luồng như cài đặt "ẩn camera" đang có, để đỡ nóng.
- Nếu bo thật là màn dọc (800×1280) thì phải thiết kế lại cả 4 mẫu. Biết ở giai đoạn 0 của plans/P4_7INCH_PLAN.md.
