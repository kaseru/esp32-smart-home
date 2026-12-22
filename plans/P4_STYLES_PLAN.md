# Plan 16 kiểu giao diện cho màn 7"

> Viết ngày 22/12/2026, đọc ở commit `7d685c2` (v0.7.94). Trạng thái: **đủ 16 kiểu, chạy trên domus.local từ
> v0.7.96 (22/12/2026)**; còn lại phần chạy 24 giờ của giai đoạn 7. Ảnh mẫu, mã HTML và bảng màu:
> `~/Pictures/domus-demo/widget7-2026-12-22/` (nhóm A–E, `mau/` là các bản đổi màu, `spec.json` là số đo từng mẫu).

## Mục tiêu

Trên trang web, người dùng chọn 1 trong 16 kiểu cho màn 7": A1–A5, B1–B5, C2, C3, D1, D2, E2, E3. Với mỗi kiểu, chọn
tiếp **nền** (tối / sáng) và **tông màu** (màu gốc hoặc 8 tông). Bấm lưu là màn đổi ngay, không khởi động lại.

Đo bằng:
- Ảnh chụp màn thật so với ảnh mẫu của kiểu đó: cùng bố cục, cỡ chữ, màu; góc bo và hình tròn không còn bậc thang.
- Mọi tổ hợp kiểu × nền × tông: chữ tương phản ≥ 4,5:1, kiểm tự động lúc build.
- Bản P4 ≤ 6.000.000 byte (khe chứa 6.291.456).
- Đổi kiểu xong trong ≤ 1 giây; camera giữ 15 khung/giây; CPU trung bình tăng ≤ 2 điểm % một nhân so với v0.7.94.

## Đã tính (22/12/2026)

Chỗ trống: khe 6.291.456 − bản v0.7.94 5.284.464 = **1.006.992 byte**.

| Khoản | Để thô như hiện nay | Nén | Nén + gộp (chọn) | Cách có số |
|---|---|---|---|---|
| Phông 16 kiểu | 1.952 kB (69 bảng) | 477 kB | 339 kB (55 bảng) | dựng thật |
| Icon + thời tiết | 1.140 kB (8 bộ) | 256 kB | 202 kB (6 bộ) | dựng thật bằng 48 icon + 12 hình thời tiết mỗi bộ |
| Mã vẽ | 100–160 kB | như bên | 100–160 kB | ước từ mã đang có: ô lưới + trang chi tiết khoảng 105 kB |
| Màu, trang web | ~10 kB | như bên | ~10 kB | ước |
| **Tổng** | **~3,2 MB: không vừa** | ~0,87 MB | **~0,65–0,71 MB** | còn trống ~0,3 MB |

- PSRAM: chỉ giải nén kiểu đang dùng, 0,09–0,34 MB trên 27,8 MB đang trống. RAM trong: không đáng kể.
- CPU: ô vẽ lại khi nội dung đổi, riêng đồng hồ mỗi giây một lần. Chạy mã vẽ thật trên máy tính rồi quy đổi theo bước
  phóng camera đã đo trên P4 (~30 ms): đồng hồ hiện tại ~9 ms, kiểu thẻ ~11 ms, kiểu vòng cung ~24 ms mỗi giây. Nặng nhất
  thêm khoảng 1,5 % một nhân. Giai đoạn 2 đo lại trên bo.

## Ràng buộc chung

- Ưu tiên tiết kiệm CPU, rồi RAM trong, rồi PSRAM. Mã vẫn chạy từ flash.
- Phông và icon để dạng nén trong firmware, giải nén ra PSRAM khi khởi động hoặc đổi kiểu (chip có sẵn bộ giải nén trong ROM).
- Mỗi kiểu dùng tối đa 5 bảng chữ. Cỡ ≥ 34 px chỉ có chữ số và ký hiệu; giá trị là chữ thì dùng cỡ chữ trạng thái.
- Gộp icon: Tabler dùng chung bộ Lucide; Phosphor nét lấy từ lớp trên của Phosphor hai lớp. B1, B5, C3 vì vậy lệch nhẹ so
  với ảnh mẫu.
- Màu suy ra từ 1 công thức (vai trò màu + nền + tông). **Màu cảnh báo không đổi theo tông.** Tông gần màu cảnh báo thì
  tự lệch đi để "Bật" và "Mở" không trùng màu. C2, C3 nhiều màu: đổi tông là xoay cả bảng, trừ màu cảnh báo.
