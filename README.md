# Domus (Rust)

Firmware cho bo **zhengchen-1.54tft-wifi** (ESP32-S3R8, 16 MB flash, 8 MB PSRAM, LCD ST7789 240×240,
3 nút bấm), hoặc **ESP32-S3 DevKit N16R8 + màn 3.5" SPI 480×320 ILI9488 cảm ứng XPT2046** (xem
[Màn 3.5" cảm ứng](#màn-35-cảm-ứng-ili9488--xpt2046)). Cùng một firmware, chọn bo trên trang web. Bản Rust (esp-idf-svc, `std`) của dự án C `esp32-nvr-panel`, giữ nguyên chức năng:

- **Xem camera**: RTSP đi ngầm trong HTTP qua chính cổng web của đầu thu Dahua (`/cam/realmonitor`,
  1 kết nối GET nhận + 1 kết nối POST gửi lệnh, digest auth), lấy H.264 gốc qua RTP (không làm đầu
  thu đổi cấu hình luồng phụ). Không được thì tự chuyển sang `cgi-bin/mjpg/video.cgi` (part multipart
  chứa H.264) tới lần khởi động sau; `/api/status` có `cam_src` = `rtsp` / `mjpg` và lý do ở `cam_src_why`. Bỏ segment riêng `FF FE` của Dahua, giải mã bằng `esp_h264`
  (chỉ Baseline / H.264B), co giãn I420 → RGB565 và hiển thị ở 180 dòng trên của màn hình.
- **Cửa cuốn qua Tuya LAN 3.3**: kết nối TCP 6668 tới công tắc hoặc gateway Zigbee (theo `cid`),
  mã hoá AES-128-ECB, heartbeat 10 s, hỏi trạng thái 5 s/lần; đọc cảm biến cửa (DP1).
  **Widget** (cài trên trang web): rèm/cửa cuốn, công tắc, cảm biến số, cảm biến bật/tắt. Thanh nút dưới màn hình
  hiện 1 widget rèm (Mở/Dừng/Đóng) hoặc tối đa 3 công tắc mỗi trang; bấm trái/giữa/phải = bấm ô tương ứng,
  **giữ phải 1 s** = sang trang kế (chỉ có 1 trang rèm thì vẫn là Đóng). Cảm biến bật "hiện nổi" hiện giá trị ở góc
  trên trái video.
- **Gateway Zigbee** ([kaseru/esp32-zigbee-router](https://github.com/kaseru/esp32-zigbee-router), API `docs/API.md`
  bên đó): Cài đặt › Gateway Zigbee nhập địa chỉ (IP hoặc tên mDNS, `:cổng` nếu khác 80; để trống = `zgw.local`) + khoá API tạo trên trang
  gateway (Settings › API keys). Thiết bị giữ 1 WebSocket tới `/api/v1/events` (ảnh chụp đầu + mỗi thay đổi, không hỏi
  định kỳ; rớt thì nối lại sau 1, 2, 5, 10, 30 s; khoá sai thì thử lại sau 60 s), lệnh gửi bằng
  `POST /api/v1/things/<id>/command`. Widget chọn nguồn "Gateway Zigbee": công tắc (`on/off/toggle`), rèm
  (`open/stop/close`, hiện vị trí %), cảm biến số (chọn giá trị: nhiệt độ, độ ẩm, công suất, pin…), cảm biến bật/tắt
  (cửa, khói, nước… theo `active`). Widget Tuya vẫn chạy song song.
- **Thông báo Telegram** (trang Thông báo, lưu NVS `app`/`notify`, áp dụng ngay): một bot (token lấy từ
  @BotFather) gửi tin tới tối đa 10 chat ID (cá nhân, nhóm có dấu `-`, kênh `@tên`). Nút "Tìm chat ID" đọc
  `getUpdates` để lấy chat của những người vừa bấm Start với bot; "Gửi thử" gửi ngay tới danh sách đang nhập (chưa lưu
  cũng được). Báo khi: widget đổi trạng thái (chọn trong từng widget: mỗi lần đổi / chỉ khi bật-mở; rèm Zigbee chỉ báo
  lúc mở hẳn / đóng hẳn; đổi quá 8 lần trong 2 phút thì tạm ngừng báo widget đó 10 phút), Tuya / gateway / đầu thu mất
  kết nối quá 2 phút và khi có lại, panel mất Wi-Fi lâu, panel khởi động lại (kèm lý do), bị kẹt, pin dưới 15%.
  Tin chờ trong hàng đợi (tối đa 40) khi mất mạng, gửi lại sau 5 s … 15 phút, tin trễ ghi "(trễ N phút)". Gọi HTTPS
  tới `api.telegram.org` bằng bộ chứng chỉ của ESP-IDF trên tác vụ `notify` (stack 16 KB ở PSRAM), bộ đệm mbedTLS ở
  PSRAM (`CONFIG_MBEDTLS_EXTERNAL_MEM_ALLOC`). API: `GET|POST /api/notify` (cài đặt, token trả về `***`, kèm 30 sự kiện
  gần nhất), `POST /api/notify/test`, `POST /api/notify/find`; `/api/status` có `notify_err`.
- **Tự động** (trang Tự động trên web: danh sách kịch bản có công tắc bật/tắt, chạy thử, sửa, xoá, lý do kịch bản
  không chạy được, lịch sử; hộp sửa gồm 3 phần Khi / Nếu / Thì; xoá widget đang được kịch bản dùng thì hỏi lại, kịch
  bản đó báo lỗi và không chạy. Kịch bản "khi … thì …", lưu NVS `app`/`rules`, áp dụng ngay, tối đa 24 kịch bản / 3900 byte JSON): chạy
  trên tác vụ `rules` (stack 8 KB ở PSRAM, xét 5 lần/giây). Kích hoạt **theo lịch**: giờ:phút (giờ Việt Nam từ SNTP) +
  ngày trong tuần. Chưa có giờ thì không chạy; lịch lỡ (mất điện, khởi động lại đúng phút hẹn) bỏ qua, không chạy bù hay
  chạy hai lần. Kích hoạt **theo widget**: công tắc / cảm biến bật-tắt / rèm chuyển sang bật (mở) hoặc tắt (đóng), đổi
  bất kỳ, cảm biến số vượt lên trên / xuống dưới ngưỡng (trễ ngược 2%), tuỳ chọn "giữ đủ N giây" (tối đa 24 giờ); giá trị
  đầu tiên đọc được sau khởi động hay sau khi sửa kịch bản chỉ là mốc. Kích hoạt **theo kết nối**: Tuya / gateway /
  đầu thu mất quá 2 phút hoặc có lại. **Điều kiện** (tối đa 3, tất cả phải đúng): khung giờ (qua nửa đêm được), ngày
  trong tuần, widget khác bật / tắt / trên / dưới ngưỡng; không đọc được = không thoả. Hành động (tối đa 4 bước): lệnh
  cho widget (theo `id` widget), **chờ** 1 giây … 2 giờ, **gửi Telegram** qua hàng đợi thông báo (`{sukien}` = điều đã
  kích hoạt, `{ten}` = tên kịch bản; để trống = "tên: sự kiện"). Kích hoạt lại khi đang chờ thì chạy lại từ bước đầu;
  sửa / xoá kịch bản hay khởi động lại thì phần đang chờ bị huỷ. Mỗi kịch bản chạy tối đa 1 lần / 10 s; kịch bản kích hoạt lẫn nhau dừng ở độ sâu 3.
  Lịch sử 30 lần chạy gần nhất (trong RAM) + dòng `rule:` trong log. API: `GET /api/rules` (`rules`, `problems` = lý
  do từng kịch bản không chạy được hoặc `null`, `history`, `now` = giờ địa phương tính bằng giây từ 1970 hoặc `null`),
  `POST /api/rules` (thay cả danh sách; kịch bản mới / sửa mà trỏ widget không có thì 400), `POST /api/rules/run`
  (`{"id":…}` chạy thử ngay). Định dạng một kịch bản:
  `{"id":"…","name":"Mở cửa sáng","on":true,"when":{"t":"time","at":390,"days":31},"do":[{"t":"w","w":"<id widget>","a":"open"}]}`
  (`at` = phút từ 0:00; `days` bit 0 = thứ 2 … bit 6 = chủ nhật). Kích hoạt khác: `{"t":"w","w":"<id>","is":"on|off|any|above|below","v":35,"for":300}`,
  `{"t":"link","src":"tuya|zgw|nvr","is":"down|up"}`. Điều kiện `"if":[…]`: `{"t":"time","from":1320,"to":300}`,
  `{"t":"days","days":96}`, `{"t":"w","w":"<id>","is":"on|off|above|below","v":30}`. Bước khác: `{"t":"wait","s":300}`,
  `{"t":"tg","text":"Cửa mở lâu: {sukien}"}`.
- **Apple Home** (thẻ Apple Home ở trang Kết nối, mặc định tắt, áp dụng ngay; lưu NVS `app`/`hk`): panel là cầu nối
  HomeKit (HAP qua Wi-Fi, [esp-homekit-sdk](https://github.com/espressif/esp-homekit-sdk) bản mã nguồn mở, dùng cá
  nhân; chép trong `components/homekit`, chỗ vá ở `components/homekit/README.md`). Thêm vào ứng dụng Nhà trên iPhone
  bằng mã QR hoặc mã 8 số hiện trên thẻ (tự sinh cho mỗi panel; iPhone báo "chưa được chứng nhận" thì bấm Vẫn thêm).
  Widget thành phụ kiện: công tắc → công tắc / ổ cắm; rèm Zigbee → rèm kéo được vị trí; cửa cuốn Tuya → rèm chỉ mở /
  đóng (không có dừng); cảm biến bật/tắt → cảm biến cửa / rò nước / khói / chuyển động / có người (bật = mở / phát
  hiện); cảm biến số → nhiệt độ / độ ẩm (tự nhận khi đơn vị °C hoặc trường `temperature` / `humidity` của gateway,
  giá trị khác không hiện). Thiết bị của gateway Zigbee chưa là widget (ổ cắm, công tắc
  không dây…) bật riêng ở thẻ Apple Home, không cần thêm lên màn hình panel (`"zgw"` trong `app`/`hk`); công tắc không
  dây (TS0041…TS0044: 1…4 nút) thành công tắc lập trình, mỗi nút gán được việc cho bấm 1 lần / 2 lần / giữ theo sự kiện
  `button` của gateway (`on`, `toggle` = bấm 1 lần, `off` = bấm 2 lần). Kiểu của widget chọn trong hộp sửa widget, mục "Apple Home" (`"hk"`: `off`, `outlet`, `leak`, `smoke`,
  `motion`, `occupancy`, `temp`, `humid`). Mỗi widget giữ một số phụ kiện (AID) cố định theo `id`, nên đổi thứ tự /
  sửa widget không làm Apple Home tạo phụ kiện mới. Nguồn mất kết nối hoặc chưa có giá trị thì phụ kiện báo "Không
  phản hồi". Lệnh từ ứng dụng Nhà đi qua đường điều khiển widget như nút bấm, nên kịch bản Tự động vẫn nghe thấy.
  Máy chủ HomeKit chạy cổng 51827 (trang web vẫn cổng 80), dịch vụ mDNS `_hap._tcp` trên `domus.local`; tốn thêm
  ~16 KB RAM trong (stack tác vụ HAP) khi bật. API: `GET|POST /api/homekit` (`{"on":true}`, `{"zgw":["<thing id>",…]}`; trả `on`, `running`,
  `paired`, `conns`, `error`, `code`, `uri` = chuỗi trong mã QR, `port`, `accessories`), `POST /api/homekit/reset`
  (xoá mọi ghép đôi, đổi mã, panel khởi động lại); `/api/status` có `hk` = `{on, running, paired, conns, error}`.
- **In qua mạng LAN** (trang In trên web): kéo thả hoặc chọn file PDF / ảnh, trang tự đếm số trang / số tờ ngay trên trình duyệt
  (kể cả PDF nén kiểu mới), chọn **1 mặt / 2 mặt** (chỉ khi máy in có in 2 mặt), bấm **In** là panel chuyển file sang máy
  in bằng IPP (AirPrint / IPP Everywhere, cổng 631), không lưu file. Ảnh máy in không nhận (PNG, WebP,
  HEIC…) được trình duyệt đổi sang JPG trước khi gửi; Word / Excel phải lưu thành PDF. Máy in không đọc được PDF / ảnh,
  chỉ nhận trang raster (vd HP LaserJet M211dw: PCLm, PWG, URF): trình duyệt tự dựng từng trang vừa khổ giấy mặc định của
  máy in (trang ngang được xoay), 300 dpi xám, gửi dạng `image/pwg-raster`; PDF được vẽ bằng pdf.js tải từ CDN jsdelivr
  nên máy đang mở trang cần internet lúc chọn file. Cài máy in: "Tìm máy in" (mDNS
  `_ipp._tcp`) hoặc nhập địa chỉ (`IP`, `IP:631/ipp/print`; `IP:9100` = gửi PDF thô, 1 mặt). Việc ghi sang máy in chạy
  trên tác vụ `print` riêng (ngăn xếp 8 KB ở PSRAM, chỉ có trong lúc in), nên trang web vẫn trả lời bình thường khi máy in
  chậm; file tối đa 50 MB (dữ liệu raster tối đa 200 MB), mỗi lần một file; máy in ngừng nhận quá 20 s thì lệnh in báo lỗi.
  Trình duyệt gửi file thành từng gói 32 KB, chỉ gửi khi panel còn chỗ (giữ tối đa 4 gói = 128 KB PSRAM); panel đọc trọn
  mỗi gói rồi đưa cho tác vụ in (một lệnh in, một kết nối tới máy in suốt quá trình). Nhờ vậy file nặng bao nhiêu cũng chỉ
  tốn 128 KB, không có phần upload nào nằm chờ trong bộ đệm nhận Wi-Fi, và gói nhỏ không làm tràn bộ đệm nhận (gói 256 KB
  từng làm rớt gói tin của mọi kết nối, web treo tới 30 s, camera còn 1 khung/s). Lệnh in bị bỏ dở quá 60 s thì huỷ. Lưu NVS `app`/`printer`.
  API: `GET /api/printer` (cài đặt + máy in trả lời lúc gọi: `info` = tên, `state` 3 sẵn sàng / 4 đang in / 5 dừng,
  `problems`, `formats`, `duplex`, `pwg` = độ phân giải / kiểu màu / mặt sau cho PWG raster, `media`; `chunk`; `error`; `history` 10 lần in gần nhất), `POST /api/printer` (`{"addr","name"}`,
  `""` = bỏ máy in), `POST /api/printer/find`, `POST /api/print/start?name=&type=&sides=1|2&pages=&size=` (mở lệnh in, trả `{"chunk"}`),
  `GET /api/print/state` (`open`, `ready` = gửi gói tiếp được, `accepted` / `sent` byte, `done` = "Máy in đã nhận (job N)",
  `error`), `POST /api/print/data?off=` (thân = gói tiếp theo, tối đa `chunk` byte, chỉ gửi khi `ready`; trả state như trên,
  503 = chưa nhận thêm), `POST /api/print/cancel`.
- **Wi-Fi**: STA tự nối lại, thử mãi tới khi được. Máy chỉ phát Wi-Fi cài đặt `Domus-XXXX` (mật khẩu `12345678`,
  mở địa chỉ ghi trên màn) khi chưa lưu mạng nào, hoặc mạng vừa lưu chưa từng nối được và quá 45 s (gõ sai mật khẩu).
  Mạng đã từng nối được mà mất thì **không** phát (từ v0.7.91). Đổi bộ phát thì đổi Wi-Fi trên web trước; lỡ đổi rồi
  thì cắm cáp, gõ `cfg {"wifi_ssid":"…","wifi_pass":"…"}` ở console. mDNS `domus.local` (tên cũ `nvr-panel.local` vẫn dùng được).
- **Trang quản trị web** (http://domus.local hoặc IP của thiết bị): tình trạng thiết bị, thẻ "Thiết bị Tuya"
  (bấm widget), thẻ "Camera" (danh sách kênh, chọn kênh hiển thị), Cài đặt › Tuya (thêm / sửa / xoá / đổi thứ tự widget,
  nhập `devices.json` của `python -m tinytuya wizard`), tối ưu nhiệt độ, cài đặt theo nhóm, cập nhật firmware ngay trên trình duyệt. Font Be Vietnam Pro
  nhúng trong firmware nên trang vẫn đúng font khi thiết bị đang phát Wi-Fi cài đặt (không có internet).
- **Tài khoản quản trị**: tên đăng nhập (mặc định `admin`) + mật khẩu. Khi đã đặt mật khẩu, trang yêu cầu
  đăng nhập (phiên bằng cookie HttpOnly, mất khi khởi động lại); chưa đặt thì trang mở và hiện cảnh báo.
  API: `GET /api/session`, `POST /api/login`, `POST /api/logout`, `GET /api/status`, `GET|POST /api/config`,
  `POST /api/door` (`open|stop|close`), `POST /api/tune`, `GET|POST /api/nvr`, `POST /api/reboot`,
  `GET /api/log` (log debug lưu trong flash, còn sau khi reset/mất điện; `POST /api/log/clear` để xoá), `GET /api/screen` (ảnh BMP của màn hình thiết bị lúc đó; 503 nếu màn hình bị khoá quá 0,5 s), `GET /api/eye.jpg` (bo P4: một ảnh JPEG 640×360 từ camera gắn trên màn, chỉ tài khoản quản trị; 204 = chưa có ảnh, hỏi lại; ngừng hỏi 5 giây thì thôi tạo ảnh), `GET /api/cameras` (danh sách kênh + kênh đang xem `current` + kênh trong cài đặt `home`), `POST /api/camera` (`{"ch":N}`, đổi kênh ngay không khởi động lại), `GET|POST /api/widgets` (danh sách widget,
  áp dụng ngay), `POST /api/widget` (`{"i":N,"a":"open|stop|close|toggle|on|off"}` hoặc `{"id":"<mã widget>",…}`; mỗi widget có
  `id` ngắn không đổi khi sửa hay đổi thứ tự, tự sinh khi tạo; `/api/door` gửi cho widget
  cửa cuốn đầu tiên; `/api/status` có mảng `widgets` thay cho `door`/`motor`, và `zgw` = `{cfg, up, error, things}`),
  `GET /api/zgw/things` (thiết bị của gateway Zigbee, bản sao đang giữ, không hỏi lại gateway),
  `POST /api/zgw/command` (`{"id":"<thing id>","cmd":"on|off|toggle|open|close|stop|position","position":0..100}`,
  chuyển tiếp sang gateway; 202 khi đã gửi qua Zigbee, trạng thái mới hiện ở `/api/zgw/things` khi thiết bị báo về),
  `POST /ota`. Script vẫn dùng được Basic auth (`tools/ota.sh`, `OTA_AUTH=<mật khẩu>`).
- **Người dùng** (Hệ thống › Tài khoản, `GET|POST /api/users`): bảng tối đa 10 người, mỗi người một vai trò.
  *Quản trị* toàn quyền, cả khi truy cập từ xa; *Người dùng* chỉ xem và bấm widget (trang web chỉ còn
  lưới widget, máy chủ từ chối mọi API khác). Mật khẩu chỉ lưu dạng băm có muối (PBKDF2-HMAC-SHA256);
  luôn còn ít nhất một quản trị. Mỗi người có nút **Từ xa** (mặc định bật): tắt thì người đó chỉ đăng nhập
  được trong mạng nhà, phiên đang mở qua tunnel cũng bị ngắt ngay. Chưa có tài khoản nào thì trang mở cho mọi người trong mạng nhà và
  tunnel không kết nối. Bản cũ có một tài khoản quản trị trong cấu hình: lần khởi động đầu nó được
  chuyển vào bảng. Quên mật khẩu: lệnh console `users` (xem `src/console.rs`).
- **Lịch sử thao tác widget** (`GET /api/history?n=&user=`, `POST /api/history/clear`): mỗi lần bấm widget
  trên web ghi giờ, người bấm, widget, lệnh, kết quả, có qua tunnel không. Lưu trong vùng flash riêng
  (64 KB ở 0xF20000) dạng vòng: giữ khoảng 765–816 lần gần nhất, không bao giờ đầy, gần như không mòn flash.
- **Theo dõi hệ thống**: CPU từng nhân, RAM/PSRAM, nhiệt độ chip, fps — trên trang web và
  bảng nổi trên màn hình (**giữ nút giữa 1 s** để bật/tắt).
- **Ẩn/hiện camera** (thẻ Camera trên trang web, khoá `show_cam`, áp dụng ngay): khi tắt thì không kéo luồng, đóng bộ
  giải mã, vùng trên màn hình thành bảng 6 ô widget (ô đang điều khiển bằng nút có viền xanh).
- **Tối ưu nhiệt độ** (trang web, áp dụng ngay không cần khởi động lại): độ sáng màn hình
  (mặc định 60%), tiết kiệm điện Wi-Fi (mặc định *nhẹ*), công suất phát Wi-Fi (20 / 14 / 8 dBm), chế độ xem
  (*Mượt* hoặc *Tiết kiệm* = chỉ giải mã khung chính), xung CPU (240 / 160 MHz / tự động 80–240),
  giới hạn fps hiển thị (mặc định 12),
  và đọc/ghi cấu hình **luồng phụ** trên đầu thu Dahua (`configManager.cgi`: độ phân giải, fps,
  bitrate, H.264 Baseline; mặc định 352×288, 10 fps, 384 kbps). Không bao giờ ghi lên luồng chính.
- **Tự động giảm nhiệt** (công tắc trên trang web, mặc định bật): theo nhiệt độ chip, thiết bị tự hạ độ sáng,
  fps hiển thị, xung CPU, công suất phát Wi-Fi (mức 1 từ 65°C, mức 2 từ 72°C) và chuyển sang chỉ giải mã khung
  chính (mức 3 từ 78°C), rồi trả lại khi nguội. Cài đặt đã lưu là mức trần, bộ giảm nhiệt không bao giờ tắt màn. Ngưỡng là
  hằng số đầu `src/tune.rs`. `GET /api/status` có `heat_auto`, `heat_level`, `eff` (giá trị đang áp dụng), `key_int`.
- **Độ sáng màn hình** (trang Hệ thống › Độ sáng, áp dụng ngay): *Cố định* giữ một mức `bl_level`; *Tự động*
  (`bl_auto`, mặc định tắt) hạ dần xuống `bl_low` % sau `bl_secs` giây không chạm, chạm vào thì sáng lại trong 0,2 giây
  và lần chạm đó vẫn bấm được. `GET /api/status` có `scr_dim`.
  Bo 7" có camera nhỏ: chọn *Tự sáng khi có người tới gần* (`bl_cam`: 0 tắt, mặc định; 1 cả ngày; 2 chỉ trong giờ tắt màn ban đêm, ban ngày camera nghỉ hẳn) thì thấy chuyển động màn lên
  `bl_near` %, hết chuyển động `bl_secs` giây thì tối lại; độ nhạy `cam_sens` 0–2. Chỉ so độ sáng trung bình của 40×22
  ô, không lưu, không gửi hình. Camera bắt đầu 30 giây sau khi khởi động và tự nghỉ nếu lần chạy trước bị treo.
  Trạng thái ở `eye` trong `/api/status`. *Ban đêm tự sáng khi có người tới gần* (`night_eye`, mặc định bật): trong giờ
  tắt màn ban đêm (`night_from`–`night_to`) camera vẫn chạy và chuyển động làm màn sáng lại, 2 phút không có ai thì tắt.
  Phòng tối hẳn thì camera không thấy, phải chạm.
- **Màn nghỉ khi không dùng** (trang Hệ thống › Độ sáng, `idle_min` / `idle_bl`, mặc định tắt, áp dụng
  ngay): không chạm, không bấm nút trong `idle_min` phút thì đèn nền xuống `idle_bl` % (0 = tắt hẳn, hoặc 5–30%),
  camera chỉ giải mã khung chính và không vẽ, vòng lặp chính ngừng vẽ màn trạng thái. Chạm / bấm nút / toast trên màn
  đánh thức; lần chạm hay bấm đánh thức đó không bấm widget. Như bộ giảm nhiệt, đây chỉ là giới hạn trên cho độ sáng
  đang áp dụng, không ghi vào cấu hình. `/api/status` có `scr_rest` (đang nghỉ) và `wake_why` (`chạm`, `nút`,
  `thông báo`), hiện ở Hệ thống › Chẩn đoán.
- **Màn 7" dạng lưới thẻ** (Hệ thống › Màn hình 7", `GET`/`POST /api/grid`, NVS `app`/`grid`, áp dụng ngay): màn rộng
  từ 1024 px chia 8×5 ô 128×120. Chọn mẫu F (camera lớn 768×480, 4 ô bên phải, hàng 8 nút) hoặc G (camera nhỏ 640×360, 3 cột bên phải, 2 hàng bên dưới, toàn ô 1×1), gộp các ô cạnh nhau thành ô lớn hơn nếu muốn (nút "Gộp ô", tách lại bằng "Tách ô"; trừ ô camera), rồi đặt thẻ vào từng ô: camera (chạm để phóng toàn màn, có hiệu ứng mở / thu ~0,35 giây),
  công tắc, rèm / cửa cuốn, nhóm 2–6 nút, cảm biến, cảm biến tổng (mọi số đo của một thiết bị trong một ô, ví dụ nhiệt độ + độ ẩm), cửa / chuyển động, trong nhà (1–4 cảm biến), thời tiết ngoài trời (kèm chất lượng không khí), tỷ giá, chứng khoán,
  giờ và lịch (đồng hồ lật số, thanh giây, tờ lịch, kèm âm lịch tính trên máy, UTC+7), hệ thống, tự động (chạm để bật/tắt kịch bản), camera phụ (chạm để
  màn chính chuyển kênh; ảnh chụp cần bo P4). Thẻ trỏ tới widget theo id như kịch bản; widget bị xoá thì thẻ hiện
  "Chưa gán". Mỗi mẫu nhớ riêng thẻ đã đặt (NVS `app`/`grid_F`, `grid_G`), đổi mẫu rồi quay lại thì thẻ hiện như cũ. Bố cục lưu bằng mẫu A, E cũ tự chuyển sang G, F với các ô gộp sẵn, nhìn y như trước. Chưa lưu gì thì dùng mẫu G với các widget đang có. Bo S3 chưa có màn 7": nút "Xem trước" nhờ thiết bị
  vẽ bố cục 1024×600 (`/api/screen/preview?board=p4_7`).
- **Đổi camera trên màn 7"** (`src/cambar.rs`): tên camera ở giữa mép trên hình; chạm mũi tên hoặc vuốt ngang thì sang
  camera kế tiếp xem được, trong lúc chờ hiện "Đang tải <tên>…". Panel dò từng kênh của đầu thu lúc khởi động và 30 phút một lần (mô tả RTSP của luồng phụ, phải
  là H.264B); kết quả ở `cams` trong `/api/status`. Lựa chọn không lưu: khởi động lại thì về kênh trong cài đặt.
- **Icon của widget** (`src/icons.rs`): thẻ trên màn 7" và bảng thiết bị của màn nhỏ có icon màu, tự chọn theo loại thiết bị
  của gateway, kiểu Apple Home, đơn vị, rồi tới tên ("đèn", "quạt", "nước", "cửa"…). Nhiệt kế đổi màu theo nhiệt độ (dưới 18
  xanh, từ 32 đỏ), cửa đổi hình khi mở. Hình lấy từ Phosphor Icons (MIT), tạo lại bằng `tools/genicons.sh`.
- **Thời tiết ngoài trời** cho thẻ thời tiết: hỏi Open-Meteo (miễn phí, không cần khoá) mỗi 30 phút qua HTTPS, lỗi
  thì thử lại sau 5 phút và giữ số cũ. Chỉ hỏi khi bố cục có thẻ thời tiết và đã nhập toạ độ; toạ độ (làm tròn 4 số
  lẻ) là thứ duy nhất được gửi đi. Cùng toạ độ đó, mỗi giờ hỏi thêm AQI (thang Mỹ) và PM2.5: số tính từ mô hình CAMS, ô
  khoảng 40 km, không phải trạm đo gần nhà; số cũ hơn 3 giờ thì ẩn. Trên thẻ chỉ có mặt cười tới mặt mếu (6 mức) và chỉ số; trang chi tiết ghi đủ chữ.
- **Tỷ giá, giá vàng, bạc, tiền ảo và chứng khoán trên màn 7"** (`src/market.rs`): mỗi thẻ có danh sách riêng, sửa ở chỗ chọn thẻ của ô (tối đa 16 loại
  tiền, vàng, bạc, tiền ảo và 10 mã cho cả màn), mặc định USD và VN-Index. Chạm thẻ thì mở trang chi tiết: bảng tỷ giá, bảng giá vàng, bạc, bảng tiền ảo, hoặc danh sách mã kèm biểu đồ 30 phiên.
  Tỷ giá lấy từ Vietcombank (30 phút một lần từ 8:00 đến 17:00, ngoài giờ 3 giờ một lần). Vàng miếng SJC,
  nhẫn, vàng trang sức, bạc lấy từ trang giá của Phú Quý (nghìn đồng một lượng, so với hôm trước; lỗi thì hỏi PNJ, chỉ có vàng),
  30 phút một lần từ 8:00 đến 20:00. Giá thế giới từ gold-api.com (USD/ounce, đúng giá lúc hỏi, không có tăng giảm), 5 phút một lần. Tiền ảo (10 đồng, USD, thay đổi
  trong 24 giờ) lấy từ Binance 5 phút một lần, lỗi thì hỏi CoinGecko. Giá cổ phiếu và chỉ số từ VPS (3 phút một
  lần trong phiên), lịch sử và nguồn dự phòng từ VNDirect. Đây là các địa chỉ không có tài liệu công khai, có thể đổi bất cứ
  lúc nào. Mã đã chọn được gửi tới VPS và VNDirect. Lỗi thì thẻ giữ số cũ kèm giờ lấy, thử lại sau 5 phút rồi giãn dần tới 1 giờ.
  `GET /api/market/check?s=FPT` hỏi xem mã có thật không, trả `{"ok": true|false}`, 502 khi không hỏi được.
- **Tự chuyển sang điểm phát mạnh hơn** (công tắc trên trang web, `wifi_roam`, mặc định bật): ESP32 chỉ chọn điểm
  phát mạnh nhất lúc kết nối rồi giữ luôn. Khi mạng có nhiều điểm phát cùng tên và sóng yếu hơn −70 dBm liên tục
  2 phút, thiết bị quét một lần (cách nhau ít nhất 10 phút). Thấy điểm phát cùng mạng mạnh hơn ít nhất 15 dB thì
  ngắt kết nối để kết nối lại vào điểm đó. Mỗi lần quét hoặc chuyển đều ghi log (`roam:`). Hằng số ở `src/net.rs`.
- **Pin** (khi có lắp pin Li-ion): đo điện áp qua GPIO8 (ADC1 kênh 7, cầu chia 1:2), quy ra % theo bảng của
  firmware gốc, trung bình 20 s. Hiện biểu tượng + % ở màn hình trạng thái, dòng "Pin" trong bảng thông số,
  nhãn "Pin yếu" trên video khi ≤ 20% (không sạc), huy hiệu pin trên trang web; `GET /api/status` có
  `"battery": {"level", "mv", "charging"}` hoặc `null` nếu không có pin. Lúc đang sạc % đọc hơi cao.
- **Console UART0**: `cfg` (xem cấu hình), `cfg {"key":...}` (gộp + lưu + khởi động lại), `heap` (RAM trong: theo cỡ block, các block lớn nhất, stack từng task), `reboot`.
- OTA 2 slot có rollback: ảnh mới chỉ được đánh dấu hợp lệ sau khi nối được Wi-Fi.

Cấu hình (kể cả mật khẩu Wi-Fi, đầu thu, local key Tuya; mật khẩu người dùng chỉ lưu dạng băm) chỉ lưu trong NVS trên flash của
thiết bị, **không nằm trong repo**. API trả về các trường bí mật dưới dạng `***`. NVS chưa mã hoá: ai cầm được
thiết bị và nối cáp USB vẫn đọc được flash.

Cấu hình lưu trong NVS (`app`/`cfg`) **cùng định dạng JSON với bản C**, nên nạp đè bản Rust lên
thiết bị cũ (không xoá flash) vẫn giữ nguyên cài đặt.

## Màn 3.5" cảm ứng (ILI9488 + XPT2046)

Module SPI 3.5" 480×320 dòng MSP3520 / MSP3521 (lcdwiki): chip màn **ILI9488**, cảm ứng điện trở **XPT2046**, hàng
chân VCC, GND, CS, RESET, DC/RS, SDI(MOSI), SCK, LED, SDO(MISO), T_CLK, T_CS, T_DIN, T_DO, T_IRQ. Bo đề xuất:
**ESP32-S3 DevKit N16R8** (16 MB flash, 8 MB PSRAM, giống bo zhengchen nên dùng chung firmware và bảng phân vùng).

### Nối dây

| Chân trên module | GPIO ESP32-S3 | Ghi chú |
|---|---|---|
| VCC | 5V | module có ổn áp; 3V3 cũng được |
| GND | GND | |
| CS | **10** | |
| RESET | **8** | |
| DC/RS | **9** | |
| SDI(MOSI) | **11** | |
| SCK | **12** | |
| LED | **14** | đèn nền, chỉnh độ sáng được |
| SDO(MISO) | — | **không nối** (ILI9488 không nhả đường này, làm sai dữ liệu) |
| T_CLK | **4** | |
| T_CS | **5** | |
| T_DIN | **6** | |
| T_DO | **7** | |
| T_IRQ | **15** | |
| SD_CS, SD_MOSI, SD_MISO, SD_SCK | — | khe thẻ nhớ, không dùng |
| Nút trái / giữa / phải (tuỳ chọn) | **16 / 17 / 18** | nút nối giữa GPIO và GND |

Cảm ứng chạy trên 5 chân riêng, không chung bus với màn. Muốn đổi chân thì đổi được trên trang web, chỉ cần tránh:
GPIO 26–37 (flash / PSRAM, dùng vào là treo máy), 19 / 20 (USB), 43 / 44 (cổng log), 0 / 3 / 45 / 46 (chân chọn chế độ
khởi động; nối sai có thể làm máy không lên). Trang web chặn các chân không dùng được và chân trùng nhau.

### Lần đầu

1. `tools/build.sh`, rồi cắm DevKit vào cổng **UART** (CH340/CP210x) và nạp (`tools/flash_serial.sh` chỉ dành cho bo
   zhengchen):

   ```sh
   . tools/env.sh
   esptool.py --chip esp32s3 --port /dev/ttyUSB0 -b 460800 write_flash --flash_mode dio --flash_freq 80m --flash_size 16MB \
     0x0 build/bootloader.bin 0x8000 build/partition-table.bin 0xf000 build/ota_data_initial.bin 0x20000 build/domus.bin
   ```

   Bo chưa có cấu hình nên coi như bo zhengchen: màn chưa lên hình, nhưng Wi-Fi cài đặt `Domus-XXXX` (mật khẩu
   `12345678`) vẫn phát.
2. Nối vào Wi-Fi đó, mở http://192.168.4.1 › **Hệ thống › Phần cứng**, chọn **ESP32-S3 + màn 3.5" ILI9488 cảm ứng**
   (chân tự điền theo bảng trên), bấm **Lưu và khởi động lại**. Không có Wi-Fi thì gõ `hw s3_35` trên cổng serial.
3. Màn hiện bước **hiệu chỉnh cảm ứng**: chạm chính xác vào tâm 4 dấu + ở 4 góc, rồi dấu ở giữa để kiểm tra (lệch quá
   10 điểm ảnh thì làm lại). Hiệu chỉnh lại lúc nào cũng được: nút **Hiệu chỉnh cảm ứng** trên trang web, hoặc giữ
   ngón tay trên màn 10 giây.
4. Màu sai: đỏ thành xanh dương thì bật **Đổi màu đỏ và xanh dương**; nền đen thành trắng thì đổi **Đảo màu**. Hình
   có sọc / nhiễu thì hạ **Tốc độ SPI** (mặc định 40 MHz; nhiều module chạy được 60–80 MHz).

### Dùng

- Video phủ cả màn 480×320, nút widget nằm dọc mép phải. **Chạm** vào nút = bấm (rèm: Mở / Dừng / Đóng; công tắc:
  bật / tắt), **vuốt ngang** = sang trang widget kế, **giữ** chỗ khác 1 giây = bảng CPU / RAM / nhiệt độ.
- Không có video: thanh nút ở dưới; tắt camera thì là bảng 6 ô widget, chạm vào ô công tắc để bật / tắt.
- Màn ILI9488 nhận màu 18-bit qua SPI nên mỗi khung là 460 KB: ở 40 MHz tối đa khoảng 10 khung/giây (thời gian gửi
  một khung ở `/api/status` › `frame_ms`). Luồng phụ nên đặt 640×360 hoặc 640×480, 10–12 khung/giây.
- Xoay màn chỉ có 0° và 180°.
- **Xem trước** (trang web › Hệ thống › Phần cứng): thiết bị tự vẽ màn của bo đang chọn trong ô "Loại bo" (kể cả bo
  chưa lắp), có hình camera thật khi camera đang chạy. Chọn màn Camera / Trạng thái / Widget hoặc "Như thiết bị". Bật
  **Bấm thử lên thiết bị thật** (mặc định tắt) thì bấm vào ảnh = chạm, giữ 1 giây = nhấn giữ, kéo ngang ≥ 80 điểm ảnh
  = vuốt; lệnh chạy thật (bật công tắc, mở rèm, đổi kênh…) như chạm trên màn cảm ứng, rồi ảnh tự vẽ lại.
- API: `GET /api/hw` (cấu hình đang chạy / đã lưu / mặc định từng bo), `POST /api/hw` (lưu rồi khởi động lại; sai thì
  400 kèm lý do), `POST /api/touch/cal` (mở bước hiệu chỉnh trên thiết bị). `/api/status` có `board`, `screen`,
  `touch` (`on`, `cal`, `calibrating`, `last` = điểm chạm gần nhất, toạ độ thô và toạ độ màn) và `frame_ms`.
  `GET /api/screen/preview?board=zc154|s3_35&view=video|info|board` (ảnh BMP vẽ ngoài màn, header `X-View` = màn đã
  vẽ; bỏ `view` = như thiết bị), `POST /api/touch/sim {"board","view","ev":"tap|long|swipe","x","y","dir":1|-1}`.
  Lệnh serial: `hw` (xem), `hw s3_35` / `hw zc154` (đặt mặc định của bo), `hw {json}`.

## Cấu trúc

| File | Nội dung |
|---|---|
| `src/main.rs` | khởi động, vòng lặp chính (nút bấm, vẽ màn hình, khởi động lại) |
| `src/board.rs` | cấu hình phần cứng đọc lúc khởi động (NVS `app`/`hw`): loại bo, chân, kích thước màn |
| `src/lcd.rs`, `src/gfx.rs`, `src/font.rs`, `src/fonts/` | ST7789 / ILI9488 qua SPI (polling, có giới hạn thời gian chờ), vẽ hình/chữ, font 4bpp tiếng Việt (16, 22, 30 px; 48 và 72 px chỉ có số cho màn 7") |
| `src/touch.rs` | cảm ứng XPT2046 (bit-bang), cử chỉ chạm / giữ / vuốt, hiệu chỉnh 4 góc (NVS `app`/`touch_cal`) |
| `src/ui.rs` | màn hình trạng thái, thanh nút, toast, nhãn trạng thái cửa |
| `src/grid.rs` | màn 7": lưới thẻ, mẫu bố cục A, E, F, gộp ô (NVS `app`/`grid`), vẽ thẻ, chạm |
| `src/detail.rs` | màn 7": trang toàn màn mở từ thẻ: lịch tháng (âm lịch, ngày lễ), thời tiết hôm nay + 7 ngày tới, chứng khoán và tỷ giá; tự đóng sau 2 phút |
| `src/lunar.rs` | âm lịch Việt Nam (thuật toán Hồ Ngọc Đức, UTC+7) |
| `src/weather.rs`, `src/air.rs` | thời tiết ngoài trời, AQI và PM2.5 từ Open-Meteo cho thẻ thời tiết |
| `src/market.rs`, `src/quotes.rs` | tỷ giá, giá vàng, bạc, tiền ảo và chứng khoán: hỏi nguồn theo giờ giao dịch; vẽ thẻ và trang chi tiết |
| `src/https.rs` | hỏi HTTPS có giới hạn cỡ, giữ kết nối trong một lượt hỏi |
| `src/buttons.rs` | đọc 3 nút (chống dội 30 ms, giữ 1 s) |
| `src/config.rs` | cấu hình + NVS |
| `src/net.rs` | Wi-Fi STA/AP, mDNS |
| `src/web.rs`, `src/web/` | HTTP server, đăng nhập, OTA; trang quản trị `index.html` + font woff2 |
| `src/http.rs` | HTTP client tối giản (Basic/Digest, chunked) |
| `src/rtsp.rs` | RTSP đi ngầm trong HTTP (GET + POST cùng `x-sessioncookie`), tách RTP H.264 (FU-A, STAP-A) |
| `src/cam.rs` | luồng Dahua → H.264 → màn hình |
| `src/tuya.rs` | Tuya LAN 3.3 |
| `src/console.rs` | console UART |
| `src/sysmon.rs` | CPU / RAM / nhiệt độ |
| `src/battery.rs` | đo pin (ADC GPIO8) + trạng thái sạc |
| `src/presence.rs`, `src/motion.rs`, `components/eye_shim` | bo 7": camera nhỏ trên bo nhận ra chuyển động để màn sáng hơn |
| `src/tune.rs` | độ sáng, màn nghỉ khi không dùng, tiết kiệm điện Wi-Fi, giới hạn fps hiển thị |
| `src/nvr.rs` | đọc/ghi cấu hình luồng phụ trên đầu thu, danh sách kênh, ảnh chụp |
| `src/widgets.rs` | danh sách widget Tuya / gateway Zigbee (lưu NVS `app`/`widgets`, tự tạo từ cấu hình cửa cuốn cũ) |
| `src/zgw.rs` | client gateway Zigbee: WebSocket `/api/v1/events` + lệnh HTTP, khoá API |
| `src/rules.rs` | tự động: kịch bản, lịch chạy, lịch sử |
| `src/homekit.rs`, `components/hk_shim`, `components/homekit` | cầu nối Apple Home: widget → phụ kiện HomeKit |
| `src/notify.rs` | thông báo Telegram: theo dõi widget / kết nối / pin, hàng đợi, HTTPS tới Bot API |

## Build

Cần toolchain Xtensa Rust (`espup install --targets esp32s3 --std`; trên macOS Intel bản cuối có
sẵn là `--toolchain-version 1.90.0.0`), `ldproxy` (`cargo install ldproxy`) và ESP-IDF 5.5
(mặc định `/Volumes/MDATA/esp/esp-idf` nếu có, không thì `~/esp/esp-idf`; đổi bằng `IDF_PATH`).
`tools/build.sh` tự cài những phần còn thiếu ở lần chạy đầu (`tools/setup.sh`; gói hệ thống như cmake, ninja thì nó in lệnh `apt` để tự chạy).

```sh
tools/build.sh                 # bản S3 -> build/{bootloader,partition-table,ota_data_initial,domus}.bin
tools/flash_serial.sh          # nạp qua CH340 (bật nguồn ở chế độ download, giữ BOOT)
tools/ota.sh [host]            # git pull + build + nạp qua Wi-Fi; OTA_AUTH=<mật khẩu>, OTA_USER=<tên> của một quản trị
python3 tools/boot_and_cfg.py '{"wifi_ssid":"...","wifi_pass":"..."}'   # cấu hình qua serial
```

### Bản ESP32-P4 (bo 7" Guition JC1060P470C)

Đang làm theo `plans/P4_7INCH_PLAN.md`. Hiện tại: build và khởi động được, Wi-Fi chạy qua con ESP32-C6 trên bo
(`esp_wifi_remote` + `esp_hosted`, SDIO), web, AP cài đặt và console serial chạy được. Màn 7" JD9165 1024×600 qua
MIPI-DSI (`src/dsi.rs`) hiện giao diện lưới. Cảm ứng điện dung GT911 không cần hiệu chỉnh. Video chưa phóng bằng PPA
(giai đoạn 5).

```sh
tools/build.sh --chip esp32p4                  # -> build/esp32p4/{bootloader,partition-table,ota_data_initial,domus}.bin
CHIP=esp32p4 bash tools/flash_serial.sh        # nạp qua cổng USB của bo (USB-Serial/JTAG, /dev/ttyACM0)
```

- Chip P4 revision v3.x cần ESP-IDF ≥ 5.5.2. Bản P4 dùng `~/esp/esp-idf-v5.5.7` (đổi bằng `P4_IDF_PATH`), bản S3 vẫn
  dùng v5.5.1. `tools/setup.sh` tự tải cả hai khi cần.
- sdkconfig: `sdkconfig.defaults` dùng chung, `sdkconfig.defaults.esp32s3` / `.esp32p4` riêng từng chip.
- Bootloader P4 nằm ở 0x2000 (S3 ở 0x0). Log và console ra cổng USB-Serial/JTAG.
- Mức xung CPU trên web giữ số của S3: "240" = 400 MHz, "160" = 200 MHz, tự động hạ xuống 100 MHz.

Bảng phân vùng tuỳ biến (`partitions.csv`, 2 slot OTA 7,44 MB; v0.7.46–v0.7.96 là 6 MB, trước đó 4 MB, đổi bảng phải nạp qua cáp) được ghi lúc nạp; esp-idf-sys không
dùng `CONFIG_PARTITION_TABLE_CUSTOM`.

Font sinh lại bằng `tools/genfont.py <font.ttf> <px> font_16 src/fonts/font_16.rs`
(Be Vietnam Pro, SIL OFL 1.1).
