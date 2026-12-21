#!/usr/bin/env python3
"""Generate Schist's SVGs and platform icons with `make logos` (requires Pillow).

The three layers of the S echo both the rock and the image editor. Edit the
geometry here so the SVGs and raster icons stay in sync.
"""

from __future__ import annotations

import io
import os
import struct

from PIL import Image, ImageColor, ImageDraw

# --- geometry, in a 512x512 design space ------------------------------------

TILE_RADIUS = 114
GRADIENT = ("#6d39e9", "#3563f5", "#13c9ea")

# Each layer starts with a point, followed by straight lines (x, y) or
# quadratic curves (control x, control y, end x, end y). Rotate the top
# layer half a turn for the bottom of the S.
TOP = (
    (390, 144),
    (327, 186),
    (309, 198, 288, 191),
    (218, 168),
    (200, 162, 185, 172),
    (111, 221),
    (103, 227, 99, 218),
    (78, 168, 135, 130),
    (172, 105),
    (209, 80, 250, 91),
    (387, 127),
    (406, 132, 390, 144),
)
MIDDLE = (
    (120, 249),
    (186, 205),
    (201, 195, 219, 201),
    (390, 258),
    (403, 262, 392, 269),
    (326, 313),
    (311, 323, 293, 317),
    (122, 260),
    (109, 256, 120, 249),
)
BOTTOM = tuple(tuple(512 - n for n in segment) for segment in TOP)
LAYERS = (TOP, MIDDLE, BOTTOM)


# --- raster ------------------------------------------------------------------


def flatten(
    layer: tuple[tuple[int, ...], ...], scale: float
) -> list[tuple[float, float]]:
    """Sample the quadratic segments for Pillow's polygon renderer."""
    x, y = layer[0]
    points = [(x * scale, y * scale)]
    for segment in layer[1:]:
        end_x, end_y = segment[-2:]
        if len(segment) == 4:
            cx, cy = segment[:2]
            for step in range(1, 32):
                t = step / 32
                u = 1 - t
                points.append(
                    (
                        (u * u * x + 2 * u * t * cx + t * t * end_x) * scale,
                        (u * u * y + 2 * u * t * cy + t * t * end_y) * scale,
                    )
                )
        points.append((end_x * scale, end_y * scale))
        x, y = end_x, end_y
    return points


def render(size: int, *, full_bleed: bool = False, macos: bool = False) -> Image.Image:
    """Draw at 4x for smooth edges. Only macOS needs an inset tile."""
    canvas = size * 4
    inset = round(canvas * 100 / 1024) if macos else 0
    span = canvas - 2 * inset
    scale = span / 512
    tile = Image.new("RGB", (span, span))
    draw = ImageDraw.Draw(tile)

    # Lines of constant x - y run perpendicular to the diagonal gradient.
    start, middle, end = map(ImageColor.getrgb, GRADIENT)
    for d in range(1 - span, span):
        target = start if d < 0 else end
        t = abs(d) / span
        color = tuple(round(a + (b - a) * t) for a, b in zip(middle, target))
        draw.line((d, 0, d + span, span), fill=color)

    for layer in LAYERS:
        draw.polygon(flatten(layer, scale), fill="white")

    if full_bleed:
        # iOS supplies its own mask and requires an opaque RGB source.
        return tile.resize((size, size), Image.LANCZOS)

    mask = Image.new("L", tile.size)
    ImageDraw.Draw(mask).rounded_rectangle(
        (0, 0, span - 1, span - 1), radius=TILE_RADIUS * scale, fill=255
    )
    image = Image.new("RGBA", (canvas, canvas))
    image.paste(tile, (inset, inset), mask)
    return image.resize((size, size), Image.LANCZOS)


# --- svg ---------------------------------------------------------------------


def path_data(layer: tuple[tuple[int, ...], ...]) -> str:
    x, y = layer[0]
    commands = [f"M{x} {y}"]
    for segment in layer[1:]:
        command = "L" if len(segment) == 2 else "Q"
        commands.append(command + " ".join(map(str, segment)))
    return " ".join(commands) + "Z"


