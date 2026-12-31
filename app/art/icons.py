# Source of the home page icons: ink lines over slightly shifted colour. `python icons.py` writes icons.svg; a browser turns it into icons.png (1024×256, light on top, dark below).
Y, B, R, G, P = "#F2B53C", "#6FA3D8", "#E2705A", "#7DB38A", "#E9DFCB"
FOLDER = "M{x} {y}v-3q0-2 2-2h8l4 4h{w}q2 0 2 2v{h}q0 2-2 2h-{b}q-2 0-2-2z"

def fill(d, c): return f'<path d="{d}" fill="{c}" stroke="none" transform="translate(2.2 2.2)"/>'
def ink(d): return f'<path d="{d}"/>'
def both(d, c): return fill(d, c) + ink(d)
def paper(d): return f'<path d="{d}" fill="PAPER"/>'

I = {}
# space: one large box next to two small ones
I["space"] = both("M8 24l4-9h25l4 9v31H8z", Y) + ink("M8 24h33M24.500 15v9M19 24v8h11v-8M14 48h7") + both("M45 43h12v12H45z", B) + ink("M51 43v4") + both("M46.500 33h9v10h-9z", R)
# find: a magnifier over a written page
I["find"] = paper("M10 7h23l9 9v40H10z") + ink("M33 7v9h9M16 20h11M16 27h8M16 34h7M16 48h9") + fill("M37 27a11 11 0 1 0 .1 0z", B) + '<circle cx="37" cy="38" r="11" fill="PAPER" fill-opacity=".45"/>' + '<path d="M45.500 46.500l9.500 10" stroke-width="5"/>' + ink("M31 37q1-4 5-5")
# recent: a desk calendar with one day circled
I["recent"] = both("M8 14h46v13H8z", R) + paper("M8 27h46v24l-7 6H8z") + ink("M54 51h-7v6M19 9v9M43 9v9M15 35h5M27 35h5M15 43h5M15 50h5M27 50h5") + '<path d="M43 33.500c6-.5 8.500 3 7.500 6.500s-6 5.500-10 3.500-3-8 2.500-9.500 7 .5 8 1.500" stroke="#D9553F"/>' + ink("M41 39h5")
# duplicates: the same photo printed twice
_ph = "M{a} {b}h31v29h-31z"
I["dup"] = f'<g transform="rotate(-7 26 26)">{both(_ph.format(a=8,b=9), B)}</g>' + '<g transform="rotate(4 40 40)">' + paper(_ph.format(a=23,b=24)) + '<path d="M27 45l8-9 6 6 4-4 5 7z" fill="'+G+'"/><circle cx="44" cy="31.500" r="2.600" fill="'+Y+'"/>' + ink("M23 24h31v29H23z") + '</g>'
# move: a page jumping from one folder to another
def folder(x, y, w, h, c):
    return both(f"M{x} {y+h}V{y+2}q0-2 2-2h{w*.28:.1f}l3 4h{w*.72-7:.1f}q2 0 2 2v{h-6}q0 2-2 2H{x+2}q-2 0-2-2z", c)
I["move"] = folder(5, 34, 23, 21, Y) + folder(36, 34, 23, 21, B) + '<g transform="rotate(12 30 14)">' + paper("M25 6h8l4 4v12H25z") + ink("M28 13h5M28 17h5") + '</g>' + ink("M13 28q1-11 8-14M43 12q7 4 7 14M46 22.500l4 4 3.500-4.500")
# compare: two lists, the right one misses a line
I["compare"] = paper("M6 10h23v43H6z") + paper("M35 10h23v43H35z") + ink("M11 18h13M11 26h10M11 42h13M40 18h13M40 26h10M40 42h13") + '<path d="M11 34h12" stroke="'+G+'" stroke-width="5"/><path d="M41 34h11" stroke="#D9553F" stroke-dasharray="1.500 4.500"/>'
# tidy: a file rack on the desk, one tray each
I["ai"] = both("M13 14h11v32H13z", R) + both("M26 9h11v37H26z", Y) + both("M39 17h11v29H39z", G) + ink("M16.500 20h4M29.500 15h4M29.500 19h4M42.500 23h4") + both("M6 33h6l4 11h32l4-11h6v22H6z", P) + ink("M27 50h10")
# browse: an open folder with paper inside
I["browse"] = both("M7 53V14q0-2 2-2h13l4 5h23q2 0 2 2v6", Y) + paper("M14 38V21h30v12") + ink("M19 26h15M19 30h9") + both("M7 54l7-23h45l-7 23z", Y)

ORDER = ["space", "find", "recent", "dup", "move", "compare", "ai", "browse"]
out = ['<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="256" viewBox="0 0 512 128">']
for row, (line, pap) in enumerate([("#2E3440", "#FFFFFF"), ("#E6E8EC", "#3A3F48")]):
    for i, k in enumerate(ORDER):
        out.append(f'<g transform="translate({i*64} {row*64})" fill="none" stroke="{line}" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round">{I[k].replace("PAPER", pap)}</g>')
out.append("</svg>")
open("icons.svg", "w", encoding="utf-8").write("\n".join(out))
