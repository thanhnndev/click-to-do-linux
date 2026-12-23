# Design, measurements, limits

## Decisions

- **A short-lived program, no daemon.** It is up and connected to the compositor within about two milliseconds, so staying resident
  would gain nothing and cost memory all day. After copying, a second process keeps the clipboard's content, because
  Wayland needs the program that copied: 3.6 MB resident, 0.2 MB of it private, asleep, gone when something else is
  copied.
- **An options file, no settings window yet.** There are four options. `click-to-do settings` opens
  `~/.config/click-to-do/click-to-do.conf` in the user's editor, with every option explained in it. A window would need a toolkit or
  far more own drawing code for things changed once.
- **Privacy.** The picture and the text exist in memory only (`memfd`, pipes). Nothing is logged or written, except a
  picture the user saves. A clipboard manager sees what is copied, like any other copy.
- **Capture:** `ext-image-copy-capture-v1` into shared memory. **Overlay:** `wlr-layer-shell`, own drawing on the CPU at the
  screen's real pixels, repainting only what changed. **Clipboard:** `ext-data-control-v1`.
- **Compositors.** Everything uses protocols, except which screen has the focus: that is one function,
  `compositor::focused_output`, which knows Umbriel. Elsewhere the first screen is taken.
- **Reading text:** the system's Tesseract 5, opened at run time, with `tessdata_fast` for Vietnamese and English. Every line
  is read once by each and the readings are joined: marks from the Vietnamese one, look-alike Latin letters (l, I, 1) from the
  English one. This beats Tesseract's own `vie+eng`. A reader for the NPU: [assessment](RECOGNISER.md).
- **QR codes:** the system's zbar, optional.

## Finding text on the NPU

The model is PP-OCRv5 mobile detection (Apache-2.0, 4.8 MB, the original file). The NPU stack of g14d (`g14d-xdna`, `g14d-npu`)
cannot run it as it is. Four steps make it fit; each was checked for lost lines before the next.

1. **The same network, rewritten** (`slim.rs`). Ten gates (mean over the picture, two small layers, a factor per channel) become
   constants, measured once. The first layer reads 2×2 pixels as channels instead of taking strides, the last enlargement
   is left as channels, additions and branches without an activation are merged into the convolutions around them. With a
   picture's own gates the result is the original's to 0.0002 on values up to 67.
2. **Pieces.** 320×384 pixels with 16 pixels of overlap, one per column of the NPU. Eight cover a 2880×1800 screen at 2×.
3. **Integers** (`quant.rs`). 8 bits, a scale for every channel. The ranges come from made-up screens and about 60 pictures
   from this machine's documentation folders; only the ranges are kept (`detector.cal`).
   A lesson: values are stored with an offset, so padding must be *the stored form of zero*, not 0. Wrong padding cost
   little on the made-up screens and most of the lines on others. Hence the check on unrelated pictures, `examples/slim.rs same`.
4. **The design** (`npu.rs`). 28 stages on 32 cores, built by `click-to-do setup` with aiecc and Peano in 20 s. Setup compares the
   NPU's answer with the reference bit for bit and refuses the design if one value differs.

Without a design, without an NPU, or when a dispatch fails or takes too long, the original network runs on the CPU.

New in `g14d-npu` / `g14d-xdna` for this: HardSwish, nearest enlarging ×2, 5×5 depthwise with stride 2, padding that is
not zero, one input per column, several entry points in one context, context priority. Existing designs keep their build
keys and are not rebuilt.

### Sharing the NPU

The NPU runs one program at a time, and G14 Mic needs it for 5 ms in every 10. A look at the screen is therefore five
dispatches of 1.1 to 2.5 ms with short pauses, and the context is closed right after. Late hops of the microphone's filter,
counted by g14d's own test (`mic-load`):

| With the filter running | late hops |
|---|---|
| nothing else | 0 of 800 |
| a full capture's work, again and again, a new context each time | **0 of 2500** |
| looks back to back, no rest | 0 of 800 |
| the camera's work and captures | **0 of 1501** (camera 30 fps, no frame lost) |
| the camera's work and looks back to back | 0 of 1501 |

Constant looks raise a hop's p99 from 6.0 to 8.2 ms; 10 is the limit. The context asks for low priority, which made no measurable
difference. With *two* microphone filters and the camera the NPU is full: looks then time out and the CPU takes over.

### Is it worth it?

For a single capture the NPU is **not faster**. The look itself is (18–20 ms against 51–68 ms), but a new process has to open the
NPU first: 55–60 ms, and about 150 ms more when it was asleep, which it is 5 s after its last use. What it saves is work: 2.7
instead of 4.0 seconds of CPU time per capture. Memory is the same. `detector = cpu` in the options chooses the other way.
Energy was not measured. A reader on the NPU would share the opening and change this balance.

## Measured (2026-12-22, Ryzen AI 9 HX 370)

Accuracy on made-up screens, light and dark windows, sans and monospace, 13.5–19 px, Vietnamese and English mixed. "Marked
letters" are those with a tone or vowel mark, and đ.