def svg(mark_only: bool = False) -> str:
    tile = (
        ""
        if mark_only
        else f"""  <defs>
    <linearGradient id="schist-fill" x1="0" y1="512" x2="512" y2="0" gradientUnits="userSpaceOnUse">
      <stop offset="0" stop-color="{GRADIENT[0]}"/>
      <stop offset="0.5" stop-color="{GRADIENT[1]}"/>
      <stop offset="1" stop-color="{GRADIENT[2]}"/>
    </linearGradient>
  </defs>
  <rect width="512" height="512" rx="{TILE_RADIUS}" fill="url(#schist-fill)"/>
"""
    )
    paths = "\n".join(f'    <path d="{path_data(layer)}"/>' for layer in LAYERS)
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">
  <title>Schist</title>
{tile}  <g fill="#fff">
{paths}
  </g>
</svg>
"""


# --- outputs -----------------------------------------------------------------

ICO_SIZES = (16, 24, 32, 48, 64, 128, 256)
PREVIEW_SIZES = (512, 256, 128, 64, 32, 16)

# The chunk types `iconutil` emits, as (OSType, pixel size).  Each pair is a
# logical size and its @2x twin.
ICNS_CHUNKS = (
    (b"ic04", 16),
    (b"ic11", 32),
    (b"ic05", 32),
    (b"ic12", 64),
    (b"ic07", 128),
    (b"ic13", 256),
    (b"ic08", 256),
    (b"ic14", 512),
    (b"ic09", 512),
    (b"ic10", 1024),
)


def icns_data(ostype: bytes, image: Image.Image) -> bytes:
    # macOS expects premultiplied planar ARGB for the 16 and 32 point 1x icons.
    # These planes are multiples of 128 bytes, so encode them as full
    # literal runs (0x7f means copy the next 128 bytes).
    if ostype in (b"ic04", b"ic05"):
        r, g, b, a = image.convert("RGBa").split()
        planes = b"".join(channel.tobytes() for channel in (a, r, g, b))
        return b"ARGB" + b"".join(
            b"\x7f" + planes[i : i + 128] for i in range(0, len(planes), 128)
        )

    buf = io.BytesIO()
    image.save(buf, format="PNG")
    return buf.getvalue()


def write_icns(path: str) -> None:
    """Assemble length-prefixed icon chunks without requiring macOS."""
    chunks = b""
    for ostype, size in ICNS_CHUNKS:
        data = icns_data(ostype, render(size, macos=True))
        chunks += ostype + struct.pack(">I", len(data) + 8) + data
    with open(path, "wb") as f:
        f.write(b"icns" + struct.pack(">I", len(chunks) + 8) + chunks)


def main() -> None:
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

    def out(*parts: str) -> str:
        path = os.path.join(root, *parts)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        return path

    with open(out("assets", "logo", "schist.svg"), "w") as f:
        f.write(svg())
    with open(out("assets", "logo", "schist-mark.svg"), "w") as f:
        f.write(svg(mark_only=True))

    render(512).save(out("assets", "logo", "schist-512.png"))
    render(1024).save(out("assets", "logo", "schist-1024.png"))
    render(256).save(out("packaging", "linux", "schist.png"))
    # iOS applies its own corner mask; the source must fill the square and
    # have no alpha channel. actool derives the iPhone and iPad sizes.
    render(1024, full_bleed=True).save(
        out("packaging", "ios", "Assets.xcassets", "AppIcon.appiconset", "AppIcon.png")
    )
    render(192).save(
        out("packaging", "android", "res", "mipmap-xxxhdpi", "ic_launcher.png")
    )

    # Pillow uses the largest icon as the base for the multi-size ICO.
    icons = [render(s) for s in ICO_SIZES]
    icons[-1].save(
        out("packaging", "windows", "schist.ico"),
        sizes=[(s, s) for s in ICO_SIZES],
        append_images=icons[:-1],
    )
    write_icns(out("packaging", "macos", "schist.icns"))

    # A single strip of every size the icon actually gets shown at.
    gap, pad = 16, 16
    width = sum(PREVIEW_SIZES) + gap * (len(PREVIEW_SIZES) - 1) + pad * 2
    sheet = Image.new("RGBA", (width, max(PREVIEW_SIZES) + pad * 2), (40, 42, 46, 255))
    x = pad
    for size in PREVIEW_SIZES:
        icon = render(size)
        sheet.alpha_composite(icon, (x, pad))
        x += size + gap
    sheet.save(out("assets", "logo", "preview.png"))

    print("wrote assets/logo, packaging/{macos,windows,linux,ios,android} icons")


if __name__ == "__main__":
    main()
