"""Draw the openTracksDSP icon (the four level bars of the app's top bar on a dark tile).

    python assets/make_icons.py

Writes, next to this script:
  icon.svg       the same drawing as a vector (web page favicon)
  icon-256.png   window and taskbar icon (desktop app)
  icon-180.png   phone home screen (apple-touch-icon)
  icon.ico       Windows program icon (16 ... 256 px)

Standard library only: every pixel's coverage comes from a signed distance, which gives
smooth edges at every size without an image library.
"""

import math
import os
import struct
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))

TILE = (0x16, 0x1A, 0x21)      # dark tile, a little lighter than the app's background
EDGE = (0x2A, 0x31, 0x3C)      # thin rim, so the tile reads on a dark taskbar too
BLUE_TOP = (0x7D, 0xB9, 0xF8)  # bars: the app's accent blue, lighter at the top
BLUE_BOT = (0x4A, 0x93, 0xEA)

# the logo of the top bar: 18 x 16 units, four bars 3 wide with 2 between
BARS = [(0, 8), (5, 3), (10, 6), (15, 0)]  # (x, top y); every bar ends at y = 16


def rrect_sd(px, py, x0, y0, x1, y1, r):
    """Signed distance from (px, py) to a rounded rectangle (negative inside)."""
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    hx, hy = (x1 - x0) / 2 - r, (y1 - y0) / 2 - r
    qx, qy = abs(px - cx) - hx, abs(py - cy) - hy
    out = math.hypot(max(qx, 0.0), max(qy, 0.0))
    return out + min(max(qx, qy), 0.0) - r


def cover(d):
    return min(1.0, max(0.0, 0.5 - d))


def layout(s):
    """Tile and bar rectangles in pixels for an s x s icon."""
    tile = (0.0, 0.0, float(s), float(s), s * 0.22)
    # small icons: less margin, so the bars stay thick enough to see
    pad = s * (0.17 if s <= 24 else 0.22)
    w = s - 2 * pad
    unit = w / 18.0
    h = 16 * unit
    oy = (s - h) / 2
    bars = [(pad + x * unit, oy + y * unit, pad + (x + 3) * unit, oy + h, max(0.6, unit * 0.9)) for x, y in BARS]
    if s <= 48:
        # small icons: bars on whole pixels, or their edges blur
        bw, gap = max(2, round(3 * unit)), max(1, round(2 * unit))
        x0 = round((s - (4 * bw + 3 * gap)) / 2)
        hh = round(h)
        top = round((s - hh) / 2)
        bottom = top + hh
        bars = [(x0 + k * (bw + gap), bottom - round((16 - y) * hh / 16), x0 + k * (bw + gap) + bw, bottom, 0.5 if s < 32 else 1.0)
                for k, (_, y) in enumerate(BARS)]
        oy, h = top, hh
    return tile, bars, oy, h


def render(s):
    tile, bars, oy, h = layout(s)
    rim = max(1.0, s / 64)
    rows = []
    for j in range(s):
        row = bytearray()
        py = j + 0.5
        t = min(1.0, max(0.0, (py - oy) / h)) if h else 0
        blue = tuple(BLUE_TOP[i] + (BLUE_BOT[i] - BLUE_TOP[i]) * t for i in range(3))
        for i in range(s):
            px = i + 0.5
            d = rrect_sd(px, py, *tile)
            a = cover(d)
            if a <= 0:
                row += b"\0\0\0\0"
                continue
            # rim: blend towards EDGE near the tile's border
            k = min(1.0, max(0.0, 1.0 - (-d) / rim))
            col = [TILE[c] + (EDGE[c] - TILE[c]) * k for c in range(3)]
            b = 0.0
            for bar in bars:
                b = max(b, cover(rrect_sd(px, py, *bar)))
            col = [col[c] * (1 - b) + blue[c] * b for c in range(3)]
            row += bytes([round(col[0]), round(col[1]), round(col[2]), round(a * 255)])
        rows.append(bytes(row))
    return rows


def png(rows, s):
    raw = b"".join(b"\0" + r for r in rows)

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)

    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", s, s, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def ico(images):
    """images: [(size, png bytes)] -> .ico with PNG entries (Windows Vista and later)."""
    head = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    dirs, blobs = b"", b""
    for s, data in images:
        dirs += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
        blobs += data
    return head + dirs + blobs


def svg():
    s = 64
    tile, bars, _, _ = layout(s)
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {s} {s}">',
        '<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1">'
        f'<stop offset="0" stop-color="#{BLUE_TOP[0]:02x}{BLUE_TOP[1]:02x}{BLUE_TOP[2]:02x}"/>'
        f'<stop offset="1" stop-color="#{BLUE_BOT[0]:02x}{BLUE_BOT[1]:02x}{BLUE_BOT[2]:02x}"/>'
        "</linearGradient></defs>",
        f'<rect x="0.5" y="0.5" width="{s - 1}" height="{s - 1}" rx="{tile[4]:.2f}" '
        f'fill="#{TILE[0]:02x}{TILE[1]:02x}{TILE[2]:02x}" stroke="#{EDGE[0]:02x}{EDGE[1]:02x}{EDGE[2]:02x}"/>',
        '<g fill="url(#g)">',
    ]
    for x0, y0, x1, y1, r in bars:
        parts.append(f'<rect x="{x0:.2f}" y="{y0:.2f}" width="{x1 - x0:.2f}" height="{y1 - y0:.2f}" rx="{r:.2f}"/>')
    parts.append("</g></svg>")
    return "".join(parts)


def main():
    def write(name, data):
        with open(os.path.join(HERE, name), "wb") as f:
            f.write(data)
        print(f"{name}: {len(data)} bytes")

    write("icon.svg", svg().encode())
    write("icon-256.png", png(render(256), 256))
    write("icon-180.png", png(render(180), 180))
    write("icon.ico", ico([(s, png(render(s), s)) for s in (16, 20, 24, 32, 40, 48, 64, 128, 256)]))


if __name__ == "__main__":
    main()
