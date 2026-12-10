"""Writes assets/app.ico: the tray icon's three bars (Claude, Codex, agy) at several sizes.

Usage: python scripts/make-icon.py   (needs Pillow)
"""
from pathlib import Path

from PIL import Image, ImageDraw

COLORS = [(0xD9, 0x77, 0x57), (0x10, 0xA3, 0x7F), (0x42, 0x85, 0xF4)]
LENGTHS = [26, 18, 10]  # out of 32, same as src/tray.rs
SIZE = 256


def render() -> Image.Image:
    img = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)
    unit = SIZE / 32
    for i, (color, length) in enumerate(zip(COLORS, LENGTHS)):
        y0 = (5 + i * 9) * unit
        x0 = 3 * unit
        draw.rounded_rectangle(
            (x0, y0, x0 + length * unit, y0 + 6 * unit), radius=1.5 * unit, fill=color
        )
    return img


if __name__ == "__main__":
    out = Path(__file__).resolve().parent.parent / "assets" / "app.ico"
    render().save(out, sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    print(f"wrote {out}")
