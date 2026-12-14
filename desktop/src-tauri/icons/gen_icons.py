"""Generate Nexus pixel-style icons: tray (16px) and app bundle icons."""
from PIL import Image
import os, sys
out = sys.argv[1]
# 16x16 pixel glyph: four mesh nodes linked around a centre hub (Nexus mesh).
G = [
"................",
"..##........##..",
".####......####.",
".####......####.",
"..##+......+##..",
"....++....++....",
".....++..++.....",
"......####......",
"......####......",
".....++..++.....",
"....++....++....",
"..##+......+##..",
".####......####.",
".####......####.",
"..##........##..",
"................",
]
def glyph(fg, link, bg=(0,0,0,0)):
    im = Image.new("RGBA", (16,16), bg)
    for y,row in enumerate(G):
        for x,c in enumerate(row):
            if c == "#": im.putpixel((x,y), fg)
            elif c == "+": im.putpixel((x,y), link)
    return im
# macOS menu bar: template image (black + alpha), the OS tints it.
glyph((0,0,0,255),(0,0,0,170)).save(os.path.join(out,"tray-template.png"))
# Windows / Linux tray: brand orange nodes, light links, readable on dark and light taskbars.
glyph((255,106,43,255),(255,180,140,255)).save(os.path.join(out,"tray.png"))
# App icon: orange glyph on a near-black rounded tile, scaled with nearest-neighbour.
def app_icon(size):
    tile = Image.new("RGBA",(size,size),(0,0,0,0))
    from PIL import ImageDraw
    d = ImageDraw.Draw(tile)
    r = size//5
    d.rounded_rectangle([0,0,size-1,size-1], r, fill=(14,14,16,255))
    g = glyph((255,106,43,255),(255,180,140,255)).resize((size*3//4,)*2, Image.NEAREST)
    tile.alpha_composite(g, ((size-g.width)//2,)*2)
    return tile
for name,s in [("32x32.png",32),("128x128.png",128),("128x128@2x.png",256),("icon.png",512)]:
    app_icon(s).save(os.path.join(out,name))
big = app_icon(1024)
big.save(os.path.join(out,"icon.ico"), sizes=[(16,16),(24,24),(32,32),(48,48),(64,64),(128,128),(256,256)])
big.save(os.path.join(out,"icon.icns"))