| | 2560×1600, 1.5×, CPU | NPU | 2880×1800, 2×, CPU | NPU |
|---|---|---|---|---|
| lines | 396 | 396 | 324 | 324 |
| characters right | 99.60 % | 99.45 % | 99.51 % | 99.48 % |
| **marked letters right** | **98.94 %** of 3387 | **98.79 %** | **98.88 %** of 2757 | **98.88 %** |
| lines without any error | 92.4 % | 90.9 % | 90.7 % | 91.0 % |
| lines missed / made up | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| find, p50 / p99 ms | 68 / 79 | 20 / 22 | 51 / 60 | 18 / 20 |

On nine screenshots of the Python version (186 lines found by the original network, no known truth) the integer network misses
8 of them, the rewritten one in floating point 6.

A box grows from the core the network marks, but only half the way to the next line. Before that (1.0.0) the boxes of dense lines took in
parts of their neighbours. A photographed page with 8 lines, at 40 places and five sizes on a 2880×1800 screen (20 520 characters): wrong
characters 811 → 49 with the NPU, 348 → 53 with the CPU. The made-up screens above stay the same within 0.06 points.

From start to screen, in a private headless Umbriel at 120 Hz with a made-up desktop; p50 / max in ms:

| | 2560×1600, CPU | NPU awake | 2880×1800, CPU | NPU awake | NPU asleep (3 runs each) |
|---|---|---|---|---|---|
| **frozen picture on the screen** | 27 / 32 | 26 / 27 | 30 / 36 | 31 / 32 | 28–32 |
| text found | 108 / 112 | 123 / 240 | 89 / 94 | 124 / 284 | 262–280 |
| **text can be clicked** | 330 / 334 | 342 / 460 | 289 / 335 | 324 / 489 | 481–506 |

12 runs at 2560×1600, 10 at 2880×1800; the first of each NPU series found it asleep, hence the maxima. Memory: 310 MB at the peak
for a fraction of a second (eight readers with their own data), about 75 MB while the overlay stays open.

The Python version needed 560–770 ms for 15–18 lines. Tesseract alternatives at 2560×1600: Arch's language data
instead of `tessdata_fast` 98.55 % marked letters; `vie+eng` as one reader 97.55 %.

## Limits

- **Links can be read wrong.** Whole web addresses came out without an error in 48–93 % of the cases for ordinary ones, and in
  3 of 64 for one with `Il1O0` in it. The bar shows the address before it is opened; look at it. QR codes have no such errors.
- A single word below a link, with no longer line near it, is taken as the rest of the link: nothing on the screen tells them apart.
- A region that touches a line takes the whole line's text.
- Text under about 10 px (logical) goes missing. Text that runs down the page, handwriting and other languages are not handled.
- Only Umbriel was tried. GNOME has no `wlr-layer-shell`: it cannot work there.
- With two screens the focused one is taken (tested with two virtual screens). Turned screens work.

## Not verified

- The owner's real session. Real programs' text (browser font smoothing, pictures, terminals) may read worse.
- HDR: captures get an 8-bit SDR picture while HDR is on; colours with HDR on are unchecked.
- Whether the browser gets the focus after "Open" (the activation token is passed on, tested with a stand-in).
- Another NPU than the XDNA2 of this machine, and another driver version.

## What the Python version has and this one does not

- The workbench: tasks, notes, Pomodoro, water and movement reminders.
- Local AI: translate, explain, ask (Ollama or an OpenAI-compatible server).
- Subject cutout and background blur.
- The settings window: shortcut writer with conflict check, model manager, diagnostics; tray icon and `bar-status`.
- Vietnamese interface, light theme.
- The daemon's cache, which shows the same screen's text at once when opened again.
- Shortcuts and focus detection for Niri, Hyprland, Sway, River, labwc, KDE.
- `install`, `uninstall`.

## Licence

GPL-3.0-or-later, as before. PyQt6 was the reason for the GPL; this version does not use it and contains no third-party
GPL code, so its owner could choose another licence.

## Movement

The overlay fades in (150 ms) and out (110 ms), words light up from top to bottom, the bar and the note slide a few pixels.
Input never waits for it, and the action starts before the window has faded. `animations = off` in the options stops it.

- Opening and closing are one number a frame for the compositor (`wp_alpha_modifier_v1`); without that protocol the window is
  just there. Everything else is painted here, only where something changed (`motion.rs`, `draw.rs`).
- The aurora along the screen edge is a 240×150 picture on a subsurface that the compositor stretches (`aurora.rs`), 30 a second,
  brighter while the screen is read. It costs under 1 % of one core and stands still after 20 s without input. Not shown while
  colours are picked. When something is picked it leaves the edge and gathers around the selection (under half a
  second, on a spring, so it follows a drag), flares up on arrival, and goes back when nothing is picked.
- Measured at 2880×1800, 120 Hz, headless Umbriel, on a machine busy with other builds: frames 8.3 ms apart (p95 11), painting
  p50 1.5, p95 7.5 ms. At rest only the aurora moves.

## E-mail addresses and phone numbers

`contact.rs` takes Vietnamese numbers by prefix and length (mobile, landline, 1800/1900) and others only with a `+`. Numbers after
words such as STK, account or order are left alone, as are money and dates. A mail address that wraps over two lines is not joined.
