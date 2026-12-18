# Plan In file qua mạng LAN

## Mục tiêu

Trên trang web của panel có trang **"In"**: chọn file PDF hoặc ảnh → trang tự hiện thông tin file (tên, dung lượng,
số trang, số tờ giấy) → chọn **1 mặt / 2 mặt** → bấm **In** là panel gửi sang máy in trong mạng nhà. Đo bằng: chọn
1 file PDF 5 trang trên điện thoại, chọn 2 mặt → trang báo "5 trang, 3 tờ", máy in ra 3 tờ in 2 mặt, trang web báo
"Máy in đã nhận" kèm số job; file sai định dạng / máy in tắt thì báo lỗi rõ bằng tiếng Việt.

Máy in nhà: **HP LaserJet Pro M404dn** (có mạng LAN, AirPrint / IPP, in 2 mặt tự động, nhận PDF và JPEG trực tiếp)
→ hợp với cách làm dưới đây.

## Cách làm (đã phân tích)

- **Trình duyệt không tự gửi thẳng được sang máy in**: trình duyệt không mở được TCP 9100, còn gọi IPP (HTTP cổng 631)
  sang máy in thì bị chặn CORS. Nên phải đi qua panel: trình duyệt tải file lên panel, panel chuyển tiếp sang máy in.
- **Panel không đọc/vẽ được PDF hay Word**: panel chỉ là "ống dẫn". Máy in phải tự hiểu file. Vì vậy dùng **IPP**
  (chuẩn của AirPrint / IPP Everywhere, hầu hết máy in mạng đời 2015 trở lại đây có): panel hỏi máy in nhận định dạng
  nào (PDF, JPEG, PWG…) rồi gửi lệnh in kèm file. Gửi kiểu "raw" cổng 9100 chỉ làm phương án dự phòng cho máy in
  nhận PDF trực tiếp (nhiều máy chỉ nhận PCL/PostScript ở cổng này → in ra chữ rác).
- **Không lưu file trên panel**: đọc từng khúc 4 KB từ trình duyệt và ghi ngay sang máy in (giống cách cập nhật
  firmware đang làm ở `src/web.rs`), nên file lớn vẫn được, không tốn RAM/flash.
- **Ảnh PNG / ảnh chụp điện thoại**: nhiều máy chỉ nhận JPEG; trình duyệt tự đổi PNG/HEIC-đã-giải-mã sang JPEG trước
  khi tải lên nếu máy in không nhận PNG. Word/Excel: không hỗ trợ, báo "Hãy lưu thành PDF rồi in".

## Ràng buộc chung

- Không ảnh hưởng camera, Tuya, Zigbee, Apple Home đang chạy; tính năng tắt khi chưa cài máy in.
- Sửa ít nhất có thể, dùng lại thứ đã có: luồng đọc body của OTA, `src/http.rs` cho kết nối HTTP, mDNS đang bật ở
  `src/net.rs`, NVS `app/…` cho cài đặt, đăng nhập/phiên hiện có cho API mới.
- Không thêm thư viện ngoài; mã hoá IPP tự viết (định dạng nhị phân đơn giản).
- Không polling: trạng thái máy in chỉ hỏi khi mở trang "In" và sau mỗi lần in.
- Chữ trên giao diện tiếng Việt, theo skill `ui-design-system` và phong cách sẵn có của `src/web/index.html`.

## Không làm

- Vẽ/chuyển PDF, Word, Excel trên panel (không đủ sức) — chỉ chuyển tiếp file.
- Tuỳ chọn in khác ngoài 1 mặt / 2 mặt (số bản, chọn trang, khổ giấy, hướng giấy): theo mặc định của máy in.
- Theo dõi job tới lúc in xong / hàng đợi in / huỷ job; chỉ báo "máy in đã nhận".
- In từ màn hình cảm ứng của panel, in tự động theo kịch bản, in qua Telegram.
- Nhiều máy in cùng lúc (chỉ 1 máy in đã chọn), IPPS (IPP có TLS), máy in USB cắm vào panel.

## Các giai đoạn

### 1. Firmware: cài máy in + hỏi thông tin máy in

**Việc làm**
- Module mới `src/printer.rs`: lưu địa chỉ máy in (IP / tên mDNS, cổng mặc định 631, đường dẫn mặc định
  `/ipp/print`) trong NVS `app/printer`.
- Hàm hỏi máy in (IPP Get-Printer-Attributes): trả tên máy, trạng thái (sẵn sàng / đang in / lỗi + lý do như hết
  giấy, kẹt giấy), danh sách định dạng nhận được, máy có in 2 mặt không (`sides-supported`) và mặc định của máy.
- API: `GET /api/printer` (cài đặt + kết quả hỏi máy in ngay lúc gọi, lỗi kết nối ghi rõ), `POST /api/printer`
  (lưu địa chỉ, trả luôn kết quả hỏi thử). Cần đăng nhập như các API khác. Tăng `max_uri_handlers` nếu thiếu
  (hiện dùng 47/52).

**Cách kiểm tra**
- `cargo build` qua.
- Unit test phần mã hoá/giải mã IPP (chạy trên máy tính) với một gói trả lời mẫu của máy in thật hoặc của
  `ippeveprinter` (CUPS) → đọc đúng tên, trạng thái, định dạng.

### 2. Firmware: lệnh in (chuyển tiếp file)

**Việc làm**
- API `POST /api/print?name=<tên file>&type=<mime>&sides=1|2`: body là file; `sides=2` = 2 mặt lật cạnh dài
  (gửi kèm lệnh in), máy in không có 2 mặt thì trả lỗi 400. Panel mở kết nối tới máy in, gửi lệnh IPP
  Print-Job (độ dài = phần đầu IPP + kích thước file từ trình duyệt), rồi chép từng khúc 4 KB từ trình duyệt sang máy in.
