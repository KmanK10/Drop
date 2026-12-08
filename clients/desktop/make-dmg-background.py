#!/usr/bin/env python3
"""Draw the Drop DMG installer background.

Finder shows this behind Drop.app and the Applications alias. Two soft wells
mark the icon slots; a large green arrow in the middle says Drag. Colors match
the cream Drop UI. Output is a 2x PNG for a 660x400 Finder content area so
Retina stays sharp.

Run: python3 desktop/make-dmg-background.py
Check: python3 desktop/make-dmg-background.py --check
"""

from __future__ import annotations

import math
import struct
import sys
import zlib
from pathlib import Path

# Logical Finder content size (points). PNG is 2x for Retina.
WIDTH = 660
HEIGHT = 400
SCALE = 2

# Icon centers in the Finder window (must match package-mac.sh).
APP_X = 160
APP_Y = 190
APPS_X = 500
APPS_Y = 190

BG_TOP = (0xF7, 0xF3, 0xEA)
BG_BOTTOM = (0xEF, 0xE6, 0xD6)
WELL_FILL = (0xFF, 0xFD, 0xF8)
WELL_EDGE = (0xE4, 0xDA, 0xC9)
ARROW = (0x1D, 0x68, 0x43)
ARROW_SOFT = (0x14, 0x52, 0x33)
INK = (0x1C, 0x19, 0x15)


def png_rgba(width: int, height: int, rgba: bytes) -> bytes:
    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    raw = b"".join(b"\x00" + rgba[y * width * 4 : (y + 1) * width * 4] for y in range(height))
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def cover(distance: float, aa: float) -> float:
    return max(0.0, min(1.0, 0.5 - distance / aa))


def round_box(px: float, py: float, left: float, top: float, right: float, bottom: float, radius: float) -> float:
    cx = (left + right) / 2
    cy = (top + bottom) / 2
    hw = (right - left) / 2
    hh = (bottom - top) / 2
    dx = abs(px - cx) - hw + radius
    dy = abs(py - cy) - hh + radius
    ax = max(dx, 0.0)
    ay = max(dy, 0.0)
    return min(max(dx, dy), 0.0) + (ax * ax + ay * ay) ** 0.5 - radius


def mix(a: tuple[int, int, int], b: tuple[int, int, int], t: float) -> tuple[int, int, int]:
    t = max(0.0, min(1.0, t))
    return tuple(int(a[i] * (1 - t) + b[i] * t) for i in range(3))


def over(dst: tuple[int, int, int], src: tuple[int, int, int], amount: float) -> tuple[int, int, int]:
    if amount <= 0:
        return dst
    if amount >= 1:
        return src
    inv = 1 - amount
    return tuple(int(dst[i] * inv + src[i] * amount) for i in range(3))


def arrow_distance(px: float, py: float) -> float:
    """Signed distance for a fat right-pointing arrow centered in the middle."""
    # Shaft: long horizontal bar. Head: triangle on the right.
    shaft_left, shaft_right = 250.0, 380.0
    shaft_half = 18.0
    head_left, head_right = 360.0, 455.0
    head_half = 48.0

    # Shaft as rounded box in local coords.
    shaft = round_box(px, py, shaft_left, 190 - shaft_half, shaft_right, 190 + shaft_half, 8.0)

    # Triangle head: three half-planes.
    # Left edge of head at head_left, tip at (head_right, 190).
    # Upper edge: from (head_left, 190-head_half) to tip
    # Lower edge: from (head_left, 190+head_half) to tip
    tip_x, tip_y = head_right, 190.0
    base_x = head_left
    top_y = 190.0 - head_half
    bot_y = 190.0 + head_half

    # Barycentric / edge distances for a filled triangle.
    def edge(ax, ay, bx, by, x, y):
        return ((bx - ax) * (y - ay) - (by - ay) * (x - ax)) / max(1e-6, math.hypot(bx - ax, by - ay))

    # Clockwise: tip -> bottom-left -> top-left
    e1 = edge(tip_x, tip_y, base_x, bot_y, px, py)
    e2 = edge(base_x, bot_y, base_x, top_y, px, py)
    e3 = edge(base_x, top_y, tip_x, tip_y, px, py)
    inside = min(e1, e2, e3)
    # Approximate outside distance when negative.
    if inside >= 0:
        head = -inside
    else:
        # Distance to nearest edge segment.
        def seg(ax, ay, bx, by):
            vx, vy = bx - ax, by - ay
            len2 = vx * vx + vy * vy
            t = 0.0 if len2 == 0 else max(0.0, min(1.0, ((px - ax) * vx + (py - ay) * vy) / len2))
            return math.hypot(px - (ax + t * vx), py - (ay + t * vy))

        head = min(
            seg(tip_x, tip_y, base_x, bot_y),
            seg(base_x, bot_y, base_x, top_y),
            seg(base_x, top_y, tip_x, tip_y),
        )

    return min(shaft, head)


