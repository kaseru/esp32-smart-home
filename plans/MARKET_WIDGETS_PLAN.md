# Plan thẻ tỷ giá, chứng khoán và chất lượng không khí cho màn 7"

> Viết ngày 23/12/2026, đọc ở commit `8b32291` (v0.8.2, nhánh `camera-thumbs`). Trạng thái: **xong giai đoạn 1–4 trong code (v0.8.3), chưa nạp lên panel; còn giai đoạn 5**.
> Người dùng chốt ngày 23/12/2026: mặc định USD và VN-Index, đổi được trên trang web; có chất lượng không khí; bỏ các gợi ý khác.

## Mục tiêu

Trên trang web, người dùng đặt được thẻ **Tỷ giá** và thẻ **Chứng khoán** vào ô bất kỳ của màn 7", tự chọn ngoại tệ, chỉ số và
mã cổ phiếu. Thẻ hiện giá và mức tăng giảm; chạm vào thì mở trang chi tiết toàn màn có biểu đồ. Thẻ thời tiết hiện thêm chất lượng không khí ngoài trời.

Đo bằng:
- Tỷ giá trùng bảng của Vietcombank; giá chứng khoán trong phiên trễ không quá 3 phút so với bảng giá VPS.
- AQI và PM2.5 trùng số Open-Meteo trả về cho cùng toạ độ, cùng giờ.
- Mất mạng hoặc nguồn lỗi: thẻ vẫn hiện số cũ kèm giờ cập nhật, không hiện số sai.
- CPU trung bình tăng ≤ 1 điểm % một nhân so với v0.8.2; camera giữ 15 khung/giây.

## Đã kiểm (23/12/2026, gọi thử từ máy tính, TLS 1.2, tên client như của ESP32)

| Dữ liệu | Nguồn | Kết quả |
|---|---|---|
| Tỷ giá | Vietcombank, JSON theo ngày | 20 ngoại tệ (mua tiền mặt, mua chuyển khoản, bán), 5 KB; hỏi được ngày trước để tính tăng giảm |
| Tỷ giá, dự phòng | Vietcombank, XML | 2,5 KB; ghi rõ "chỉ 1 lần mỗi 5 phút", không có ngày trước |
| Giá cổ phiếu | VPS | nhiều mã trong một lần hỏi; có giá, tham chiếu, trần, sàn; khoảng 1 KB mỗi mã |
| Chỉ số VN-Index, VN30, HNX, UPCoM | VPS | cả 4 trong một lần hỏi, 1,2 KB |
| Lịch sử để vẽ biểu đồ, dự phòng giá | VNDirect | 45 ngày của một mã khoảng 2 KB; mã sai thì trả danh sách rỗng |
| Chất lượng không khí | Open-Meteo (mô hình CAMS) | AQI thang Mỹ và PM2.5 hiện tại, kèm AQI từng giờ trong ngày; khoảng 1 KB |

- Chất lượng không khí là **số tính từ mô hình**, ô tính ở Việt Nam rộng khoảng 40 km, không phải số đo của trạm gần nhà.
- Không nguồn nào cần khoá hay tài khoản. Yahoo Finance từ chối (429) nên không dùng.
- **Trừ bản XML và Open-Meteo, đây là các địa chỉ không có tài liệu công khai**, có thể đổi hoặc chặn bất cứ lúc nào. Vì vậy phải có nguồn dự phòng.
- Khe firmware P4 còn trống 2.162.800 byte (khe 7.798.784, bản v0.8.2 5.635.984).

## Ràng buộc chung

- Ưu tiên tiết kiệm CPU, rồi RAM trong, rồi PSRAM. Dùng lại cách làm của `src/weather.rs`: HTTPS có kiểm chứng chỉ, giữ số cũ khi
  lỗi, chỉ hỏi khi bố cục có thẻ. Tỷ giá và chứng khoán chung **một** tác vụ nền, các lần hỏi nối tiếp nhau.