- Từ chối trước khi nhận file: chưa cài máy in, đang có lần in khác (chỉ 1 lần in một lúc), định dạng máy in không
  nhận, file > 50 MB.
- Trả về số job hoặc lỗi của máy in dịch sang tiếng Việt (định dạng không hỗ trợ, máy in bận, hết giấy…).
- Dự phòng cổng 9100: nếu địa chỉ cài là `…:9100` thì gửi file thô, không có bước hỏi định dạng.
- Ghi 1 dòng `print:` vào log thiết bị mỗi lần in (tên file, kích thước, kết quả). Giữ 10 lần in gần nhất trong RAM,
  trả trong `GET /api/printer`.

**Cách kiểm tra**
- `cargo build` qua; unit test phần đầu lệnh Print-Job khớp gói mẫu.
- (Sau giai đoạn 5) `curl --data-binary @a.pdf "http://nvr-panel.local/api/print?name=a.pdf&type=application/pdf"`
  → máy in ra giấy, trả về số job.

### 3. Firmware: tìm máy in trong mạng

**Việc làm**
- API `POST /api/printer/find`: dò mDNS `_ipp._tcp` khoảng 3 giây (dùng mDNS sẵn có), trả danh sách tên máy + địa chỉ
  + đường dẫn in (lấy từ bản ghi TXT `rp`).

**Cách kiểm tra**
- `cargo build` qua; (sau giai đoạn 5) bấm "Tìm máy in" thấy máy in trong nhà.

### 4. Web: trang "In"

**Việc làm**
- Thêm mục "In" vào thanh điều hướng (icon máy in) và trang `p-print` trong `src/web/index.html`.
- Chưa cài máy in: thẻ hướng dẫn + nút "Tìm máy in" (danh sách để bấm chọn) + ô nhập địa chỉ tay + "Lưu".
- Đã cài: dòng trạng thái máy in (tên, sẵn sàng / lỗi), nút lớn **"Chọn tệp để in"**.
- Chọn file xong **chưa in**, hiện thẻ thông tin do trình duyệt tự đọc (không gửi gì lên panel): tên, loại, dung
  lượng, **số trang** (PDF: đọc số trang trong file, kể cả PDF nén bằng bộ giải nén sẵn có của trình duyệt; ảnh = 1
  trang; không đọc được thì ghi "Không rõ số trang"), **số tờ giấy** theo lựa chọn mặt in, ảnh xem trước nhỏ nếu là ảnh.
- Lựa chọn **1 mặt / 2 mặt** (chỉ hiện khi máy in có 2 mặt; mặc định theo máy in; nhớ lựa chọn lần trước trên
  trình duyệt). Nút **"In"** + nút "Chọn file khác". Bấm In mới tải lên, có thanh tiến trình; xong hiện "Máy in đã
  nhận (job N)" hoặc lỗi.
- Ảnh PNG mà máy in không nhận PNG nhưng nhận JPEG: trình duyệt đổi sang JPEG trước khi gửi. File không phải PDF/ảnh:
  báo "Hãy lưu thành PDF rồi in", không gửi.
- Danh sách 10 lần in gần nhất (tên file, số trang, 1/2 mặt, giờ, kết quả); nút "Đổi máy in".
- Đủ trạng thái đang tải / trống / lỗi; nút bị khoá khi đang gửi; vùng chạm ≥ 44 px, tương phản ≥ 4,5:1.
- README: thêm mục "In qua mạng LAN" (cách dùng + API).

**Cách kiểm tra**
- Mở `index.html` với API giả (như cách các lần sửa UI trước), chụp màn hình trang "In" ở 4 trạng thái (chưa cài,
  sẵn sàng, đã chọn file có số trang + 1/2 mặt, đang in / lỗi) trên desktop và điện thoại, lưu `.ui-review/`.
- Chọn thử 3 file PDF mẫu (PDF thường, PDF nén kiểu mới, PDF hỏng) → số trang đúng / "Không rõ số trang".

### 5. 👤 Người làm: build, nạp firmware, thử với máy in thật

**Việc làm**
- Build + nạp (hoặc OTA) bản mới, vào trang "In", tìm và chọn máy in.
- In thử: PDF 1 trang, PDF 20+ trang (~10 MB) chọn 2 mặt, ảnh JPG chụp điện thoại, ảnh PNG, file .docx (phải báo
  lỗi), tắt máy in rồi in (phải báo lỗi), in khi đang xem camera trên panel.

**Cách kiểm tra**
- Đủ trang, không chữ rác; camera và nút bấm trên panel vẫn chạy trong lúc in; báo lỗi đúng ở 2 ca lỗi.

## Rủi ro / câu hỏi còn mở

- M404dn phải bật IPP / AirPrint trong trang quản trị của máy in (mặc định đang bật); nếu đã tắt thì vào trang máy in
  bật lại, hoặc dùng dự phòng cổng 9100 (M404dn nhận PDF thô ở cổng này, nhưng không chọn được 2 mặt).
- Số trang do trình duyệt đếm có thể sai với PDF lạ / bị hỏng → chỉ để xem, không chặn in.
- Trong lúc tải file lên, máy chủ web của panel bận với yêu cầu đó (giống lúc cập nhật firmware): trang web có thể
  chậm vài giây với file lớn; camera/màn hình không bị ảnh hưởng vì chạy tác vụ riêng.
- Một số máy in bắt buộc IPPS (có TLS) hoặc đường dẫn khác `/ipp/print` → giai đoạn 3 lấy đường dẫn từ mDNS; IPPS
  không làm trong plan này.
- Máy in ngủ sâu có thể trả lời chậm lần đầu → chờ tối đa 20 s trước khi báo lỗi.