- Trạng thái luôn có chữ hoặc hình đi kèm, không chỉ bằng màu.
- Kiểu, nền, tông lưu chung chỗ với bố cục lưới; dữ liệu cũ chưa có thì giữ giao diện hiện tại.
- Bản S3 không kèm phông và icon mới, dung lượng và màn nhỏ giữ nguyên.
- Phông (OFL) và icon (MIT, ISC, Apache 2.0, CC BY 4.0) kèm file giấy phép; bộ Solar cần ghi tên tác giả trên trang web.

## Không làm

- Không đổi lưới, mẫu bố cục A / E / F, cách gộp ô, cách chạm.
- Không làm 9 mẫu bị loại (C1, C4, C5, D3, D4, D5, E1, E4, E5).
- Không cho tự nhập mã màu, tự ghép phông hay sửa từng ô.
- Không đổi bảng phân vùng flash, không đổi giao diện trang web ngoài phần chọn kiểu.
- Không tự đổi sáng / tối theo giờ (làm sau nếu người dùng muốn).

## Các giai đoạn

### Giai đoạn 1: nền vẽ
**Việc làm**: làm mịn góc bo, hình tròn, cung, đường chéo (`src/gfx.rs`); gom màu viết cứng trong lưới và trang chi tiết về bộ
màu theo vai trò; đóng gói phông, icon dạng nén và nạp ra PSRAM.
**Cách kiểm tra**: xem ảnh dựng thử trên web và ảnh chụp panel: giao diện như v0.7.94, chỉ khác mép đã mịn. Bản S3 1.54" và 3.5"
chụp lại, chỉ khác ở mép bo. Ghi dung lượng hai bản.

**Kết quả (v0.7.95, 22/12/2026)**: xong.
- So từng điểm ảnh với v0.7.94 bằng trình vẽ thử trên máy tính (`tools/gridsim`): 0,2–0,4 % điểm khác, đều nằm ở mép bo và mép hình.
- Bản P4 5.392.944 byte, **tăng 108.480**; bản S3 5.301.568 byte, tăng 14.560 và không mang theo phông, icon của kiểu mới.
- Phông và icon của A2 nén còn 51 kB, giải nén 190 KB PSRAM trong 15–55 ms.

### Giai đoạn 2: kiểu A2 trọn vẹn và phần chọn trên web
**Việc làm**: làm A2 cho đủ 13 loại thẻ, các cỡ ô (kể cả ô gộp), mọi trạng thái (mất kết nối, đang chạm, chưa gán, chưa có số liệu,
tên dài), trang lịch và trang thời tiết. Trang web có mục chọn kiểu, nền, tông, xem thử trước khi lưu.
**Cách kiểm tra**: ảnh chụp panel cạnh `A/2.png` và `mau/A2-*.png`. Đổi 2 nền × 9 tông, không tổ hợp nào dưới 4,5:1. Đo thời gian đổi
kiểu, CPU, khung hình camera trong 10 phút. **Chốt chặn**: mã của một kiểu trên 10 kB thì gọn lại trước khi làm tiếp.

**Kết quả (v0.7.95, 22/12/2026)**: xong, trừ chốt chặn dung lượng mã.
- 342 cặp chữ / nền (2 nền × 9 tông): không cặp nào dưới 4,5:1. Chạm thử từng nút trong trình vẽ thử: đúng lệnh ở cả giao diện cũ và A2.
- Đổi kiểu trên màn thật: 0,3–0,4 giây. Xem trước trên web: 0,7 giây.
- CPU và khung hình: A2 chạy 10 phút, nhân 0 31,9 %, nhân 1 51,4 %, camera 15,1 khung/giây, màn không mất khung nào. v0.7.94 đo cùng buổi trong
  1 phút: 32,7 %, 51,5 %, 15,1. Không thấy tăng.
- **Chốt chặn chưa đạt**: mã vẽ thẻ của A2 khoảng 25 kB, vì gồm đủ 13 loại thẻ ở mọi cỡ. Đầu giai đoạn 4 tách phần khung dùng chung ra
  trước, để mỗi kiểu thêm sau chỉ còn phần riêng dưới 10 kB. Khe còn trống 898 kB.
