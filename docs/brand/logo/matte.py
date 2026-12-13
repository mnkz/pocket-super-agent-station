"""Déduit un PNG transparent de deux rendus (fond noir, fond blanc)."""
import sys
from PIL import Image, ImageChops

b = Image.open(sys.argv[1]).convert("RGB")
w = Image.open(sys.argv[2]).convert("RGB")
diff = ImageChops.subtract(w, b).convert("L")  # 255 - alpha*255
alpha = diff.point(lambda v: 255 - v)
# couleur = rendu sur noir / alpha
out = Image.new("RGBA", b.size)
px_b, px_a = b.load(), alpha.load()
po = out.load()
for y in range(b.size[1]):
    for x in range(b.size[0]):
        a = px_a[x, y]
        if a:
            c = px_b[x, y]
            po[x, y] = (min(255, c[0] * 255 // a), min(255, c[1] * 255 // a), min(255, c[2] * 255 // a), a)
out.save(sys.argv[3])
