#!/usr/bin/env python3
"""Packs the bitmap faces `text_measure.rs` compiles in, from X11's misc-fixed.

    pack_glyphs.py DIR

DIR holds `10x20.pcf.gz` and `18x18ja.pcf.gz` as font-misc-misc builds them
(Debian's xfonts-base, /usr/share/fonts/X11/misc). Both are in the public
domain. Each `.glyphs` file, written beside this script, is:

    count        u16, little endian
    characters   count x u16, ascending
    glyphs       each its rows top to bottom, a bit a pixel, most significant
                 first and none between rows, then zeros to a whole byte
"""

import gzip
import struct
import sys
import unicodedata
from pathlib import Path

# what a document draws beside its text, ie a list's bullet or a slider's track,
# in the smallest set too
MARKERS = "•─━│█▌▸▾●"

METRICS, BITMAPS, ENCODINGS = 1 << 2, 1 << 3, 1 << 5


def read_pcf(path):
    """Each character of a gzipped pcf font as its rows of pixels."""
    data = gzip.decompress(path.read_bytes())
    tables = {}
    for index in range(struct.unpack_from("<I", data, 4)[0]):
        kind, _, _, offset = struct.unpack_from("<4I", data, 8 + 16 * index)
        tables[kind] = offset

    def table(kind):
        offset = tables[kind]
        layout = struct.unpack_from("<I", data, offset)[0]
        return offset + 4, layout, ">" if layout & 4 else "<"

    offset, layout, endian = table(METRICS)
    assert layout & 0x100, "compressed metrics expected"
    count = struct.unpack_from(endian + "H", data, offset)[0]
    metrics = [
        [byte - 128 for byte in data[start : start + 5]]
        for start in range(offset + 2, offset + 2 + 5 * count, 5)
    ]

    offset, layout, endian = table(BITMAPS)
    count = struct.unpack_from(endian + "I", data, offset)[0]
    starts = struct.unpack_from(f"{endian}{count}I", data, offset + 4)
    bitmaps = offset + 4 + 4 * count + 16
    padding, big_bits = 1 << (layout & 3), bool(layout & 8)

    def rows(glyph):
        left, right, _, ascent, descent = metrics[glyph]
        width = right - left
        stride = ((width + 7) // 8 + padding - 1) // padding * padding
        for row in range(ascent + descent):
            line = bitmaps + starts[glyph] + row * stride
            yield [
                data[line + x // 8] >> (7 - x % 8 if big_bits else x % 8) & 1
                for x in range(width)
            ]

    offset, _, endian = table(ENCODINGS)
    low, high, first, last, _ = struct.unpack_from(endian + "5H", data, offset)
    glyphs = struct.unpack_from(
        f"{endian}{(last - first + 1) * (high - low + 1)}H", data, offset + 10
    )
    codes = (
        upper << 8 | lower
        for upper in range(first, last + 1)
        for lower in range(low, high + 1)
    )
    return {
        code: list(rows(glyph))
        for code, glyph in zip(codes, glyphs)
        if glyph != 0xFFFF
    }


def pack(name, size, glyphs):
    """Write `glyphs`, each `size` across and down, as the file `name`."""
    width, height = size
    codes = sorted(glyphs)
    out = bytearray(struct.pack(f"<H{len(codes)}H", len(codes), *codes))
    for code in codes:
        rows = glyphs[code]
        assert len(rows) == height and all(len(row) == width for row in rows)
        bits = [bit for row in rows for bit in row]
        bits += [0] * (-len(bits) % 8)
        out += bytes(
            int("".join(map(str, bits[start : start + 8])), 2)
            for start in range(0, len(bits), 8)
        )
    (Path(__file__).parent / name).write_bytes(out)
    print(f"{name}: {len(codes)} glyphs, {len(out)} bytes")


def drawn(code):
    """Whether a character is one a page or a terminal draws."""
    return unicodedata.category(chr(code)) not in ("Cc", "Cf", "Zs", "Zl", "Zp")


def wide(code):
    """Whether a character takes two columns."""
    return unicodedata.east_asian_width(chr(code)) in "WF"


if __name__ == "__main__":
    fonts = Path(sys.argv[1])
    narrow = read_pcf(fonts / "10x20.pcf.gz")
    narrow = {code: rows for code, rows in narrow.items() if drawn(code)}
    double = read_pcf(fonts / "18x18ja.pcf.gz")
    double = {
        code: rows for code, rows in double.items() if drawn(code) and wide(code)
    }
    least = {
        code: rows
        for code, rows in narrow.items()
        if code < 0x7F or chr(code) in MARKERS
    }
    pack("fixed_10x20_ascii.glyphs", (10, 20), least)
    pack("fixed_10x20.glyphs", (10, 20), narrow)
    pack("fixed_18x18_wide.glyphs", (18, 18), double)
