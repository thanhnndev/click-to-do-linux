# Click to Do for Linux (Rust)

English | [Tiếng Việt](README.vi.md)

Made by [thanhnndev](https://github.com/thanhnndev) · [Sponsor on GitHub](https://github.com/sponsors/thanhnndev) · sister app of [g14d](https://github.com/thanhnndev/g14d)

> Written new in Rust: the screen tools only. The Python app with the workbench, Pomodoro, local AI and cutout is
> [v0.5.0](https://github.com/thanhnndev/click-to-do-linux/releases/tag/v0.5.0); [what is missing here](docs/DESIGN.md#what-the-python-version-has-and-this-one-does-not).

A shortcut freezes the focused screen. Click text, links and QR codes, drag a region, pick a colour. No Python, no
background program: it starts, does its work and ends. Vietnamese is read with its tone marks. Text is found on the NPU of
AMD Ryzen AI processors, or on the CPU where there is none.

![The overlay on a made-up desktop: found text stays bright, links are underlined, a region is selected](assets/screenshots/rust-overlay.jpg)

| Input | Does |
|---|---|
| Click | choose a line, link, e-mail address, phone number or QR code; a bar offers Copy, Open, Search the web, Write e-mail, Call (with a program for calls installed) |
| Double-click | copy it and close |
| Shift+click / Shift+drag | add lines / choose the words in a region; "One line" joins them when copied |
| Drag | choose a region: copy or save the picture, copy its text, or copy it redacted |
| Ctrl+C, Ctrl+A, Ctrl+F | copy, choose all lines, find text (`duong` also finds `đường`) |
| C, middle click | colour picker with loupe and HEX; copy the colour under the pointer |
| Esc, right click | close |

## Commands

| Command | |
|---|---|
| `click-to-do capture` | freeze the focused screen |
| `click-to-do color` | the same, starting with the colour picker |
| `click-to-do settings` | open the options file (search engine, folder for pictures, darkening, NPU or CPU) |
| `click-to-do setup` | build the text detector for the NPU, once, about 20 s |
| `click-to-do check` | what works here |

## Install

Tested on one machine: CachyOS, Umbriel, Ryzen AI 9 HX 370.

Arch / CachyOS, with the model and language data in the package:

```bash
cd packaging/arch && makepkg -si
```

From a checkout: Rust 1.90, `tesseract`; optional: `zbar` for QR codes. The NPU driver and kernels are two crates of
[g14d](https://github.com/thanhnndev/g14d), which cargo fetches by itself.

```bash
cargo install --path crates/click-to-do
```

The text detection model and the language data (9.5 MB, Apache-2.0, checked by sha256):

```bash
packaging/data/fetch-data.sh
```

With an NPU, the MLIR-AIE and Peano toolchain and access to `/dev/accel/accel0`:

```bash
click-to-do setup
```

Key bindings for Umbriel (`~/.config/umbriel/config.toml`):

```toml
[keybinds]
"Mod+S" = { action = "spawn click-to-do capture", repeat = false }
"Mod+Shift+C" = { action = "spawn click-to-do color", repeat = false }
```

It needs a Wayland compositor with `wlr-layer-shell`, `ext-image-copy-capture` and `ext-data-control`. Only Umbriel was
tried. GNOME has no `wlr-layer-shell` and will not work.

## Limits

Small text on a 1× or 1.5× screen can be misread by a letter, mostly `l` and `1`. Look at a web address before opening it.

## Works with g14d

[g14d](https://github.com/thanhnndev/g14d) is the companion app for the ROG Zephyrus G14. Its NPU code runs the text detector here, and
G14 Settings has a button (General) that starts Click to Do (in g14d after v0.3.0). Each app works without the other.

## Privacy

The picture and the text exist in memory only. Nothing is logged or written, except a picture you save. "Open" and "Search
the web" hand what you chose to your browser.

## More

- [How it is made, measurements, limits](docs/DESIGN.md)
- [A text reader on the NPU: assessment](docs/RECOGNISER.md)

## Support

- [GitHub Sponsors](https://github.com/sponsors/thanhnndev)
- [Ko-fi](https://ko-fi.com/thanhnndev)

## License

GPL-3.0-or-later. Not affiliated with Microsoft; "Click to Do" is a Windows 11 feature name used descriptively.