- Nhịp hỏi:
  - Tỷ giá: 30 phút một lần từ 8:00 đến 17:00, ngoài giờ đó 3 giờ một lần.
  - Chứng khoán: 3 phút một lần từ 9:00 đến 15:00, thứ Hai đến thứ Sáu, nghỉ 11:30–13:00. Hỏi thêm một lần lúc 15:10 để lấy giá đóng cửa.
    Màn đang tắt ban đêm thì không hỏi.
  - Lịch sử: mỗi mã một lần mỗi ngày.
  - Lỗi: thử lại sau 5 phút, lỗi liên tiếp thì giãn dần tới 1 giờ.
  - Chất lượng không khí: 1 giờ một lần, chỉ khi bố cục có thẻ thời tiết và đã nhập toạ độ. Lỗi thì thời tiết vẫn chạy bình thường.
- Tối đa 6 ngoại tệ và 10 mã (gồm cả chỉ số) cho toàn màn.
- Danh sách ngoại tệ và mã đặt riêng cho từng thẻ, sửa trên trang web ở chỗ chọn thẻ của ô: thêm, xoá, đổi thứ tự. Bấm lưu là màn đổi
  ngay, không khởi động lại, không phải nạp lại firmware. Danh sách để trống thì dùng mặc định USD / VN-Index.
- Chỉ vẽ lại thẻ khi số đổi. Không chữ chạy, không tự lật trang.
- Màu chứng khoán theo thói quen Việt Nam: xanh lá tăng, đỏ giảm, vàng đứng giá, tím trần, xanh lơ sàn. Luôn kèm mũi tên và dấu +/−.
  Các màu này không đổi theo tông và phải đạt tương phản ≥ 4,5:1 ở mọi kiểu × nền × tông.
- Thẻ vẽ bằng khung chung của 16 kiểu và giao diện "Nguyên bản", không viết riêng cho từng kiểu.
- Trang web ghi rõ mã đã chọn được gửi tới VPS và VNDirect. Repo công khai: không đưa danh sách mã thật của người dùng vào code hay dữ liệu mẫu.
- Bố cục đã lưu của người dùng phải đọc được như cũ. Thử trên panel thì lưu lại cấu hình trước, trả lại sau.

## Không làm

- Không đặt lệnh, không đăng nhập tài khoản chứng khoán, không khuyến nghị mua bán.
- Không giá từng giây, không sổ lệnh, không chứng khoán nước ngoài, không tiền số.
- Không thêm máy chủ trung gian; panel hỏi thẳng nguồn.
- Không đổi mẫu bố cục A / E / F, không thêm trang lưới thứ hai.
- Không lấy số từ trạm đo (AQICN, IQAir), không ghép cảm biến bụi trong nhà.
- Không làm các gợi ý đã bị loại: thẻ "Rời nhà", kịch bản theo mưa / mặt trời / giá, bản tin sáng, ngày giỗ, giá vàng, tiền điện.
- Không thêm các phần này cho màn 1.54" và 3.5".

## Các giai đoạn

### Giai đoạn 1: thẻ Tỷ giá
**Việc làm**: thêm loại thẻ Tỷ giá, đi trọn từ lấy số, vẽ thẻ đến chọn ngoại tệ trên trang web. Mặc định là USD.
- Ô 1×1: một ngoại tệ, giá bán và mức đổi so với ngày làm việc trước.
- Ô 1×2, 2×1: tối đa 3 ngoại tệ, có giá bán. Ô từ 2×2: tối đa 6, có thêm giá mua.
- Trên web chọn ngoại tệ từ danh sách 20 loại Vietcombank có, không phải gõ mã.
- Người dùng chọn giá mua là tiền mặt hay chuyển khoản.
- Bản JSON lỗi thì chuyển sang XML và ẩn mức đổi.

