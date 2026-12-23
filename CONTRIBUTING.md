# Contributing

Thanks for helping. Bug reports, compatibility reports and patches are welcome.

## Before you start

- It is tested on one machine only, so reports from another distribution or
  compositor are especially valuable. Add the output of `click-to-do check`.
- Open an issue first for larger changes so the direction can be agreed.

## Development

Needs Rust 1.90, `tesseract` and a Wayland session (see the README).

```bash
packaging/data/fetch-data.sh
cargo run --release -- capture
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

`crates/click-to-do/src/` is the app; `examples/stage.rs` shows made-up windows
and plays mouse and keyboard for tests. How it works: [docs/DESIGN.md](docs/DESIGN.md).

## Guidelines

- Keep code in the style of the surrounding code.
- Do not claim performance numbers you have not measured. Put measurements in
  docs with the machine and conditions.
- Do not add emoji to docs or UI strings.
- The picture and the text stay in memory: nothing in logs or files.
- Screenshots come from the made-up desktop of `examples/stage.rs`, so no
  private content is published.

## Pull requests

1. Fork and create a branch from `master`.
2. Make a focused change; update docs if behavior changes.
3. Test it on your setup and say which distro and compositor you used.
4. Open a pull request describing the change and how you tested it.

By contributing you agree that your work is licensed under GPL-3.0-or-later.
