# Plan tự động hoá: lịch chạy và lắng nghe sự kiện

> Trạng thái (17/12/2026): giai đoạn 1–5 đã làm, v0.7.22 … v0.7.26 (build không lỗi, trang web chụp bằng dữ liệu
> giả). Còn giai đoạn 6: nạp lên panel và chạy thử thật.

> Đọc ở commit `72ab06d` (v0.7.21). Gateway Zigbee (`kaseru/esp32-zigbee-router`, commit `2a47d4c`) đã có sẵn
> "luật" đơn giản chạy trên gateway: nút bấm không dây / cảm biến cửa, nước, khói → bật, tắt, đảo một ổ cắm hay rèm
> Zigbee (tối đa 32, `POST /api/remote/action`). Plan này **không** làm lại phần đó.

## Mục tiêu

Trên panel S3 có trang **Tự động** để tạo kịch bản "khi … nếu … thì …" dùng chung cho mọi widget (Tuya và Zigbee):

- **Lịch chạy**: giờ cố định theo ngày trong tuần ("6:30 thứ 2–6 mở cửa cuốn", "23:00 hằng ngày tắt đèn sân").
- **Lắng nghe sự kiện**: widget đổi trạng thái ("cửa mở"), cảm biến số vượt ngưỡng ("nhiệt độ > 35°C"), mất / có lại
  kết nối Tuya, gateway, đầu thu.