**Cách kiểm tra**:
- Trình vẽ thử `tools/gridsim`: ảnh mọi cỡ ô ở "Nguyên bản" và 16 kiểu, đủ trạng thái đang lấy / có số / số cũ / lỗi. Không thiếu chữ, không
  tràn ô, tương phản đạt.
- Đưa dữ liệu mẫu ngày thường, cuối tuần, thiếu một ngoại tệ và trả lời hỏng: không treo, không hiện số 0.
- Chụp trang web ở cỡ máy tính và điện thoại; thêm, xoá, đổi thứ tự rồi lưu: tải lại trang vẫn đúng, ảnh xem trước
  đổi theo.

### Giai đoạn 2: thẻ Chứng khoán
**Việc làm**: thêm loại thẻ Chứng khoán. Mặc định là VN-Index.
- Ô 1×1: một mã, giá, % đổi. Ô 1×2, 2×1: tối đa 3 mã. Ô từ 2×2: tối đa 6 mã, hoặc 1 mã kèm biểu đồ 30 phiên.
- Trên web chọn chỉ số từ danh sách, cổ phiếu thì gõ mã rồi bấm thêm; mã không có thật thì báo ngay, không cho lưu.
- % đổi tính theo giá tham chiếu, không theo giá đóng cửa hôm trước, để không sai vào ngày chia cổ tức.
- Ngoài phiên thì ghi "Đóng cửa" kèm ngày. VPS lỗi thì lấy từ VNDirect.

**Cách kiểm tra**:
- Như giai đoạn 1, thêm dữ liệu mẫu tăng / giảm / đứng giá / trần / sàn / chưa khớp lệnh / ngày lễ.
- Giả giờ máy lần lượt 8:59, 9:01, 11:31, 13:01, 15:10 và thứ Bảy: số lần hỏi đúng nhịp.
- Chặn VPS: thẻ vẫn có giá từ VNDirect.

### Giai đoạn 3: trang chi tiết toàn màn
**Việc làm**: chạm một trong hai thẻ thì mở trang toàn màn có hai mục Chứng khoán và Tỷ giá, dùng khung trang của `src/detail.rs` (nút đóng, tự
đóng sau 2 phút).
- Chứng khoán: danh sách mã bên trái; bên phải là biểu đồ 30 phiên, giá cao, thấp, tham chiếu của mã đang chọn.
- Tỷ giá: bảng mua tiền mặt, mua chuyển khoản, bán.
- Cả hai ghi nguồn và giờ cập nhật.

**Cách kiểm tra**: trình vẽ thử chạm từng dòng, từng mục, nút đóng: đúng lệnh. Biểu đồ của một mã so với biểu đồ ngày của VNDirect: cùng hình dạng, cùng
giá đầu và cuối.

### Giai đoạn 4: chất lượng không khí trên thẻ thời tiết
**Việc làm**: lấy AQI và PM2.5 theo toạ độ nhà đã nhập, hiện trong thẻ thời tiết đang có, không thêm loại thẻ mới.
- Ô 2×1: chỉ số AQI kèm màu, đặt ở chỗ không đè nhiệt độ, mô tả trời và cao / thấp. Ô lớn hơn: thêm chữ mức độ và PM2.5.
- Sáu mức theo thang Mỹ: Tốt (đến 50), Trung bình (đến 100), Kém (đến 150), Xấu (đến 200), Rất xấu (đến 300), Nguy hại (trên 300). Luôn có số đi kèm màu.
- Trang thời tiết toàn màn: AQI, PM2.5 hiện tại và AQI các giờ còn lại trong ngày, ghi rõ "dự báo, nguồn CAMS qua Open-Meteo".
- Số cũ hơn 3 giờ hoặc chưa có thì ẩn phần này, thẻ thời tiết trông như hiện nay. Không lưu vào flash.
- Trang web ghi thêm: toạ độ cũng được dùng để hỏi chất lượng không khí.

