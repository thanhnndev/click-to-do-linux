# Credits & Third-Party Licenses

**Click to Do for Linux** is an independent open-source project and is **not affiliated with, endorsed by, or sponsored by Microsoft**. "Click to Do" is a feature name of Windows 11; this project is an unofficial Linux re-implementation of the interaction concept.

Copyright © 2026 thanhnndev. Licensed under the [GNU GPL v3.0 or later](LICENSE).

## What it uses

| Component | Used for | License |
| :--- | :--- | :--- |
| [PP-OCRv5 mobile detection](https://github.com/PaddlePaddle/PaddleOCR) | finding text | Apache-2.0 |
| [Tesseract OCR](https://github.com/tesseract-ocr/tesseract) + [tessdata_fast](https://github.com/tesseract-ocr/tessdata_fast) | reading Vietnamese and English | Apache-2.0 |
| [zbar](https://github.com/mchehab/zbar) (optional, opened at run time) | QR codes and bar codes | LGPL-2.1 |
| [g14d](https://github.com/thanhnndev/g14d) | the NPU driver interface and kernels | MIT |
| Rust crates in `Cargo.lock` | Wayland, keyboard map, fonts, PNG | permissive licences |

The Python version up to [v0.5.0](https://github.com/thanhnndev/click-to-do-linux/tree/v0.5.0) used other libraries; its credits are there.
