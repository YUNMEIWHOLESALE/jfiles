# Source to icons.png, using a local Edge without network access
cd "$(dirname "$0")" && python3 icons.py
"/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe" --headless --disable-gpu --hide-scrollbars --user-data-dir="$(cygpath -w "$(mktemp -d)")" --default-background-color=00000000 --window-size=1024,256 --screenshot="$(cygpath -w "$PWD/icons.png")" "file:///$(cygpath -m "$PWD/icons.svg")" 2>/dev/null