**Cách kiểm tra**:
- Trình vẽ thử: ảnh thẻ thời tiết ở mọi cỡ, "Nguyên bản" và 16 kiểu, với AQI 35, 153, 320 và không có số. Không chữ nào đè nhau, tương phản ≥ 4,5:1.
- Dữ liệu mẫu bị thiếu giá trị hoặc hỏng: phần không khí ẩn đi, thời tiết vẫn đúng.
- So số trên thẻ với trả lời của Open-Meteo gọi từ máy tính cùng giờ, cùng toạ độ.

### Giai đoạn 5: 👤 Người làm: nạp lên domus.local và xem một ngày giao dịch
**Việc làm**: nạp bản P4, đặt hai thẻ vào bố cục (gộp ô nếu cần chỗ), để chạy 24 giờ có một phiên giao dịch. Thử đổi ngoại tệ
và mã trên trang web.
**Cách kiểm tra**:
- Đổi danh sách trên web: màn đổi trong ≤ 2 giây, số của mã mới hiện trong ≤ 15 giây; khởi động lại vẫn giữ.
- Cỡ firmware trên máy khớp file vừa nạp, để chắc máy không tự quay về bản cũ.
- So giá với bảng VPS lúc 9:30, 11:00, 14:00 và sau 15:10; so tỷ giá với trang Vietcombank.
- Thẻ thời tiết có AQI, nhìn từ xa 2 m vẫn đọc được.
- CPU, khung hình camera đạt mục tiêu. RAM trong và PSRAM trống sau 24 giờ lệch < 20 KB so với giờ đầu. Không có tin "Panel bị kẹt".
- Tắt Internet 10 phút: thẻ hiện số cũ kèm giờ; có mạng lại thì tự cập nhật.

## Kết quả giai đoạn 1–4 (23/12/2026, v0.8.3)

- `gridsim market`: 87 phép kiểm đạt (đọc dữ liệu thiếu / hỏng, nhịp hỏi theo giờ, nguồn lỗi, mã không có thật). `gridsim market live`
  hỏi nguồn thật từ máy tính: đạt lúc 18:06.
- `gridsim check`: 78.945 cặp màu đều ≥ 4,5:1, không thiếu chữ, chạm mở trang / đổi mục / chọn dòng / đóng đúng ở "Nguyên bản" và 16 kiểu.
- Trang web thử với thiết bị giả trên Chromium (1440, 390, 2560, nền tối): thêm, bỏ, đổi thứ tự, mã sai, quá giới hạn, gộp / tách ô, lưu.
- Cỡ bản: P4 5.778.224 / 7.798.784 byte (thêm 142.240 so với v0.8.2); S3 5.468.592 / 6.291.456 byte.
- Khác plan: ô 2 cột có hàng "VN-Index" thì bỏ mũi tên (còn màu và dấu +/−) và phần lẻ của số từ 1.000 trở lên, vì không đủ chỗ.
  Thẻ thời tiết 3×2 ở 16 kiểu chỉ có AQI và mức độ; PM2.5 nằm ở ô 2×2 trở lên dạng cao và trang chi tiết.
- **Chưa đo trên panel**: CPU, RAM, thời gian bắt tay HTTPS, camera 15 khung/giây. Để ở giai đoạn 5.

## Rủi ro

- Nguồn chứng khoán đổi hoặc chặn: có nguồn dự phòng; cả hai cùng hỏng thì thẻ hiện số cũ và phải ra bản mới.
- Chưa đo CPU của các lần bắt tay HTTPS trên P4. Vượt mục tiêu thì giãn nhịp chứng khoán từ 3 lên 5 phút.
- Chưa thử lịch nghỉ lễ: ngày lễ panel vẫn hỏi theo nhịp, thẻ hiện ngày của phiên cuối.
- AQI có thể lệch đáng kể so với trạm gần nhà. Cần số sát hơn thì mua cảm biến bụi đặt tại nhà, làm ở plan khác.
