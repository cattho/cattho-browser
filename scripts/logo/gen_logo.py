# -*- coding: utf-8 -*-
"""Genera los SVG fuente del logo de Cattho a partir de la geometría medida sobre la
referencia: cattho-icon.svg (icono completo, 512) y cattho-mark.svg (marca, 64).

Uso:
    py scripts/logo/gen_logo.py [carpeta_salida]

Sin argumentos escribe en assets/logo. Los PNG, el .ico y los .rgba se derivan de estos
SVG con `node scripts/logo/build_assets.mjs`.
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.normpath(os.path.join(HERE, "..", "..", "assets", "logo"))
os.makedirs(OUT, exist_ok=True)

AXIS = 485.75
K = 512.0 / 844.0          # recorte (844 px de baldosa) -> icono (512)
S = 0.108                  # recorte -> marca (rejilla de 64)
CX, CY = 486.0, 475.5      # centro del gato en el recorte


def mx(x):
    return 971.5 - x


def ic(p):
    return ((p[0] - 64.5) * K, (p[1] - 54.5) * K)


def mk(p):
    return (32 + (p[0] - CX) * S, 32 + (p[1] - CY) * S)


def num(v, dec):
    s = f"{v:.{dec}f}".rstrip('0').rstrip('.')
    return "0" if s in ("-0", "") else s


def path_str(cmds, tf, dec):
    """cmds: lista de (cmd, [puntos en coords de recorte]); tf transforma cada punto."""
    out = []
    for c, pts in cmds:
        if c == "Z":
            out.append("Z")
        else:
            out.append(c + " ".join(f"{num(tf(p)[0], dec)} {num(tf(p)[1], dec)}" for p in pts))
    return "".join(out)


# --------------------------------------------------------------------------
# Geometría del gato (coordenadas del recorte de referencia, 960x960)
# --------------------------------------------------------------------------
T_L = (261.4, 210.3); N_L = (262.0, 448.0); W_L = (231.5, 560.0); M_L = (324.0, 660.0); C = (485.75, 741.0)
J_L = (397.0, 332.0); PK = (485.75, 318.5); Q_L = (340.0, 255.0)


def mp(p):
    return (mx(p[0]), p[1])


T_R, N_R, W_R, M_R, J_R, Q_R = mp(T_L), mp(N_L), mp(W_L), mp(M_L), mp(J_L), mp(Q_L)

outline = [
    ("M", [T_L]),
    ("C", [(249.4, 270.5), (229.7, 338.1), N_L]),
    ("C", [(251.0, 474.0), (232.5, 514.0), W_L]),
    ("C", [(231.5, 579.6), (269.7, 627.8), M_L]),
    ("C", [(455.9, 738.2), (434.3, 736.9), C]),
    ("C", [mp((434.3, 736.9)), mp((455.9, 738.2)), M_R]),
    ("C", [mp((269.7, 627.8)), mp((231.5, 579.6)), W_R]),
    ("C", [mp((232.5, 514.0)), mp((251.0, 474.0)), N_R]),
    ("C", [mp((229.7, 338.1)), mp((249.4, 270.5)), T_R]),
    ("Q", [Q_R, J_R]),
    ("C", [(551.5, 321.0), (519.5, 318.5), PK]),
    ("C", [(452.0, 318.5), (420.0, 321.0), J_L]),
    ("Q", [Q_L, T_L]),
    ("Z", []),
]

# Rellenos de oreja (oreja izquierda; la derecha es su reflejo)
Tf = (272.0, 236.0); Q1c = (317.0, 300.0); Rf = (350.0, 364.5)
Q2c = (298.5, 404.0); Bf = (277.0, 445.5)
H1, H2, H3 = (250.0, 436.0), (238.0, 340.0), (250.0, 238.0)


def qpt(p0, p1, p2, t):
    mt = 1 - t
    return (mt*mt*p0[0] + 2*mt*t*p1[0] + t*t*p2[0], mt*mt*p0[1] + 2*mt*t*p1[1] + t*t*p2[1])


tU = 0.39
U = qpt(Tf, Q1c, Rf, tU)
A1 = ((1-tU)*Q1c[0] + tU*Rf[0], (1-tU)*Q1c[1] + tU*Rf[1])
tB = 0.72
B2 = qpt(Rf, Q2c, Bf, tB)
C2 = ((1-tB)*Q2c[0] + tB*Bf[0], (1-tB)*Q2c[1] + tB*Bf[1])
V = (322.0, 357.0)


def fill_cmds(flip=False):
    m = mp if flip else (lambda p: p)
    return [("M", [m(Tf)]), ("Q", [m(Q1c), m(Rf)]), ("Q", [m(Q2c), m(Bf)]),
            ("L", [m(H1), m(H2), m(H3)]), ("Z", [])]


def light_cmds(flip=False):
    m = mp if flip else (lambda p: p)
    return [("M", [m(U)]), ("Q", [m(A1), m(Rf)]), ("Q", [m(C2), m(B2)]), ("L", [m(V)]), ("Z", [])]


# Ojo (hoja/llama cian) en el lado derecho
Ae = (650.5, 483.5); Se = (545.5, 530.0); Be = (524.5, 598.5); Ce = (553.5, 561.5); De = (626.5, 533.0)
eye = [
    ("M", [Ae]),
    ("C", [(565.9, 505.6), (552.8, 508.1), Se]),
    ("C", [(536.0, 551.0), (535.0, 566.0), Be]),
    ("C", [(538.0, 578.0), (545.0, 570.0), Ce]),
    ("C", [(567.0, 550.5), (614.0, 553.0), De]),
    ("C", [(631.9, 524.5), (639.2, 512.1), Ae]),
    ("Z", []),
]

# --------------------------------------------------------------------------
# Gradientes de la marca (coordenadas M: 64x64, unidades de usuario)
# --------------------------------------------------------------------------
g_white_y1 = mk((0, 199))[1]; g_white_y2 = mk((0, 753))[1]
g_earD_y1 = mk((0, 236))[1]; g_earD_y2 = mk((0, 446))[1]
g_earL_y1 = mk((0, 287))[1]; g_earL_y2 = mk((0, 422))[1]
g_eye_a = mk((535, 580)); g_eye_b = mk((650, 488))
g_glow_c = mk((592, 540)); g_glow_r = 95 * S


def mark_defs(prefix="ct-", glow=True):
    d = []
    d.append(f'<linearGradient id="{prefix}w" x1="0" y1="{num(g_white_y1,2)}" x2="0" y2="{num(g_white_y2,2)}" gradientUnits="userSpaceOnUse">'
             f'<stop stop-color="#f6f7f6"/><stop offset=".45" stop-color="#e8ecee"/><stop offset="1" stop-color="#c2ccd5"/></linearGradient>')
    d.append(f'<linearGradient id="{prefix}d" x1="0" y1="{num(g_earD_y1,2)}" x2="0" y2="{num(g_earD_y2,2)}" gradientUnits="userSpaceOnUse">'
             f'<stop stop-color="#4c5462"/><stop offset="1" stop-color="#3f4754"/></linearGradient>')
    d.append(f'<linearGradient id="{prefix}l" x1="0" y1="{num(g_earL_y1,2)}" x2="0" y2="{num(g_earL_y2,2)}" gradientUnits="userSpaceOnUse">'
             f'<stop stop-color="#747d8b"/><stop offset="1" stop-color="#636c7a"/></linearGradient>')
    d.append(f'<linearGradient id="{prefix}e" x1="{num(g_eye_a[0],2)}" y1="{num(g_eye_a[1],2)}" x2="{num(g_eye_b[0],2)}" y2="{num(g_eye_b[1],2)}" gradientUnits="userSpaceOnUse">'
             f'<stop stop-color="#1dccf8"/><stop offset=".5" stop-color="#46e9db"/><stop offset="1" stop-color="#6efdc4"/></linearGradient>')
    if glow:
        d.append(f'<radialGradient id="{prefix}g">'
                 f'<stop stop-color="#2fe6d8" stop-opacity=".28"/><stop offset=".5" stop-color="#2fe6d8" stop-opacity=".1"/><stop offset="1" stop-color="#2fe6d8" stop-opacity="0"/></radialGradient>')
    return "".join(d)


def mark_body(prefix="ct-", glow=True, dec=2):
    b = []
    if glow:
        b.append(f'<ellipse cx="43.4" cy="38.6" rx="13.2" ry="8.8" transform="rotate(-34 43.4 38.6)" fill="url(#{prefix}g)"/>')
    b.append(f'<path d="{path_str(fill_cmds(False), mk, dec)}" fill="url(#{prefix}d)"/>')
    b.append(f'<path d="{path_str(fill_cmds(True), mk, dec)}" fill="url(#{prefix}d)"/>')
    b.append(f'<path d="{path_str(light_cmds(False), mk, dec)}" fill="url(#{prefix}l)"/>')
    b.append(f'<path d="{path_str(light_cmds(True), mk, dec)}" fill="url(#{prefix}l)"/>')
    b.append(f'<path d="{path_str(eye, mk, dec)}" fill="url(#{prefix}e)"/>')
    b.append(f'<path d="{path_str(outline, mk, dec)}" fill="none" stroke="url(#{prefix}w)" stroke-width="{num(23*S,2)}" stroke-linecap="round" stroke-linejoin="round"/>')
    return "".join(b)


# --------------------------------------------------------------------------
# cattho-icon.svg: baldosa 512x512 + marca
# --------------------------------------------------------------------------
# marca (64) -> icono (512): translate(tx,ty) scale(k)
k = K / S
tx = (CX - 64.5) * K - 32 * k
ty = (CY - 54.5) * K - 32 * k

icon_svg = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">'
    '<defs>'
    '<linearGradient id="ct-bg" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#2b2e3a"/><stop offset=".5" stop-color="#20232c"/><stop offset="1" stop-color="#101219"/></linearGradient>'
    '<filter id="ct-blur" x="-10%" y="-10%" width="120%" height="120%"><feGaussianBlur stdDeviation="9"/></filter>'
    '<linearGradient id="ct-edge" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#8fb0c0" stop-opacity=".56"/><stop offset=".26" stop-color="#67879a" stop-opacity=".46"/><stop offset=".5" stop-color="#4a6172" stop-opacity=".34"/><stop offset=".74" stop-color="#3a5868" stop-opacity=".32"/><stop offset="1" stop-color="#2f8ea2" stop-opacity=".4"/></linearGradient>'
    '<linearGradient id="ct-rim" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#7f9bab"/><stop offset=".28" stop-color="#4f6474"/><stop offset=".55" stop-color="#3a4b59"/><stop offset=".8" stop-color="#375b6b"/><stop offset="1" stop-color="#3c8093"/></linearGradient>'
    '<radialGradient id="ct-ctr" cx="1" cy="0" r=".34"><stop stop-color="#141720" stop-opacity=".55"/><stop offset=".4" stop-color="#141720" stop-opacity=".28"/><stop offset="1" stop-color="#141720" stop-opacity="0"/></radialGradient>'
    '<radialGradient id="ct-cbr" cx="1" cy="1" r=".42"><stop stop-color="#0f1118" stop-opacity=".82"/><stop offset=".45" stop-color="#0f1118" stop-opacity=".45"/><stop offset="1" stop-color="#0f1118" stop-opacity="0"/></radialGradient>'
    '<radialGradient id="ct-cbl" cx="0" cy="1" r=".34"><stop stop-color="#14161d" stop-opacity=".5"/><stop offset=".4" stop-color="#14161d" stop-opacity=".25"/><stop offset="1" stop-color="#14161d" stop-opacity="0"/></radialGradient>'
    '<radialGradient id="ct-bc"><stop stop-color="#48b9cc" stop-opacity=".34"/><stop offset=".45" stop-color="#48b9cc" stop-opacity=".13"/><stop offset="1" stop-color="#48b9cc" stop-opacity="0"/></radialGradient>'
    '<clipPath id="ct-clip"><rect width="512" height="512" rx="106"/></clipPath>'
    + mark_defs("ct-") +
    '</defs>'
    '<g clip-path="url(#ct-clip)">'
    '<rect width="512" height="512" fill="url(#ct-bg)"/>'
    '<rect x="6" y="6" width="500" height="500" rx="100" fill="none" stroke="url(#ct-edge)" stroke-width="18" filter="url(#ct-blur)"/>'
    '<rect x="1.6" y="1.6" width="508.8" height="508.8" rx="104.4" fill="none" stroke="url(#ct-rim)" stroke-width="3.2"/>'
    '<rect width="512" height="512" fill="url(#ct-ctr)"/>'
    '<rect width="512" height="512" fill="url(#ct-cbr)"/>'
    '<rect width="512" height="512" fill="url(#ct-cbl)"/>'
    '<ellipse cx="256" cy="512" rx="185" ry="46" fill="url(#ct-bc)"/>'
    '</g>'
    f'<g transform="translate({num(tx,2)} {num(ty,2)}) scale({num(k,4)})">{mark_body("ct-")}</g>'
    '</svg>\n'
)

# --------------------------------------------------------------------------
# cattho-mark.svg: solo la marca (viewBox 64)
# --------------------------------------------------------------------------
mark_svg = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">'
    '<defs>' + mark_defs("ct-") + '</defs>'
    + mark_body("ct-") +
    '</svg>\n'
)

icon_path = os.path.join(OUT, "cattho-icon.svg")
mark_path = os.path.join(OUT, "cattho-mark.svg")
with open(icon_path, "w", encoding="utf-8", newline="\n") as f:
    f.write(icon_svg)
with open(mark_path, "w", encoding="utf-8", newline="\n") as f:
    f.write(mark_svg)
print("cattho-icon.svg", len(icon_svg), "bytes | cattho-mark.svg", len(mark_svg), "bytes", file=sys.stderr)