- Lỗi gặp khi cài: bản dựng có thể chết ngay lúc khởi động do ESP-IDF 5.5.7 (`components/idf_fixes/linker.lf`). Máy tự quay về bản cũ. Đã sửa,
  và `tools/build.sh` nay từ chối bản P4 nào còn dính.

### Giai đoạn 3: 👤 Người làm: xem A2 trên tường
**Việc làm**: xem ban ngày và ban đêm, đứng xa 2 m, bấm thử các ô, thử nền sáng.
**Cách kiểm tra**: nói rõ chỗ cần chỉnh; các kiểu sau theo cùng quy tắc.

**Kết quả (22/12/2026)**: người dùng duyệt A2. Sau đó thấy số giây đè lên giờ khi giờ có chữ số rộng (ví dụ 20:08); v0.7.96 chuyển
giây lên góc trên bên phải.

### Giai đoạn 4: nhóm thẻ (A4, B1, B3, C2, D2, E3)
**Việc làm**: thêm 6 kiểu trên khung của A2, mỗi kiểu có đồng hồ và cách báo trạng thái riêng.
**Cách kiểm tra**: như giai đoạn 2, cho từng kiểu. Ghi dung lượng sau mỗi kiểu.

### Giai đoạn 5: nhóm mảng liền và đường kẻ (A1, A3, B2, B5, C3, D1)
**Việc làm**: các ô cạnh nhau trông như một mảng. Khi đặt thẻ khác hoặc gộp ô, đường kẻ và mép cong vẫn khớp.
**Cách kiểm tra**: như giai đoạn 2, chụp thêm với mẫu bố cục A và E cùng một ô gộp.

### Giai đoạn 6: nhóm hình tròn (A5, B4, E2)
**Việc làm**: vòng cung và nút tròn. Mỗi giây chỉ vẽ phần vòng thay đổi.
**Cách kiểm tra**: như giai đoạn 2, thêm CPU so với A2: tăng ≤ 1 điểm % một nhân.

**Kết quả giai đoạn 4, 5, 6 (v0.7.96, 22/12/2026)**: xong.
- Khác với phần "Đã tính": phông và icon lưu dạng nét vẽ nén (`tools/genstyle.py`), máy tự dựng ra điểm ảnh khi nạp kiểu
  (`src/outline.rs`). Cả 16 kiểu tốn khoảng 197 kB thay vì 541 kB.
- Bản P4 5.615.824 byte, tăng 222.880 so với v0.7.95; khe còn trống 675.632. Bản S3 5.302.656 byte, không mang theo kiểu nào.
- 37.728 cặp chữ / nền của mọi kiểu × nền × tông: không cặp nào dưới 4,5:1. Không thiếu chữ cái nào. 170 lần chạm trong trình vẽ thử đúng lệnh.
- Phần CPU của việc vẽ, tính theo một nhân: A2 4,3–4,4 %; A4, A5, B4, C2, C3, D2, E2, E3 từ 4,6 đến 5,0 %. Chưa đo riêng A1, A3, B1, B2, B3, B5, D1.

### Giai đoạn 7: chạy thử dài
**Việc làm**: đổi lần lượt 16 kiểu trên panel, rồi để kiểu người dùng chọn chạy 24 giờ.
**Cách kiểm tra**: PSRAM trống sau 16 lần đổi lệch < 50 KB so với trước; không có tin "Panel bị kẹt"; `dsi` trong `/api/diag` không tăng khung mất.

**Kết quả (22/12/2026)**: đổi lần lượt 16 kiểu đạt; **chưa chạy đủ 24 giờ**.
- Nạp một kiểu 105–170 ms, chiếm 162–286 KB PSRAM; lưu trên web 0,03–0,39 giây. PSRAM trống sau 16 lần đổi lệch 8 KB.
- Không có tin "Panel bị kẹt", màn không mất khung nào, camera 15 khung/giây.

## Rủi ro

- Dung lượng: đã xử lý ngày 22/12/2026. Hai khe firmware của domus.local nới từ 6.291.456 lên 7.798.784 byte (nạp bảng phân vùng qua cáp), bản
  v0.7.97 còn trống 2.182.976 byte. Không còn vùng flash bỏ trống lớn nào để nới tiếp.
- Nền sáng hắt sáng trong phòng tối; độ sáng tự động của màn chỉ giảm được một phần.
- A1, B2, D1 nét rất mảnh, có thể khó đọc từ 2 m trên panel thật; khi đó tăng một bậc đậm.
