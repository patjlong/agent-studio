"""Render the original Agent Studio robot geometry into native icon assets."""
from pathlib import Path
from PIL import Image, ImageDraw

root = Path(__file__).resolve().parent
canvas = Image.new("RGBA", (1024, 1024), (0, 0, 0, 0))
draw = ImageDraw.Draw(canvas)
draw.rounded_rectangle((32, 32, 992, 992), radius=224, fill="#0e171c")
draw.ellipse((150, 146, 874, 870), fill="#1d2b31", outline="#3a4f54", width=8)
draw.rounded_rectangle((330, 664, 694, 830), radius=80, fill="#84986d")
draw.rounded_rectangle((492, 214, 532, 340), radius=20, fill="#bbdc9c")
draw.ellipse((473, 172, 551, 250), fill="#efad89")
for x in (220, 730):
    draw.rounded_rectangle((x, 443, x + 74, 609), radius=24, fill="#84986d")
draw.rounded_rectangle((270, 328, 754, 718), radius=92, fill="#bbdc9c")
draw.rounded_rectangle((320, 412, 704, 584), radius=54, fill="#0e171c")
for x in (416, 608):
    draw.ellipse((x - 34, 462, x + 34, 530), fill="#bbdc9c")
    draw.ellipse((x - 1, 476, x + 19, 496), fill="#eff1e6")
draw.arc((465, 598, 559, 655), start=20, end=160, fill="#0e171c", width=16)
draw.ellipse((641, 728, 691, 778), fill="#e8cc87")
canvas.save(root / "agent-studio-1024.png")
canvas.resize((256, 256), Image.Resampling.LANCZOS).save(root / "agent-studio-256.png")
canvas.save(root / "agent-studio.ico", sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)])
print("Created original robot PNG and ICO assets in", root)
