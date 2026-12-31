"""Generate original Swiss Army Tool artwork. Requires Pillow; not needed to build."""
from pathlib import Path
from PIL import Image, ImageDraw
import math

ROOT = Path(__file__).resolve().parents[1] / "assets"
ROOT.mkdir(exist_ok=True)
S = 4

def canvas():
    image = Image.new("RGBA", (256 * S, 256 * S))
    return image, ImageDraw.Draw(image)

def scaled(points):
    return [(int(x * S), int(y * S)) for x, y in points]

def polygon(draw, points, fill):
    draw.polygon(scaled(points), fill=fill)

def line(draw, points, fill, width=8):
    draw.line(scaled(points), fill=fill, width=width * S, joint="curve")

def rounded(draw, box, radius, fill):
    draw.rounded_rectangle(tuple(int(v * S) for v in box), radius * S, fill=fill)

def save(image, name):
    image.resize((256, 256), Image.Resampling.LANCZOS).save(ROOT / f"{name}.png")
    image.save(ROOT / f"{name}.ico", sizes=[(n, n) for n in (16, 20, 24, 32, 48, 64, 128, 256)])

image, draw = canvas()
# Open steel blade, screwdriver and red pocket-knife scales.
polygon(draw, [(104, 127), (114, 55), (151, 15), (163, 62), (142, 135)], "#cbd5e1")
polygon(draw, [(119, 116), (133, 59), (151, 30), (148, 70), (134, 124)], "#f8fafc")
polygon(draw, [(136, 137), (196, 60), (216, 53), (225, 64), (216, 84), (156, 154)], "#94a3b8")
line(draw, [(67, 151), (39, 114), (45, 98)], "#cbd5e1", 13)
rounded(draw, (35, 122, 224, 214), 43, "#991b1b")
rounded(draw, (30, 114, 220, 202), 42, "#ef3340")
rounded(draw, (48, 125, 202, 139), 7, "#ff6b74")
rounded(draw, (110, 142, 138, 179), 3, "#ffffff")
rounded(draw, (101, 151, 147, 170), 3, "#ffffff")
for x in (59, 190):
    draw.ellipse(( (x-7)*S, 151*S, (x+7)*S, 165*S), fill="#e2e8f0")
    draw.ellipse(( (x-3)*S, 155*S, (x+3)*S, 161*S), fill="#64748b")
save(image, "SwissArmyTool")

image, draw = canvas()
# General: a custom gear with a central hub.
points = []
for i in range(64):
    angle = i * math.tau / 64
    r = 103 if i % 8 in (1, 2, 3, 4) else 83
    points.append((128 + r * math.cos(angle), 128 + r * math.sin(angle)))
polygon(draw, points, "#64748b")
draw.ellipse((72*S, 72*S, 184*S, 184*S), fill="#e2e8f0")
draw.ellipse((99*S, 99*S, 157*S, 157*S), fill="#64748b")
save(image, "general")

image, draw = canvas()
# SleepInX: moon and two small stars.
draw.ellipse((31*S, 27*S, 221*S, 223*S), fill="#6366f1")
draw.ellipse((98*S, 9*S, 245*S, 159*S), fill=(0, 0, 0, 0))
for x, y, r in [(182, 59, 19), (218, 115, 11)]:
    polygon(draw, [(x, y-r), (x+5, y-5), (x+r, y), (x+5, y+5),
                   (x, y+r), (x-5, y+5), (x-r, y), (x-5, y-5)], "#f59e0b")
save(image, "sleepinx")

image, draw = canvas()
# ICA Watcher: folder with a watchful eye.
rounded(draw, (20, 58, 123, 112), 13, "#f59e0b")
rounded(draw, (20, 82, 237, 211), 16, "#fbbf24")
polygon(draw, [(39, 151), (59, 124), (90, 110), (133, 110), (170, 127),
               (195, 151), (171, 177), (133, 192), (90, 192), (59, 177)], "#ffffff")
draw.ellipse((89*S, 118*S, 151*S, 184*S), fill="#0d9488")
draw.ellipse((108*S, 135*S, 134*S, 165*S), fill="#134e4a")
draw.ellipse((111*S, 133*S, 122*S, 144*S), fill="#ffffff")
save(image, "ica_watcher")