def _seg_dist(px: float, py: float, ax: float, ay: float, bx: float, by: float) -> float:
    vx, vy = bx - ax, by - ay
    len2 = vx * vx + vy * vy
    t = 0.0 if len2 == 0 else max(0.0, min(1.0, ((px - ax) * vx + (py - ay) * vy) / len2))
    return math.hypot(px - (ax + t * vx), py - (ay + t * vy))


def _capsule(px: float, py: float, ax: float, ay: float, bx: float, by: float, radius: float) -> float:
    return _seg_dist(px, py, ax, ay, bx, by) - radius


def letter_coverage(ch: str, lx: float, ly: float, w: float, h: float) -> float:
    """Smooth geometric capitals in a w×h cell (origin top-left)."""
    s = max(2.8, min(w, h) * 0.145)
    aa = 0.65

    if ch == "D":
        stem = cover(round_box(lx, ly, 0, 0, s * 1.15, h, s * 0.2), aa)
        outer = round_box(lx, ly, s * 0.25, 0, w, h, min(h * 0.5, w * 0.52))
        inner = round_box(lx, ly, s * 1.25, s, w - s, h - s, min((h - 2 * s) * 0.5, (w - s * 2.1) * 0.5))
        bowl = cover(outer, aa) * (1.0 - cover(inner, aa))
        return max(stem, bowl)

    if ch == "R":
        stem = cover(round_box(lx, ly, 0, 0, s * 1.15, h, s * 0.2), aa)
        bowl_h = h * 0.55
        outer = round_box(lx, ly, s * 0.2, 0, w, bowl_h, bowl_h * 0.48)
        inner = round_box(lx, ly, s * 1.2, s, w - s, bowl_h - s, (bowl_h - 2 * s) * 0.48)
        bowl = cover(outer, aa) * (1.0 - cover(inner, aa))
        bar = cover(round_box(lx, ly, 0, bowl_h - s, w * 0.58, bowl_h, s * 0.15), aa)
        leg = cover(_capsule(lx, ly, w * 0.4, bowl_h - s * 0.15, w - s * 0.2, h, s * 0.48), aa)
        return max(stem, bowl, bar, leg)

    if ch == "A":
        left = cover(_capsule(lx, ly, w * 0.5, s * 0.2, s * 0.2, h, s * 0.48), aa)
        right = cover(_capsule(lx, ly, w * 0.5, s * 0.2, w - s * 0.2, h, s * 0.48), aa)
        bar = cover(round_box(lx, ly, w * 0.22, h * 0.58, w * 0.78, h * 0.58 + s, s * 0.15), aa)
        return max(left, right, bar)

    if ch == "G":
        outer = round_box(lx, ly, 0, 0, w, h, min(h, w) * 0.48)
        inner = round_box(lx, ly, s, s, w - s, h - s, min(h - 2 * s, w - 2 * s) * 0.48)
        ring = cover(outer, aa) * (1.0 - cover(inner, aa))
        cut = cover(round_box(lx, ly, w * 0.52, s * 0.4, w + s, h * 0.46, s * 0.25), aa)
        spur = cover(round_box(lx, ly, w * 0.48, h * 0.46, w - s * 0.15, h * 0.46 + s, s * 0.15), aa)
        chin = cover(round_box(lx, ly, w * 0.55, h * 0.46, w - s * 0.2, h * 0.72, s * 0.2), aa)
        return max(ring * (1.0 - cut * 0.98), spur, chin)

    return 0.0


def drag_text_coverage(px: float, py: float) -> float:
    """Centered 'DRAG' above the arrow shaft."""
    letter_w = 30.0
    letter_h = 36.0
    gap = 9.0
    word = "DRAG"
    total_w = len(word) * letter_w + (len(word) - 1) * gap
    origin_x = 330.0 - total_w / 2
    origin_y = 108.0
    best = 0.0
    for i, ch in enumerate(word):
        lx = px - (origin_x + i * (letter_w + gap))
        ly = py - origin_y
        if -2 <= lx <= letter_w + 2 and -2 <= ly <= letter_h + 2:
            best = max(best, letter_coverage(ch, lx, ly, letter_w, letter_h))
    return best


