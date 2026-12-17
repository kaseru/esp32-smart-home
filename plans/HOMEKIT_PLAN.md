# Plan kết nối Apple Home (HomeKit)

> Trạng thái (17/12/2026): phần code của giai đoạn 1–4 đã làm trong v0.7.28 (build không lỗi, firmware +240 KB =
> 2,84 / 4 MB; trang web chụp bằng dữ liệu giả; mã QR kiểm bằng bộ giải mã zxing). Chưa nạp lên panel: còn các bước
> 👤 của giai đoạn 1–4 (ghép đôi, đo RAM trong, thử điều khiển) và giai đoạn 5.
> Khác plan: cài đặt nằm ở NVS `app`/`hk` (bật/tắt, mã, AID của từng widget) thay vì `src/config.rs`; trạng thái cửa
> cuốn Tuya lấy từ chính DP của nó (lệnh cuối: mở = 100, đóng = 0, dừng = giữ nguyên), không ghép cảm biến cửa;
> thẻ Apple Home ở trang Kết nối; "Xoá ghép đôi" chỉ làm được khi Apple Home đang bật.

> Đọc ở commit `86c115f` (v0.7.26). Panel đã có widget Tuya + gateway Zigbee (`src/widgets.rs`), mỗi widget có `id`
> ngắn không đổi (v0.7.22); phát hiện widget đổi trạng thái đã có sẵn (tác vụ `notify`, `rules`); mDNS `nvr-panel.local`
> chỉ quảng bá `_http._tcp`. Chưa có gì liên quan HomeKit / Matter.

## Mục tiêu

Panel đóng vai **cầu nối HomeKit (HAP qua Wi-Fi)**: thêm vào ứng dụng Nhà trên iPhone bằng mã cài đặt / mã QR, các
widget (công tắc, rèm / cửa cuốn, cảm biến số, cảm biến bật-tắt) hiện thành phụ kiện, bấm được và tự cập nhật trạng
thái; dùng được với Siri và tự động hoá của Apple Home.

Đo bằng: ghép đôi thành công từ iPhone trong ≤ 60 s; lệnh từ ứng dụng Nhà tới widget Zigbee ≤ 1 s, Tuya ≤ 2 s; trạng
thái đổi ngoài (bấm nút trên panel, công tắc vật lý) hiện trên ứng dụng Nhà ≤ 2 s (Zigbee) / ≤ 7 s (Tuya); khởi động
lại hoặc OTA không mất ghép đôi; camera vẫn giữ fps như trước, RAM trong tăng ≤ 25 KB (mục "Chẩn đoán").

## Ràng buộc chung

- Không ảnh hưởng thứ đang chạy: camera, widget, Telegram, Tự động giữ nguyên. Có công tắc **Apple Home** trên web,
  mặc định **tắt**; tắt thì không khởi động gì của HomeKit, firmware chạy y như v0.7.26.
- Dùng **Espressif esp-homekit-sdk** (bản mã nguồn mở, HAP over IP, dùng cá nhân không cần MFi) làm thư viện C, gọi
  từ Rust qua bindings giống cách đang làm với `esp_h264`. Không tự viết lại giao thức HAP (SRP, ed25519, ChaCha20…).
- Dùng chung mDNS đang có (`nvr-panel.local`, thêm dịch vụ `_hap._tcp`), không tạo bộ mDNS thứ hai. Máy chủ HAP chạy
  cổng riêng, không đụng trang web cổng 80.
- Mọi lệnh đi qua đường điều khiển widget hiện có; đọc trạng thái lấy từ bản sao widget đang giữ (không hỏi thêm Tuya
  / gateway). Kịch bản `rules` vẫn nghe được thay đổi do Apple Home gây ra như sự kiện thường.
- Dữ liệu ghép đôi (khoá dài hạn của panel, danh sách iPhone / hub đã ghép) lưu trong NVS, không nằm trong repo, không
  trả qua API. Mã cài đặt 8 số tự sinh một lần cho mỗi panel.
- Mỗi widget giữ một số phụ kiện (AID) cố định theo `id` widget, lưu NVS, để đổi thứ tự / sửa widget không làm Apple
  Home tạo phụ kiện mới (mất phòng, tên, tự động hoá người dùng đã đặt).
- Socket: HAP cần tối đa 8 kết nối điều khiển; nâng `CONFIG_LWIP_MAX_SOCKETS` theo số đo, không lấy bớt của camera.
- Chỉ IPv4 (giữ `CONFIG_LWIP_IPV6=n`); HAP over IP chạy được trên IPv4.

