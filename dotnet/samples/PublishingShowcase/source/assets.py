from pathlib import Path
from PIL import Image, ImageDraw, ImageFont
import math
import random

base = Path(__file__).resolve().parents[1] / "assets"
base.mkdir(exist_ok=True)
random.seed(1971)
im = Image.new("RGB", (1200, 440), "#f0e6d6")
d = ImageDraw.Draw(im)
for y in range(440):
    d.line((0,y,1200,y), fill=(240-y//21,230-y//27,216-y//31))
d.ellipse((833,43,983,193),fill="#d98c58")
for idx, hue in enumerate(("#abb8a0","#8aaea5","#5f8c83","#36675f","#244b4b")):
    y0=204+idx*42
    points=[(x,int(y0+33*math.sin(x/(180+idx*19)+idx)+22*math.sin(x/105+idx*.3))) for x in range(0,1201,12)]
    d.polygon([*points,(1200,440),(0,440)],fill=hue)
for _ in range(250):
    x=random.randrange(1200); y=random.randrange(354,438)
    d.line((x,y,x-random.randrange(-3,4),y-4), fill="#3d6861")
im.save(base/"coastal-ridge.jpg",quality=88)
im=Image.new("RGBA",(600,320),(255,255,255,0)); d=ImageDraw.Draw(im)
d.rounded_rectangle((0,0,599,319),radius=25,fill="#E8F2EF")
for y in range(37,300,38):
    coords=[(x,y+round(19*math.sin(x/90+y/30))) for x in range(15,586,5)]
    d.line(coords,fill="#91B2A7",width=2)
waypoints=[(48,259),(148,204),(192,220),(290,117),(428,112),(511,52)]
d.line(waypoints,fill="#194F54",width=6)
for x,y in waypoints:
    d.ellipse((x-8,y-8,x+8,y+8),fill="#CC733C",outline="#F8EFE2",width=2)
im.save(base/"transect-map.png",dpi=(144,144))
im=Image.new("RGBA",(144,144));d=ImageDraw.Draw(im)
d.rounded_rectangle((2,2,141,141),radius=27,fill="#173C46")
d.arc((24,17,119,116),start=196,end=350,fill="#F4C07A",width=9)
for yp in (81,97,113):d.line((36,yp,108,yp),fill="#DDF0E9",width=5)
im.save(base/"field-mark.png")
