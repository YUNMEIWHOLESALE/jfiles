# Contributing

Thank you for helping. Bug reports, translations, ideas and code are all welcome, in English or Chinese (中文也可以).

## Fix or add a translation

1. The code holds the English text; every other language is one file in `crates/core/lang/`.
2. To fix a sentence, edit its value. Keep `{}`, `{0}` and `{1}`; their order may change.
3. To add a language, copy `ja.json`, translate the values, and add one line to `LANGS` in `crates/core/src/lang.rs`. If it needs another font, add that to `FONTS` in `app/src/os.rs`.
4. `cargo test -p jfiles-core lang` tells you if anything is missing.

## Find your way around

- `crates/core` does everything that touches the disk. It has no interface and is fully testable.
- `app` is the egui interface. Views only produce `Cmd`, background threads only send `Msg`, and both meet in `app/src/app.rs`. The UI thread never touches the disk.
- New text on screen goes through `tr!("…")`, or `key!("…")` inside constant tables. A test fails when a language lacks it.

## Rules that do not bend

People trust this program with their files, so a change must not break any of these:

1. Never overwrite and never delete permanently.
2. Everything that changes the disk goes through `ops::run`, which writes the undo journal first.
3. Never follow links in anything recursive.
4. The AI only proposes. Each step is checked in `ai.rs` and approved by a person.
5. No API keys and no pay-per-use calls.

Add a test in `crates/core/tests/core.rs` when you change file handling.

## Test the interface

`cargo build -p jfiles --features drive`, then run it with `JFILES_DRIVE=script.txt`. It opens off-screen, follows the script and saves screenshots; the commands are listed at the top of `app/src/drive.rs`.

See what an AI would plan for a folder without touching it:

```
cargo run -p jfiles-core --example plan -- claude /path/to/folder "" peek
```

## Pull requests

Keep them small, say what changes for the user, and add a screenshot for anything visible. CI runs the tests on all three systems. By contributing you agree that your work is released under the MIT license.
