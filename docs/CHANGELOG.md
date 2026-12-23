# Changelog

## 1.0.2 (2026-12-23)

- The end of a sentence and the first word of the next line ("socks." and "Settings") no longer make a link.
- A link no longer takes in the word below it when that word begins a sentence or would have fitted on the link's line. Links that
  wrap over lines are still joined.

## 1.0.1 (2026-12-23)

- Dense or slightly slanted text (photos of documents, small line spacing) is read much better: the box of a line no longer takes in
  parts of the lines above and below it.

## 1.0.0 (2026-12-23)

Written new in Rust: only the screen tools, no background program, no Python.

- A shortcut freezes the screen; click text, links, QR codes, e-mail addresses or phone numbers, drag a region, pick a colour.
- Text is found on the NPU of AMD Ryzen AI processors, on the CPU elsewhere.
- Round, moving interface; the aurora along the screen edge gathers around what is picked. `animations = off` stops it.
- [g14d](https://github.com/thanhnndev/g14d) can start it from G14 Settings, and lends its NPU code.
- Gone, still in v0.5.0: workbench, Pomodoro, notes and tasks, local AI, cutout, settings window, tray icon, Vietnamese interface, light
  theme, copying without spaces or accents, writing the shortcut into the compositor's settings.
- The options are in a new file; `click-to-do settings` opens it.
- Known limit: small text on 1× and 1.5× screens can be misread by a letter.

## v0.5.0 (2026-10)

### Text toolbar sub-menu
- `ui/action_bar.py`: a labelled **More** button (chevron) opens a second row under the text toolbar. It replaces the old "⋯" menu; open/closed state is remembered between selections.
- Sub-toolbar toggles (pill buttons, applied to the Copy button and Ctrl+C): **Remove line breaks** (moved from beside Copy, region selections only), **Remove spaces** (phone numbers, emails, codes) and **Remove accents** (Vietnamese-aware, `đ`/`Đ` included).
- **Summarize** and **Rewrite** moved from the "⋯" menu into the sub-toolbar.
- Image regions that contain text get the same sub-toolbar copy options (without Summarize/Rewrite).
- `ai/entities.py`: new `strip_spaces()` and `strip_accents()`; `ui/icons.py`: `chevron_down`/`chevron_up`; new i18n keys (`more`, `more_options`, `strip_spaces`, `strip_accents`).
- Tests: sub-toolbar transforms and visibility in `tests/test_text_actions.py`.

## 2026-10 (overlay border)

### Wave border (current)
- `ui/aurora.py`: border is now an **undulating wave only** — no square outline, no concentric rings. Inner edge of the glow is a travelling sine wave that bobs in/out like an ocean swell.
- Two stacked wave layers (strong + faint, different counts/phase) so gaps between crests are filled.
- Tunables (AuroraSpec): `glow_depth=18`, `wave_amplitude=4`, `wave_count=5.0`, second layer `amplitude=2.5`, `count=7.0`, `strength=0.35`.
- Colour travels along the wave (Copilot palette).
- Perf: pure vector slices, ~1–2 ms/frame at 1080p.

### Iterations (for context)
1. `7c426b1` — first attempt: conic gradient + rim 6.5px + glow 84px. Read as "3 concentric rings", no wave feel.
2. `f4d0d10` — texture-based wave (arc-length, corner patch, 1.8 ms/frame). Still judged "terrible".
3. `e7f475c` — restored rotating rainbow conic (thicker, deeper glow). User: "Wave đâu? không cần hình vuông".
4. `137515e` — undulating wave on inner side, no square outline.
5. `353251f` — second faint wave layer, reduced max amplitude, uniform heights.
6. `1129aec` — remove square border entirely, wave only, shorter & denser.
7. `c0915e2` — denser & shallower waves, closer crest-trough gap.

### Docs
- `docs/DESIGN_CONTRACT.md` §1.6 rewritten for the wave border (tokens + rules).
- Tests: `tests/test_aurora_border.py` (7 cases).
PY
## Image processing UX (overlay)
- While running remove_bg / blur_bg: keep the capture frame open and draw a
  processing border + "Đang xử lý..." label over the selected region.
- After the task finishes: do not close the frame; instead render the
  processed result in place of the original crop (so the user can review/copy).
  Result is still copied to clipboard (and saved for cutout).
- New i18n key: "processing".

### Image processing UX (revised)
- Processing border now uses the same animated aurora wave as the screen border
  (scoped to the selection rect) instead of a static hue-per-side border.
- Loading overlay now covers the entire captured image (dimming + animated
  spinner + pulsing label), not just the selection.
- When done: frame stays open and the processed result is composited onto the
  background (crop region replaced), so the result is seen in full context.
