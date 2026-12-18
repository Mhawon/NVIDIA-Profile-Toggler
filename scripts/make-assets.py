"""Generates assets/scene.jpg (the sample scene shown for each profile) and the app icon.

Run from the repository root: uv run --with numpy --with pillow python scripts/make-assets.py
"""
import numpy as np
from PIL import Image, ImageDraw, ImageFilter
rng=np.random.default_rng(11); W,H=1600,900
def noise(w,h,octs,seed):
    r=np.random.default_rng(seed); out=np.zeros((h,w)); amp=1;tot=0
    for o in octs:
        g=Image.fromarray((r.random((max(2,h//o+2),max(2,w//o+2)))*255).astype('uint8')).resize((w,h),Image.BICUBIC)
        out+=amp*np.asarray(g)/255.; tot+=amp; amp*=.55
    return out/tot
y=np.linspace(0,1,H)[:,None]; x=np.linspace(0,1,W)[None,:]
def mix(a,b,t): return np.array(a)*(1-t[...,None])+np.array(b)*t[...,None]
t=np.clip(y/.6,0,1)*np.ones((1,W))
sky=mix([38,52,78],[176,128,104],t**1.7)
cl=noise(W,H,[420,200,90,40],3); cl=np.clip((cl-.48)*4,0,1)*(1-t*.5)
sky=sky*(1-.35*cl[...,None])+np.array([120,92,100])*.35*cl[...,None]
glow=np.exp(-(((x-.66)/.22)**2+((y-.56)/.16)**2)); sky+=glow[...,None]*np.array([70,38,10])
img=sky
def layer(base,amp,col,trees,seed,size,haze,at=None):
    global img
    r=np.random.default_rng(seed)
    n=noise(W,2,[400,170,80],seed)[0]; top=(base+(n-.5)*amp)*H
    S=2; m=Image.new('L',(W*S,H*S),0); d=ImageDraw.Draw(m)
    d.polygon([(0,H*S)]+[(i*S,top[i]*S) for i in range(0,W,4)]+[(W*S,top[-1]*S),(W*S,H*S)],fill=255)
    for q in range(len(at) if at else trees):
        cx=at[q][0] if at else r.integers(0,W); h=at[q][1] if at else size*(.55+r.random()*.75); b=top[min(max(cx,0),W-1)]+8; w=h*.17
        k=int(10+h/15)
        d.line([(cx*S,b*S),(cx*S,(b-h)*S)],fill=255,width=max(2,int(h/90*S)))
        for j in range(k):
            f=j/k; yy=b-h+f*h*.9; ww=w*(.04+f**.95)*(.65+r.random()*.6)
            d.polygon([(cx*S,(yy-h*.06)*S),((cx-ww)*S,(yy+h*.07)*S),(cx*S,(yy+h*.04)*S),((cx+ww*(.8+.4*r.random()))*S,(yy+h*.07)*S)],fill=255)
    a=np.asarray(m.resize((W,H),Image.LANCZOS))/255.
    tex=noise(W,H,[60,24,10,4],seed+50)
    c=np.array(col)*(0.6+.8*tex[...,None])
    hz=np.clip((y-base)*3,0,1)*haze
    c=c*(1-hz[...,None])+np.array([128,112,112])*hz[...,None]
    img=img*(1-a[...,None])+c*a[...,None]
layer(.50,.16,[92,90,108],240,21,60,.35)
layer(.58,.14,[58,66,74],190,22,105,.28)
layer(.67,.10,[33,44,42],110,23,170,.15)
# field
layer(.76,.05,[38,42,26],0,24,0,0)
# cabin
def poly(p,c,blur=.6):
    global img
    m=Image.new('L',(W,H),0); ImageDraw.Draw(m).polygon(p,fill=255)
    a=np.asarray(m.filter(ImageFilter.GaussianBlur(blur)))/255.
    tex=.75+.5*noise(W,H,[30,8,3],77); img=img*(1-a[...,None])+np.array(c)*tex[...,None]*a[...,None]
poly([(905,610),(1180,602),(1180,735),(905,742)],[38,31,27])
poly([(1180,602),(1300,618),(1300,728),(1180,735)],[22,20,21])
poly([(880,618),(950,525),(1165,516),(1210,606)],[58,34,30])
poly([(1165,516),(1210,606),(1322,622),(1262,540)],[30,22,24])
poly([(1085,512),(1085,470),(1110,470),(1110,512)],[34,28,28])
for a,b in((940,648),(1105,643)): poly([(a,b),(a+48,b-1),(a+48,b+40),(a,b+41)],[240,168,78])
poly([(1025,646),(1065,645),(1065,737),(1025,739)],[15,13,13])
for cx,cy,s,k in((964,668,80,.5),(1129,663,80,.5),(1000,790,190,.16)):
    g=np.exp(-(((np.arange(W)[None,:]-cx)/s)**2+((np.arange(H)[:,None]-cy)/(s*.6))**2)); img=img+g[...,None]*np.array([210,120,40])*k
# a red barrel & blue tarp for colour
poly([(1232,690),(1262,690),(1262,742),(1232,742)],[120,28,22])
poly([(770,742),(835,704),(878,742)],[26,62,100])
# hidden figure by the tree line, very dark
def fig(cx,by,h,c):
    poly([(cx-h*.13,by),(cx-h*.15,by-h*.5),(cx-h*.17,by-h*.82),(cx+h*.17,by-h*.82),(cx+h*.15,by-h*.5),(cx+h*.13,by),(cx+h*.02,by),(cx,by-h*.4),(cx-h*.03,by)],c)
    poly([(cx+h*.08*np.cos(q),by-h*.91+h*.1*np.sin(q)) for q in np.linspace(0,6.28,20)],c)
    poly([(cx-h*.1,by-h*.62),(cx+h*.42,by-h*.7),(cx+h*.42,by-h*.67),(cx-h*.08,by-h*.56)],[c[0]*.6]*3)
# dark foreground
layer(.93,.10,[14,18,13],0,26,0,0,[(60,760),(190,560),(318,690),(1480,640),(1580,780),(1395,380),(640,250)])
fig(452,822,150,[17,18,15])
# fg grass
m=Image.new('L',(W,H),0); d=ImageDraw.Draw(m)
for _ in range(5200):
    gx=rng.integers(0,W); hh=rng.integers(20,95); d.line([(gx,H),(gx+rng.integers(-16,16),H-hh)],fill=255,width=1)
a=np.asarray(m)/255.; img=img*(1-a[...,None]*.8)+np.array([24,27,15])*a[...,None]*.8
vig=1-.45*(((x-.55)/.75)**2+((y-.5)/.9)**2); img=img*np.clip(vig,0,1)[...,None]
dark=1-.45*np.exp(-((x-.2)/.22)**2)*np.clip((y-.55)*4,0,1); img*=dark[...,None]
img+=np.random.default_rng(1).normal(0,2.2,(H,W,1)); img=np.clip(img,0,255)
Image.fromarray(img.astype("uint8")).resize((1280, 720), Image.LANCZOS).save("assets/scene.jpg", quality=88)


def icon(size):
    """A picture split in two: with the profile, and without."""
    k = 8
    n = size * k
    u = n / 16
    im = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    ImageDraw.Draw(im).rounded_rectangle([0, 0, n - 1, n - 1], 3.5 * u, fill=(27, 27, 27, 255))
    half = Image.new("RGBA", (n, n), (138, 138, 138, 255))
    half.paste((255, 255, 255, 255), (0, 0, n // 2, n))
    mask = Image.new("L", (n, n), 0)
    ImageDraw.Draw(mask).rounded_rectangle([2 * u, 2 * u, n - 1 - 2 * u, n - 1 - 2 * u], 2 * u, fill=255)
    im.paste(half, (0, 0), mask)
    return im.resize((size, size), Image.LANCZOS)


icon(256).save("assets/icon.png")
sizes = [16, 20, 24, 32, 48, 64, 256]
frames = [icon(s) for s in sizes]
frames[-1].save("assets/icon.ico", sizes=[(s, s) for s in sizes], append_images=frames[:-1])
