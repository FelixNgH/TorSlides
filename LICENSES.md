# LICENSES — TorReader Slides

Danh sách thành phần bên thứ ba đi kèm app và giấy phép của chúng.
(Bản này đi kèm bộ cài portable M6; hộp thoại About của app trở tới tệp này.)

## PDFium (bản chạy sẵn)
- **Nguồn**: build sẵn của https://github.com/bblanchon/pdfium-binaries, release `chromium/8100`, gói `pdfium-win-x64.tgz` (bản lưu trong `vendor/pdfium/`).
- **Giấy phép**: PDFium — BSD-3-Clause (Chromium). Bản chép: `vendor/pdfium/licenses/pdfium.txt` và https://pdfium.googlesource.com/pdfium/+/main/LICENSE
- **Cách đóng gói**: `pdfium.dll` đặt cạnh file chạy, nạp động lúc chạy.

## Slint UI toolkit
- **Nguồn**: https://slint.dev (crate `slint`).
- **Giấy phép chọn dùng**: Slint **Royalty-Free Desktop License** (không dùng bản GPL). Điều kiện: app phải hiển thị dòng **"Made with Slint"** trong hộp thoại About và kèm LICENSES.md — hộp thoại About (bấm 'TorReader Slides' trên thanh trên hoặc 'torreader.cloud' ở footer) hiển thị dòng 'Made with Slint'. Chi tiết: https://slint.dev/license

## pdfium-render (Rust binding)
- **Nguồn**: https://crates.io/crates/pdfium-render
- **Giấy phép**: MIT OR Apache-2.0.

## Font Be Vietnam Pro
- **Nguồn**: https://fonts.google.com/specimen/Be+Vietnam+Pro (repo google/fonts, thư mục `ofl/bevietnampro`).
- **Giấy phép**: SIL Open Font License 1.1. Các tệp: `assets/fonts/BeVietnamPro-{Regular,Medium,SemiBold,Bold}.ttf`.

## Skia (renderer của Slint)
- **Nguồn**: https://skia.org (liên kết tĩnh qua skia-bindings).
- **Giấy phép**: BSD-3-Clause.

## rfd (hộp thoại mở/lưu tệp)
- **Nguồn**: https://crates.io/crates/rfd
- **Giấy phép**: MIT.

## zip (đọc/ghi .pdfsl)
- **Nguồn**: https://crates.io/crates/zip
- **Giấy phép**: MIT.

## image + png (xuất PNG/JPEG)
- **Nguồn**: https://crates.io/crates/image
- **Giấy phép**: MIT OR Apache-2.0.

## lopdf (xuất PDF vector)
- **Nguồn**: https://crates.io/crates/lopdf
- **Giấy phép**: MIT.

## serde / serde_json
- **Nguồn**: https://serde.rs
- **Giấy phép**: MIT OR Apache-2.0.

## fontdue (vẽ chữ lên ảnh xuất)
- **Nguồn**: https://crates.io/crates/fontdue
- **Giấy phép**: MIT OR Apache-2.0.

## Tài nguyên thương hiệu
- **Baloo 2** (SIL OFL 1.1) — `assets/brand/fonts/OFL-baloo2.txt`
- **Be Vietnam Pro** (SIL OFL 1.1) — `assets/brand/fonts/OFL-bevietnampro.txt`
- **Lucide icons v1.61.0** (ISC) — `assets/brand/LICENSE-lucide-ISC.txt`
- **tor.svg logo TorReader** — `assets/brand/logo/tor.svg`
