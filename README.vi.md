# Click to Do cho Linux (Rust)

[English](README.md) | Tiếng Việt

> Đây là nhánh `rust-rewrite`: phần công cụ màn hình, viết mới bằng Rust. Bản Python có bàn làm việc, Pomodoro, AI cục bộ và
> tách nền nằm ở `master`; [những gì bản này chưa có](docs/DESIGN.md#what-the-python-version-has-and-this-one-does-not).

Một phím tắt đóng băng màn hình đang dùng. Bấm vào chữ, liên kết, mã QR, kéo chọn vùng, lấy màu. Không cần Python, không
chạy nền: chương trình mở lên, làm xong rồi thoát. Tiếng Việt được đọc đủ dấu. Việc tìm chữ chạy trên NPU của bộ xử lý AMD Ryzen
AI, hoặc trên CPU nếu máy không có NPU.

![Lớp phủ trên một màn hình dựng sẵn: chữ tìm thấy được giữ sáng, liên kết được gạch chân, một vùng đang được chọn](assets/screenshots/rust-overlay.jpg)

| Thao tác | Tác dụng |
|---|---|
| Bấm | chọn một dòng, liên kết, địa chỉ email, số điện thoại hoặc mã QR; thanh công cụ có Chép, Mở, Tìm trên web, Soạn thư, Gọi (khi máy có ứng dụng gọi điện) |
| Bấm đúp | chép rồi đóng |
| Shift+bấm / Shift+kéo | thêm dòng / chọn các từ trong một vùng; "One line" nối chúng thành một dòng khi chép |
| Kéo | chọn vùng: chép hoặc lưu ảnh, chép chữ trong vùng, hoặc chép ảnh đã che |
| Ctrl+C, Ctrl+A, Ctrl+F | chép, chọn mọi dòng, tìm chữ (`duong` cũng tìm ra `đường`) |
| C, bấm chuột giữa | lấy màu với kính lúp và mã HEX; chép màu dưới con trỏ |
| Esc, bấm phải | đóng |

Giao diện hiện chỉ có tiếng Anh.

## Lệnh

| Lệnh | |
|---|---|
| `click-to-do capture` | đóng băng màn hình đang dùng |
| `click-to-do color` | như trên, bắt đầu bằng công cụ lấy màu |
| `click-to-do settings` | mở tệp tuỳ chọn (máy tìm kiếm, thư mục lưu ảnh, độ tối, NPU hay CPU) |
| `click-to-do setup` | dựng bộ tìm chữ cho NPU, làm một lần, khoảng 20 giây |
| `click-to-do check` | xem phần nào hoạt động trên máy này |

## Cài đặt

Mới thử trên một máy: CachyOS, Umbriel, Ryzen AI 9 HX 370. Chưa có gói cài.

Cần Rust 1.90 và `tesseract`; tuỳ chọn `zbar` cho mã QR. Hiện tại, để biên dịch còn cần mã nguồn
[g14d](https://github.com/thanhnndev/g14d) ở đường dẫn ghi trong `crates/click-to-do/Cargo.toml` (phần điều khiển NPU).

```bash
cargo install --path crates/click-to-do
```

Mô hình tìm chữ và dữ liệu ngôn ngữ (9,5 MB, Apache-2.0, có kiểm tra sha256):

```bash
packaging/data/fetch-data.sh
```

Nếu máy có NPU, bộ công cụ MLIR-AIE và Peano, và quyền dùng `/dev/accel/accel0`:

```bash
click-to-do setup
```

Phím tắt cho Umbriel (`~/.config/umbriel/config.toml`):

```toml
[keybinds]
"Mod+S" = { action = "spawn click-to-do capture", repeat = false }
"Mod+Shift+C" = { action = "spawn click-to-do color", repeat = false }
```

Cần một trình quản lý cửa sổ Wayland có `wlr-layer-shell`, `ext-image-copy-capture` và `ext-data-control`. Mới chỉ thử
Umbriel. GNOME không có `wlr-layer-shell` nên không chạy được.

## Riêng tư

Ảnh màn hình và chữ chỉ nằm trong bộ nhớ. Không ghi ra đĩa hay nhật ký, trừ ảnh bạn chủ động lưu. "Open" và "Search the web"
chuyển phần bạn chọn cho trình duyệt.

## Thêm

- [Cách làm, số đo, giới hạn (tiếng Anh)](docs/DESIGN.md)
- [Đánh giá bộ đọc chữ trên NPU (tiếng Anh)](docs/RECOGNISER.md)

GPL-3.0-or-later. Không liên quan tới Microsoft; "Click to Do" là tên tính năng của Windows 11, dùng để mô tả.
