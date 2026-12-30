"""Draws the logo: a wing profile with its aileron down. Needs shapely, pillow and rsvg-convert.
Writes aileron.svg, aileron.ico (on black, for the taskbar and the file), tray.ico (no background) and logo.png (for the window)."""
import io, math, struct, subprocess
from pathlib import Path
from PIL import Image
from shapely.affinity import rotate
from shapely.geometry import Polygon, box

HERE = Path(__file__).parent
WHITE, TEAL = "#ffffff", "#62dadd"

def profile(thick, camber, at, n=200):
    """Upper and lower line of a NACA four-digit profile."""
    up, low = [], []
    for i in range(n + 1):
        x = (1 - math.cos(math.pi * i / n)) / 2
        half = 5 * thick * (0.2969 * math.sqrt(x) - 0.1260 * x - 0.3516 * x**2 + 0.2843 * x**3 - 0.1036 * x**4)
        side = (at, x, 0) if x < at else (1 - at, 1 - x, 0)
        mid = camber / side[0]**2 * (2 * at * x - x * x if x < at else 1 - 2 * at + 2 * at * x - x * x)
        a = math.atan(2 * camber / side[0]**2 * (at - x))
        up.append((x - half * math.sin(a), mid + half * math.cos(a)))
        low.append((x + half * math.sin(a), mid - half * math.cos(a)))
    return up, low

def height(line, x):
    for a, b in zip(line, line[1:]):
        if a[0] <= x <= b[0]:
            return a[1] + (b[1] - a[1]) * (x - a[0]) / ((b[0] - a[0]) or 1)
    return line[-1][1]

def parts(thick=.26, camber=.08, cut=.68, gap=.030, down=26, nose=.4, soft=.014, tilt=-10):
    up, low = profile(thick, camber, .38)
    body = Polygon(up + low[::-1][:-1]).buffer(0)
    top, bottom = height(up, cut), height(low, cut)
    tall, mid = top - bottom, (top + bottom) / 2
    front = [(cut - nose * tall * math.cos(a), mid + tall / 2 * math.sin(a)) for a in (math.pi / 2 - math.pi * i / 60 for i in range(61))]
    flap = body.intersection(box(cut, -1, 2, 1)).union(Polygon(front)).intersection(body)
    # It turns around its upper edge, so the top of the wing stays one line.
    flap = rotate(flap, -down, origin=(cut, top)).buffer(-soft).buffer(soft + .004, quad_segs=16)
    wing = body.intersection(box(-1, -1, cut, 1)).difference(flap.buffer(gap, quad_segs=32))
    wing = max(getattr(wing, "geoms", [wing]), key=lambda g: g.area).buffer(-soft).buffer(soft, quad_segs=16)
    return [rotate(g, tilt, origin=(0, 0)) for g in (wing, flap)]

def svg(margin, tile, **shape):
    n = 256
    wing, flap = parts(**shape)
    x0, y0, x1, y1 = wing.union(flap).bounds
    s = n * (1 - 2 * margin) / (x1 - x0)
    dx, dy = n / 2 - (x0 + x1) / 2 * s, n / 2 + (y0 + y1) / 2 * s
    path = lambda g: "M" + "L".join(f"{x * s + dx:.2f} {dy - y * s:.2f}" for x, y in g.exterior.coords[:-1]) + "Z"
    back = f'<rect width="{n}" height="{n}" rx="{n * .22}" fill="#000"/>' if tile else ""
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {n} {n}">{back}<path d="{path(wing)}" fill="{WHITE}"/><path d="{path(flap)}" fill="{TEAL}"/></svg>'

def shape_for(size):
    """Small icons need a stouter wing and a wider gap to stay readable."""
    if size <= 20:
        return dict(thick=.36, camber=.06, cut=.60, gap=.07, down=28, nose=.15, soft=.004, tilt=-12)
    if size <= 36:
        return dict(thick=.32, camber=.07, cut=.64, gap=.045, down=28, nose=.25, soft=.008, tilt=-12)
    return {}

def picture(size, margin, tile):
    done = subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size)], input=svg(margin, tile, **shape_for(size)).encode(), capture_output=True, check=True)
    return Image.open(io.BytesIO(done.stdout)).convert("RGBA")

def ico(path, sizes, margin, tile):
    entries = []
    for n in sizes:
        im = picture(n, margin, tile)
        if n >= 64:
            out = io.BytesIO()
            im.save(out, "PNG", optimize=True)
            data = out.getvalue()
        else:
            # Older parts of Windows only read small icons as bitmaps, stored from the bottom up, with a mask nobody uses.
            row = (n + 31) // 32 * 4
            data = struct.pack("<IiiHHIIiiII", 40, n, n * 2, 1, 32, 0, 0, 0, 0, 0, 0) + im.transpose(Image.FLIP_TOP_BOTTOM).tobytes("raw", "BGRA") + bytes(row * n)
        entries.append((n, data))
    at = 6 + 16 * len(entries)
    head = struct.pack("<HHH", 0, 1, len(entries))
    for n, data in entries:
        head += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(data), at)
        at += len(data)
    path.write_bytes(head + b"".join(d for _, d in entries))

if __name__ == "__main__":
    (HERE / "aileron.svg").write_text(svg(.10, True))
    ico(HERE / "aileron.ico", [16, 20, 24, 32, 40, 48, 60, 64, 72, 96, 128, 256], .10, True)
    ico(HERE / "tray.ico", [16, 20, 24, 28, 32, 40, 48, 64], .0, False)
    picture(128, .0, False).save(HERE / "logo.png", optimize=True)