## Không làm

- Camera trong Apple Home (HomeKit camera cần mã hoá lại luồng SRTP, quá sức ESP32-S3 khi đang giải mã).
- Matter / Thread / HomeKit qua Bluetooth, chứng nhận MFi, bán thương mại.
- Đưa cài đặt của panel (độ sáng, nhiệt, Wi-Fi…) hay kịch bản `rules` thành phụ kiện.
- Đọc / sửa tự động hoá, phòng, cảnh của Apple Home từ panel.
- Thay đổi gateway Zigbee (`kaseru/esp32-zigbee-router`).

## Các giai đoạn

### 1. Đưa esp-homekit-sdk vào build, cầu nối có 1 công tắc giả

**Việc làm**
- Thêm esp-homekit-sdk (và các component nó cần) vào build qua `Cargo.toml` (`extra_components`), ghim theo commit;
  chỗ nào không build được với ESP-IDF 5.5 + mbedTLS 3 thì vá trong repo này (không sửa bản gốc tải về) và ghi từng
  chỗ vá trong README.
- Thêm công tắc cấu hình `homekit` (mặc định tắt) trong `src/config.rs`. Bật thì khởi động cầu nối tên "NVR Panel"
  với 1 phụ kiện công tắc giả (chỉ đổi biến trong RAM, ghi log `hk:`), mã cài đặt in ra log.
- Đăng ký `_hap._tcp` trên mDNS đang có trong `src/net.rs`.
- Đo và ghi vào README: dung lượng firmware tăng (slot OTA 4 MB), RAM trong / PSRAM lúc rảnh và lúc đang ghép đôi,
  thời gian bước kiểm SRP trên S3.

**Cách kiểm tra**
- `tools/build.sh` không lỗi; với `homekit` tắt, log khởi động và `/api/status` giống v0.7.26.
- Bật `homekit`: `avahi-browse -rt _hap._tcp` (hoặc `dns-sd -B _hap._tcp` trên Mac) thấy "NVR Panel" với `sf=1`.
- 👤 Người làm: ghép đôi bằng mã trong log từ ứng dụng Nhà, bật / tắt công tắc giả thấy dòng `hk:` trong `/api/log`;
  khởi động lại panel vẫn còn ghép đôi; camera vẫn chạy.

### 2. Công tắc và cảm biến thành phụ kiện thật

**Việc làm**
- Module mới `src/homekit.rs`: dựng cầu nối từ danh sách widget. Ánh xạ:
  - Công tắc → Switch (hoặc Outlet nếu người dùng chọn ở giai đoạn 4).
  - Cảm biến số → Temperature / Humidity sensor theo trường đang đọc (`temperature`, `humidity`); trường khác
    (công suất, pin…) không đưa ra ở bản này.
  - Cảm biến bật-tắt → Contact sensor (mặc định), Leak / Smoke / Motion / Occupancy nếu chọn ở giai đoạn 4.
  - Widget chưa đọc được giá trị → phụ kiện báo "Không phản hồi" thay vì giá trị giả.
- Lệnh từ ứng dụng Nhà đi qua đường điều khiển widget; trả lỗi HAP khi Tuya / gateway đang mất kết nối.
- Đẩy thay đổi trạng thái lên các thiết bị đã ghép (HAP event) bằng cùng cách phát hiện thay đổi mà `notify` / `rules`
  đang dùng; giá trị đầu tiên sau khởi động chỉ là mốc.
- Bảng AID theo `id` widget lưu NVS `app`/`hk_aid`; thêm / xoá / đổi loại widget thì tăng số cấu hình (`c#`) để Apple
  Home tải lại danh sách. Sửa widget trên web áp dụng ngay, không khởi động lại.

**Cách kiểm tra**
- Log `hk:` liệt kê phụ kiện dựng được (AID, loại, widget) khớp danh sách widget trên web.
- 👤 Người làm: trên ứng dụng Nhà thấy đủ công tắc và cảm biến; bật / tắt công tắc Tuya và Zigbee từ iPhone; bấm nút
  trên panel thì iPhone đổi theo trong thời gian ở mục tiêu; đổi thứ tự widget trên web thì phụ kiện không bị tạo mới
  (giữ phòng, tên đã đặt); tắt gateway Zigbee thì phụ kiện Zigbee báo "Không phản hồi".

### 3. Rèm và cửa cuốn

