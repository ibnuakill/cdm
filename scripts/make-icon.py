"""Generate CDM app icon: gear + download arrow (satu logo).

Output:
  crates/cdm-app/assets/icon.ico      (multi-size, untuk resource exe via build.rs)
  crates/cdm-app/assets/icon.png      (256px, dokumentasi)
  crates/cdm-app/assets/icon_64.rgba  (raw RGBA 64x64 untuk window icon iced)

Jalankan: uv run --with pillow python scripts/make-icon.py
"""

import math
from pathlib import Path

from PIL import Image, ImageDraw

ASSETS = Path(__file__).resolve().parent.parent / "crates" / "cdm-app" / "assets"

SS = 4          # supersample
BASE = 256
S = BASE * SS   # 1024

BLUE_DARK = (18, 49, 99, 255)
BLUE_MID = (34, 88, 168, 255)
BLUE_LIGHT = (66, 128, 210, 255)
WHITE = (255, 255, 255, 255)

PAD = 0.86      # safe area: logo muat di 94% kanvas


def gear_points(cx, cy, teeth, r_out, r_in):
    """Gear simetris: tiap gigi punya lebar sudut sama, sudut gigi identik."""
    pts = []
    step = 360.0 / teeth
    tooth = step * 0.44       # lebar gigi (derajat)
    flank = step * 0.10       # kemiringan sisi gigi
    for i in range(teeth):
        a = i * step - 90.0
        pts.append((a - tooth / 2 - flank, r_in))
        pts.append((a - tooth / 2, r_out))
        pts.append((a + tooth / 2, r_out))
        pts.append((a + tooth / 2 + flank, r_in))
    out = []
    for deg, r in pts:
        rad = math.radians(deg)
        out.append((cx + r * math.cos(rad), cy + r * math.sin(rad)))
    return out


def main():
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    cx = cy = S / 2

    r_out = S * 0.5 * PAD
    r_in = r_out * 0.76

    # Gear body.
    d.polygon(gear_points(cx, cy, 8, r_out, r_in), fill=BLUE_LIGHT)

    # Rim dalam: dua tone saja supaya tidak norak saat kecil.
    d.ellipse([cx - r_in, cy - r_in, cx + r_in, cy + r_in], fill=BLUE_DARK)
    d.ellipse([cx - r_in * 0.90, cy - r_in * 0.90, cx + r_in * 0.90, cy + r_in * 0.90], fill=BLUE_LIGHT)
    d.ellipse([cx - r_in * 0.82, cy - r_in * 0.82, cx + r_in * 0.82, cy + r_in * 0.82], fill=BLUE_MID)

    # Lubang tengah.
    hole = r_in * 0.66
    d.ellipse([cx - hole, cy - hole, cx + hole, cy + hole], fill=BLUE_DARK)

    # Panah download putih, simetris terhadap sumbu X=center.
    shaft_w = r_in * 0.28
    top = cy - r_in * 0.55
    shaft_bot = cy + r_in * 0.04
    head_half = r_in * 0.44
    head_bot = cy + r_in * 0.55
    d.rectangle([cx - shaft_w / 2, top, cx + shaft_w / 2, shaft_bot], fill=WHITE)
    d.polygon(
        [(cx - head_half, shaft_bot), (cx + head_half, shaft_bot), (cx, head_bot)],
        fill=WHITE,
    )

    # Trim ke 256 lalu turunkan ke berbagai ukuran.
    img = img.resize((BASE, BASE), Image.LANCZOS)

    ASSETS.mkdir(parents=True, exist_ok=True)
    img.save(ASSETS / "icon.png")
    img.save(
        ASSETS / "icon.ico",
        format="ICO",
        sizes=[(256, 256), (128, 128), (64, 64), (48, 48), (32, 32), (24, 24), (16, 16)],
    )

    icon64 = img.resize((64, 64), Image.LANCZOS).convert("RGBA")
    (ASSETS / "icon_64.rgba").write_bytes(icon64.tobytes())
    print("wrote", ASSETS / "icon.ico", ASSETS / "icon.png", ASSETS / "icon_64.rgba")


if __name__ == "__main__":
    main()
