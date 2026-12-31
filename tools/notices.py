"""Collect the license texts of every crate we ship into THIRD-PARTY-NOTICES.txt."""
import json, pathlib, subprocess, sys

meta = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked"], capture_output=True, check=True).stdout)
texts = {}
listing = []
for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    if p["source"] is None:
        continue
    who = f'{p["name"]} {p["version"]}'
    listing.append(f'{who}  ({p["license"]})  {p.get("repository") or ""}')
    for f in sorted(pathlib.Path(p["manifest_path"]).parent.iterdir()):
        if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")):
            texts.setdefault(f.read_text("utf-8", "replace").replace("\r\n", "\n").strip(), []).append(who)
out = "JFiles is built with these open source packages.\n\n" + "\n".join(listing) + "\n"
for text, who in texts.items():
    out += "\n" + "=" * 78 + "\n" + ", ".join(who) + "\n" + "-" * 78 + "\n" + text + "\n"
pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "THIRD-PARTY-NOTICES.txt").write_text(out, "utf-8", newline="\n")
print(len(listing), "packages,", len(texts), "texts")