def draw(width: int, height: int, scale: int) -> bytes:
    aa = 0.7
    pixels = bytearray(width * height * 4)
    well_w, well_h = 168.0, 168.0
    well_r = 28.0

    for y in range(height):
        py = (y + 0.5) / scale
        t = py / HEIGHT
        # Soft vertical wash plus a faint top glow.
        base = mix(BG_TOP, BG_BOTTOM, t)
        glow = math.exp(-((py - 40) / 220) ** 2) * 0.18
        base = mix(base, (255, 252, 245), glow)
        for x in range(width):
            px = (x + 0.5) / scale
            color = base

            for cx, cy in ((APP_X, APP_Y), (APPS_X, APPS_Y)):
                left = cx - well_w / 2
                right = cx + well_w / 2
                top = cy - well_h / 2
                bottom = cy + well_h / 2
                d = round_box(px, py, left, top, right, bottom, well_r)
                fill = cover(d, aa)
                edge = cover(abs(d) - 1.1, aa) * (1.0 if d < 2.5 else 0.0)
                # Soft drop under the well.
                shadow = cover(
                    round_box(px, py + 4, left, top, right, bottom, well_r) - 2.0,
                    aa * 2,
                ) * 0.08
                color = over(color, (0, 0, 0), shadow * (1 - fill))
                color = over(color, WELL_FILL, fill * 0.92)
                color = over(color, WELL_EDGE, edge * 0.85)

            ad = arrow_distance(px, py)
            a_fill = cover(ad, aa)
            a_edge = cover(abs(ad) - 0.9, aa) * (1.0 if ad < 2.0 else 0.0)
            color = over(color, ARROW, a_fill)
            color = over(color, ARROW_SOFT, a_edge * 0.55)

            text = drag_text_coverage(px, py)
            color = over(color, INK, text * 0.92)

            i = (y * width + x) * 4
            pixels[i : i + 4] = bytes((color[0], color[1], color[2], 255))
    return bytes(pixels)


def read_png(path: Path) -> tuple[int, int, bytes]:
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise SystemExit(f"{path} is not a PNG")
    pos = 8
    width = height = None
    idat = b""
    while pos + 8 <= len(data):
        length = struct.unpack(">I", data[pos : pos + 4])[0]
        tag = data[pos + 4 : pos + 8]
        chunk = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if tag == b"IHDR":
            width, height = struct.unpack(">II", chunk[:8])
            if chunk[8] != 8 or chunk[9] != 6:
                raise SystemExit(f"{path} is not 8-bit RGBA")
        elif tag == b"IDAT":
            idat += chunk
        elif tag == b"IEND":
            break
    if width is None or height is None:
        raise SystemExit(f"{path} has no IHDR")
    raw = zlib.decompress(idat)
    stride = width * 4
    rows = []
    index = 0
    for _ in range(height):
        if raw[index] != 0:
            raise SystemExit(f"{path} uses a PNG filter this check does not decode")
        index += 1
        rows.append(raw[index : index + stride])
        index += stride
    return width, height, b"".join(rows)


def check(path: Path) -> None:
    width, height, rgba = read_png(path)
    if width != WIDTH * SCALE or height != HEIGHT * SCALE:
        raise SystemExit(f"{path} is {width}x{height}, expected {WIDTH * SCALE}x{HEIGHT * SCALE}")
    # Sample left well interior, right well, arrow shaft, and outer field.
    def pixel(lx: float, ly: float) -> tuple[int, int, int]:
        x = int(lx * SCALE)
        y = int(ly * SCALE)
        i = (y * width + x) * 4
        return rgba[i], rgba[i + 1], rgba[i + 2]

    field = pixel(30, 30)
    left_well = pixel(APP_X, APP_Y)
    right_well = pixel(APPS_X, APPS_Y)
    shaft = pixel(320, 190)
    if field[0] < 220 or field[1] < 210:
        raise SystemExit(f"field should be cream, got {field}")
    if left_well[0] < 240 or right_well[0] < 240:
        raise SystemExit(f"wells should be near-white, got {left_well} {right_well}")
    if shaft[1] < shaft[0] + 20 or shaft[1] < 70:
        raise SystemExit(f"arrow shaft should be green, got {shaft}")

    script = (path.parent / "package-mac.sh").read_text()
    if "dmg-background.png" not in script:
        raise SystemExit("package-mac.sh must install dmg-background.png")
    if "160, 190" not in script:
        raise SystemExit("package-mac.sh must place Drop.app at 160,190")
    if "500, 190" not in script:
        raise SystemExit("package-mac.sh must place Applications at 500,190")
    if "860, 520" not in script:
        raise SystemExit("package-mac.sh window bounds must match the 660x400 background")
    if "background picture of opts" not in script:
        raise SystemExit("package-mac.sh must set the Finder background picture")
    print(f"dmg background ok: {width}x{height}, wells at ({APP_X},{APP_Y}) and ({APPS_X},{APPS_Y})")


def main() -> None:
    here = Path(__file__).resolve().parent
    out = here / "dmg-background.png"
    if "--check" in sys.argv:
        check(out)
        return
    rgba = draw(WIDTH * SCALE, HEIGHT * SCALE, SCALE)
    out.write_bytes(png_rgba(WIDTH * SCALE, HEIGHT * SCALE, rgba))
    check(out)
    print(f"wrote {out}")


if __name__ == "__main__":
    main()