**Việc làm**
- Rèm Zigbee có vị trí % → Window Covering (vị trí hiện tại / đích, giữ = Dừng).
- Cửa cuốn Tuya → Window Covering chỉ có **mở / đóng**: đích > 0 = lệnh mở, đích 0 = lệnh đóng; không đưa lệnh dừng
  hay vị trí giữa chừng ra Apple Home (dừng vẫn bấm trên panel / web như cũ). Trạng thái lấy từ cảm biến cửa đang ghép
  với widget (DP1) nếu có; không có cảm biến thì báo theo lệnh cuối cùng.

**Cách kiểm tra**
- 👤 Người làm: mở / đóng cửa cuốn và rèm từ iPhone và bằng Siri ("Hey Siri, đóng cửa cuốn"), iPhone không đòi mở
  khoá máy; kéo thanh vị trí rèm Zigbee tới 50% thì rèm dừng ở khoảng đó; mở cửa bằng remote tay thì iPhone đổi sang
  "Mở" (có cảm biến).

### 4. Trang web: mục Apple Home

**Việc làm** (theo skill `ui-design-system`, có ảnh chụp Playwright trước khi commit)
- Trong Cài đặt (hoặc trang Kết nối) thêm thẻ **Apple Home**: công tắc bật / tắt (áp dụng ngay), mã cài đặt 8 số và
  mã QR (`X-HM://…`, vẽ trên trình duyệt, không tải thư viện ngoài), trạng thái: số thiết bị đã ghép, đang có bao nhiêu
  kết nối, lỗi gần nhất.
- Nút **Xoá ghép đôi** (hỏi lại trước khi xoá): xoá danh sách đã ghép, sinh mã cài đặt mới.
- Trong hộp sửa widget: ô "Hiện trong Apple Home" (mặc định bật cho công tắc, rèm, cảm biến bật-tắt; cảm biến số chỉ
  bật khi là nhiệt độ / độ ẩm) và "Kiểu trong Apple Home" cho công tắc và cảm biến bật-tắt (lựa chọn ở giai đoạn 2).
- API: `GET|POST /api/homekit` (cài đặt + trạng thái, không trả khoá), `POST /api/homekit/reset`; `/api/status` có
  `hk` = `{on, paired, conns, error}`. Cập nhật README.

**Cách kiểm tra**
- Chạy trang với dữ liệu giả, chụp màn hình thẻ Apple Home và hộp sửa widget.
- `curl /api/homekit` không có trường khoá / dữ liệu ghép đôi; khi chưa đăng nhập thì 401 như các API khác.
- 👤 Người làm: quét mã QR trên trang bằng camera iPhone mở thẳng màn hình thêm phụ kiện; bỏ chọn "Hiện trong Apple
  Home" ở một widget thì phụ kiện biến mất khỏi ứng dụng Nhà trong ≤ 30 s; "Xoá ghép đôi" xong thì ghép lại được.

### 5. 👤 Người làm: chạy thật

**Việc làm**
- OTA bản mới lên panel đang dùng, ghép với nhà có hub (HomePod / Apple TV), để chạy ≥ 48 giờ.
- Thử: điều khiển khi ở ngoài nhà (qua hub), một tự động hoá Apple Home ("khi cửa mở sau 22:00 thì bật đèn"), mất
  Wi-Fi 5 phút rồi có lại, OTA thêm một lần.

**Cách kiểm tra**
- Không có phụ kiện kẹt "Không phản hồi" khi Tuya / gateway vẫn chạy; ghép đôi còn sau OTA; `/api/log` không có lỗi
  `hk:` lặp lại; `heap_int_min` và fps camera trong mục "Chẩn đoán" không kém v0.7.26 quá số đo ở giai đoạn 1.

## Rủi ro / câu hỏi còn mở

- esp-homekit-sdk ít được cập nhật; nếu không build được với ESP-IDF 5.5 sau một ngày thử ở giai đoạn 1 thì dừng lại
  hỏi: chuyển sang Matter (esp-matter, phải bật IPv6, firmware nặng hơn nhiều) hoặc Homebridge chạy trên máy khác gọi
  API của panel (không sửa firmware).
- RAM trong đang sát (xem `plans/HEAT_RAM_PLAN.md`); bước SRP lúc ghép đôi tốn vài giây CPU và bộ nhớ lớn, có thể làm
  giật camera đúng lúc ghép (chấp nhận được, chỉ xảy ra một lần).
- Bản mã nguồn mở của SDK chỉ cho dùng cá nhân; nếu sau này bán panel thì phải chuyển sang Matter.
