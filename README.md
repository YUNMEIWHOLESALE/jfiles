# JFiles

A fast, small file manager for Windows, macOS and Linux, written in Rust. It shows what fills your disk, finds duplicates, compares folders, and lets the AI you already subscribe to tidy a messy folder. You see the plan before anything moves, and one click puts it all back.

[繁體中文說明](docs/README.zh-TW.md) · [Download](../../releases/latest) · [Contribute](CONTRIBUTING.md)

![Home page](docs/img/home.png)

## What it does

| You want to | Where |
|---|---|
| See what takes up space | Free up space → What takes the most. A tree, largest first, with a share and a bar on every row |
| Tidy a folder with AI | AI tidy. It notices what is messy on your own computer first; the AI then proposes a plan you can edit, approve and undo |
| Find files | Ctrl+F: part of a name (`*` and `?` work), extension, date, size |
| See recent changes | Recent: today, 3, 7, 30 days, a year, or your own dates |
| Find duplicates | Free up space → Find duplicates. Compares size, then both ends, then every byte. At least one of each always stays |
| Compare two folders | Compare both sides: missing, newer, different; line by line for text files |
| Move files | One, two or four panes with tabs; drag between them, or to and from other programs |
| Rename many files | Select them and press F2: replace text, add numbers or dates, with a preview |
| Take it back | Ctrl+Z or Undo: moves, renames, deletions and AI plans |

![Disk space](docs/img/space.png)
![AI plan](docs/img/ai.png)

## AI, without an API key

JFiles runs the command line tool you are already signed in to: [Claude Code](https://claude.com/claude-code) (`claude`), Codex (`codex`) or Antigravity (`agy`, for Gemini). None is required; without them everything else still works.

- The AI cannot touch files. It returns a plan, JFiles checks every step, and nothing runs until you approve it. Deletions start unticked.
- You choose what it may see: names, sizes and dates only, or also thumbnails and how documents begin. Contents are never sent when a name looks like a password, key, ID or bank book. That check goes by name only, so do not point it at a folder of secrets.
- What you allow is sent to the provider of the tool you picked, under your own account.

## Your files are safe

- Nothing is overwritten. A name clash always asks; "Replace" recycles the old file first.
- Copies are written under a temporary name and only then renamed, so an interruption leaves no broken file.
- Deleting always means the recycle bin. Files Windows would delete permanently (too large, network drives) go to `_JFiles_Trash` on the same drive instead.
- Links and junctions are never followed.

## Languages

English, 繁體中文, 简体中文, 日本語, 한국어, Español. JFiles follows your system, and the menu on the home page changes it. The translations were written with AI help, so corrections from native speakers are very welcome: each language is [one JSON file](crates/core/lang).

## Known limits

- The programs are not signed yet, so Windows SmartScreen and macOS Gatekeeper will warn you.
- Linux cannot drag files out to other programs.
- The AI cannot read inside PDFs yet, and Gemini gets text only, no pictures.
- Not included: browsing inside archives, FTP or cloud drives, two-way sync.

## Build

```
cargo build --release -p jfiles
cargo test -p jfiles-core
cargo test -p jfiles
```

On Debian or Ubuntu install a CJK font (`fonts-noto-cjk`) to see Chinese, Japanese and Korean names.

Settings and undo records live in `%LOCALAPPDATA%\JFiles`, `~/Library/Application Support/JFiles` or `~/.local/share/JFiles`. Set `JFILES_DATA` to use another folder.

## Who makes this

JFiles comes from [UrHand 優爾網路](https://urhand.net), a small software studio in Taichung, Taiwan. We build apps, free web tools and AI systems for companies. Say hello at service@urhand.net.

## License

[MIT](LICENSE)