- **Điều kiện**: khung giờ, trạng thái widget khác ("chỉ khi cửa cuốn đang đóng").
- **Hành động**: lệnh cho widget (mở/dừng/đóng/bật/tắt/đảo), gửi Telegram, chờ N phút rồi làm tiếp ("bật đèn, 5 phút
  sau tắt").

Đo bằng: lịch chạy lệch ≤ 2 s so với giờ đặt; sự kiện Zigbee → hành động ≤ 1 s, sự kiện Tuya ≤ 6 s (Tuya đang hỏi
trạng thái 5 s/lần); mỗi lần chạy có dòng trong mục "Lịch sử" trên trang (thời điểm, kịch bản, kết quả / lý do lỗi);
khởi động lại panel giữa chừng không làm chạy bù hay chạy hai lần.

## Ràng buộc chung

- Không ảnh hưởng thứ đang chạy: camera, widget, Telegram giữ nguyên hành vi; chưa có kịch bản nào thì firmware chạy y
  như trước.
- Sửa ít nhất có thể, dùng lại thứ đã có: lệnh widget đi qua đường điều khiển widget hiện có (`src/widgets.rs`), tin
  Telegram đi qua hàng đợi của `src/notify.rs`, giờ lấy từ SNTP đã có (giờ Việt Nam UTC+7), phát hiện thay đổi
  widget dùng cùng cách tác vụ theo dõi của `notify` đang làm (so trạng thái mỗi giây).
- Không thêm tác vụ mới chiếm RAM trong: bộ máy kịch bản chạy trên một tác vụ đã có, hoặc tác vụ riêng với stack ở
  PSRAM; RAM trong tăng thêm ≤ 4 KB (đo ở mục "Chẩn đoán", xem `plans/HEAT_RAM_PLAN.md`).
- Lưu trong NVS khoá mới `app`/`rules` dạng JSON; khoá thiếu = không có kịch bản. Áp dụng ngay, không khởi động lại.
- Tối đa 24 kịch bản, mỗi kịch bản 1 điều kiện kích hoạt, ≤ 3 điều kiện phụ, ≤ 4 bước hành động.
- Chưa có giờ SNTP thì lịch chạy **không chạy**, không chạy bù khi có giờ; lịch đã lỡ (mất điện, khởi động lại) bỏ qua.
- Chống vòng lặp: mỗi kịch bản chạy tối đa 1 lần / 10 s; hành động do kịch bản gây ra vẫn được nghe như sự kiện
  thường, nhưng một chuỗi kịch bản gọi nhau dừng ở độ sâu 3 và ghi lịch sử "dừng: vòng lặp".
- Sau khởi động, trạng thái đầu tiên đọc được của mỗi widget chỉ là mốc, không coi là "đổi trạng thái" (giống cách
  gateway và `notify` đang làm).
- Trang web theo skill `ui-design-system`, chụp màn hình bằng dữ liệu giả trước khi commit; mỗi bản tăng version và
  ghi README như các commit trước.

## Không làm

- Không làm lại luật trên gateway Zigbee; trang Tự động có một dòng chỉ sang trang gateway cho việc cần chạy cả khi
  panel tắt (vd "có nước → tắt bơm").
- Không đồng bộ / đẩy kịch bản xuống gateway, không chạy kịch bản khi panel mất điện.
- Không nhận lệnh từ Telegram (bot chỉ gửi, không đọc lệnh `/bat`, `/tat`…).
- Không panel hiện thông báo ngắn trên màn hình khi kịch bản chạy (chỉ ghi lịch sử).
- Lịch chỉ theo giờ cố định: không kích hoạt theo giờ mặt trời mọc/lặn, không "ngày lễ", không lịch theo ngày cụ thể trong năm.
- Không bước "chờ đến khi điều kiện đúng" (dùng điều kiện "giữ trạng thái đủ N phút" ở giai đoạn 3).
- Không cảnh (scene) đặt tên riêng, không biến / biểu thức tự do, không điều kiện HOẶC lồng nhau (chỉ VÀ).
- Không kích hoạt theo nút bấm trên panel hay theo chuyển động từ camera.
- Không đổi cách Tuya hỏi trạng thái (vẫn 5 s/lần).

## Các giai đoạn

### Giai đoạn 1 — Widget có mã cố định

**Việc làm**
- Hiện widget được gọi theo vị trí trong danh sách; đổi thứ tự hay xoá một widget thì kịch bản sẽ trỏ nhầm. Thêm cho
  mỗi widget một mã ngắn không đổi, tự sinh khi tạo, giữ nguyên khi sửa / đổi thứ tự; widget cũ trong NVS chưa có mã
  thì sinh lúc nạp rồi lưu lại.
- `GET /api/widgets` và `/api/status` trả thêm mã; `POST /api/widget` nhận thêm mã (vẫn nhận vị trí như cũ).

**Cách kiểm tra**
- Nạp lên bản có sẵn widget: `GET /api/widgets` có mã cho mọi widget; khởi động lại, mã không đổi.
- Đổi thứ tự hai widget trên trang Cài đặt: mã đi theo widget. `POST /api/widget` theo mã điều khiển đúng thiết bị.

### Giai đoạn 2 — Bộ máy kịch bản + lịch chạy (qua API)

**Việc làm**
- Module mới `src/rules.rs`: đọc / kiểm tra / lưu danh sách kịch bản; báo lỗi tiếng Việt khi sai (widget không tồn
  tại, giờ sai, quá giới hạn).
- Kích hoạt loại **lịch**: giờ:phút + các ngày trong tuần. Hành động loại **lệnh widget** (theo mã widget).
- Mỗi kịch bản có công tắc bật/tắt riêng và tên.
- Lịch sử 30 lần chạy gần nhất trong RAM (thời điểm, tên, kết quả hoặc lý do lỗi, vd "Chưa kết nối Tuya").
- API: `GET|POST /api/rules` (danh sách + lịch sử), `POST /api/rules/run` (`{"id":…}` chạy thử ngay, bỏ qua điều kiện).
- Ghi một dòng `rule:` vào log flash mỗi lần chạy.

**Cách kiểm tra**
- `POST /api/rules` một kịch bản 2 phút sau giờ hiện tại "bật công tắc X": đúng giờ công tắc bật, lịch sử có dòng
  "đã chạy"; ngày không chọn thì không chạy.
- Gửi kịch bản trỏ widget không có → trả 400 kèm lý do. Tắt nguồn Tuya rồi chạy thử → lịch sử ghi "Chưa kết nối Tuya".
- Khởi động lại đúng phút hẹn → không chạy hai lần; khởi động khi chưa có giờ → không chạy bù.

### Giai đoạn 3 — Lắng nghe sự kiện + điều kiện

**Việc làm**
- Kích hoạt theo widget: công tắc / cảm biến bật-tắt chuyển sang bật, sang tắt, hoặc đổi bất kỳ; rèm mở hẳn / đóng hẳn
  (rèm Zigbee) hoặc nhận lệnh mở / đóng (Tuya); cảm biến số **vượt lên trên** hoặc **xuống dưới** một ngưỡng, có độ
  trễ ngược (hysteresis) 2% giá trị ngưỡng để không chạy lặp khi giá trị dao động quanh ngưỡng.
- Kích hoạt theo kết nối: Tuya / gateway Zigbee / đầu thu mất quá 2 phút hoặc có lại (dùng đúng mốc 2 phút của
  `notify`).
- Điều kiện phụ: trong khung giờ (cho phép qua nửa đêm, vd 22:00–05:00), ngày trong tuần, widget khác đang bật / tắt /
  trên / dưới ngưỡng. Điều kiện không đọc được (widget mất kết nối) = không thoả, lịch sử ghi lý do.
- Điều kiện "giữ trạng thái đủ N giây/phút" cho sự kiện widget (vd "cửa mở quá 5 phút").

**Cách kiểm tra**
- Kịch bản "cảm biến cửa mở → bật đèn": mở cửa thật / giả lập (`/api/mock/zone` trên gateway giả) → đèn bật, lịch sử
  ghi thời điểm; đo khoảng cách sự kiện → lệnh trong log.
- Thêm điều kiện khung giờ không chứa giờ hiện tại → không chạy, lịch sử ghi "bỏ qua: ngoài khung giờ".
- Nhiệt độ dao động 34,9 ↔ 35,1 với ngưỡng 35 → chỉ chạy 1 lần.
- "Cửa mở quá 1 phút": mở 30 s rồi đóng → không chạy; mở 70 s → chạy 1 lần.
- Hai kịch bản gọi nhau (A bật X → B tắt X → A…) → dừng ở độ sâu 3, lịch sử ghi "dừng: vòng lặp".

### Giai đoạn 4 — Hành động chờ và Telegram

**Việc làm**
- Bước **chờ N giây / phút** (≤ 2 giờ) giữa các hành động. Kịch bản đang chờ mà được kích hoạt lại thì bắt đầu lại
  từ đầu (để "có người → bật đèn, 5 phút sau tắt" kéo dài khi còn người). Khởi động lại thì phần đang chờ bị huỷ
  (lịch sử nằm trong RAM nên mất theo; log flash còn dòng `rule:` "đang chờ"). Sửa / xoá kịch bản đang chờ → huỷ phần
  đang chờ, lịch sử ghi lý do.
- Bước **gửi Telegram** với nội dung tự viết, có thể chèn `{sukien}` (điều đã kích hoạt, gồm tên và trạng thái
  widget) và `{ten}` (tên kịch bản); để trống = "<tên kịch bản>: <sự kiện>"; đi qua hàng đợi
  `notify` (chưa cài Telegram thì bước này báo lỗi trong lịch sử, các bước khác vẫn chạy).

**Cách kiểm tra**
- "Bật đèn, chờ 1 phút, tắt": đèn tắt sau 60 ± 2 s. Kích hoạt lại ở giây 40 → đèn tắt ở giây 100.
- Kịch bản có bước Telegram → tin tới đúng chat với tên widget đã thay; tắt Wi-Fi router 1 phút → tin tới sau, có
  "(trễ N phút)" như tin thông báo hiện có.

### Giai đoạn 5 — Trang "Tự động" trên web

**Việc làm**
- Trang mới trong `src/web/index.html` cạnh các trang hiện có: danh sách kịch bản (tên, mô tả một dòng kiểu "6:30
  T2–T6 · Mở Cửa cuốn", công tắc bật/tắt, nút Chạy thử, Sửa, Xoá) và mục Lịch sử.
- Hộp sửa kịch bản gồm 3 phần Khi / Nếu / Thì, chọn widget từ danh sách widget đang có, ô ngưỡng hiện đơn vị của
  cảm biến; báo lỗi từ API ngay dưới ô sai.
- Một dòng hướng dẫn: việc cần chạy cả khi panel tắt thì đặt trên gateway Zigbee (link sang trang gateway nếu đã cài).
- Widget nào bị xoá mà còn kịch bản dùng → trang Cài đặt widget cảnh báo trước khi xoá; kịch bản đó hiện "lỗi:
  widget đã xoá" và không chạy.

**Cách kiểm tra**
- Chụp màn hình trang bằng dữ liệu giả (desktop + điện thoại), soát theo checklist của `ui-design-system`.
- Tạo đủ 3 loại kích hoạt và 3 loại hành động bằng giao diện, đọc lại qua `GET /api/rules` khớp với những gì đã nhập.

### Giai đoạn 6 — 👤 Người làm: build, OTA và chạy thử thật

**Việc làm**
- Build, OTA lên panel (`tools/ota.sh`), để chạy ít nhất 3 ngày với vài kịch bản thật (lịch mở/đóng cửa cuốn, cảm biến
  cửa → đèn, nhiệt độ → Telegram).
- Gửi lại `/api/rules` (lịch sử), `/api/log` và số RAM trong ở mục Chẩn đoán trước / sau.

**Cách kiểm tra**
- Không có lần chạy sai giờ hay chạy hai lần trong lịch sử; RAM trong đáy giảm ≤ 4 KB so với v0.7.21; camera vẫn
  chạy liên tục như trước.

## Rủi ro / câu hỏi còn mở

- Sự kiện Tuya chậm tới 5 s vì Tuya chỉ được hỏi 5 s/lần; kịch bản cần nhanh (đèn theo cửa) nên dùng thiết bị Zigbee.
- Panel là nơi duy nhất chạy kịch bản: panel treo / mất Wi-Fi thì kịch bản dừng. Việc an toàn (nước, khói) để trên
  gateway hoặc chỉ gửi Telegram.
