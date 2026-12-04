#!/usr/bin/env python3
"""SuperRemote's icons, drawn once here and written to every place the apps read them from.

The mark: a monitor with a pointer on its screen and the orange arrow of the Super apps, on
their blue gradient. Run from the repository root:  python3 res/branding/generate.py
Needs Google Chrome (renders the SVGs), sips and iconutil (macOS).
"""
import os, struct, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
HERE = os.path.join(ROOT, "res", "branding")
CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"

GRADIENT = ('<linearGradient id="bg" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="1024" y2="1024">'
            '<stop offset="0" stop-color="#3B8CFE"/><stop offset="0.55" stop-color="#1A55C6"/>'
            '<stop offset="1" stop-color="#0A2F8A"/></linearGradient>')
SHADOW = ('<filter id="sh" x="-20%" y="-20%" width="140%" height="140%"><feDropShadow dx="0" dy="10" '
          'stdDeviation="14" flood-color="#06205E" flood-opacity="0.35"/></filter>')


def mark(shadow=True):
    f = ' filter="url(#sh)"' if shadow else ""
    return f'''<g transform="translate(0 -62)">
<g{f} fill="#fff">
<rect x="176" y="212" width="672" height="456" rx="52"/>
<path d="M452 668 L 572 668 L 590 752 L 434 752 Z"/>
<rect x="356" y="736" width="312" height="48" rx="24"/>
</g>
<rect x="220" y="256" width="584" height="368" rx="22" fill="#1A55C6"/>
<path fill="#fff" stroke="#fff" stroke-width="18" stroke-linejoin="round" d="M436 316 L 436 548 L 494 494 L 536 584 L 578 564 L 536 476 L 616 476 Z"/>
</g>
<g{f}>
<path d="M200 872 C 380 802 560 792 720 808" fill="none" stroke="#FD7E14" stroke-width="60" stroke-linecap="round"/>
<path fill="#FD7E14" stroke="#FD7E14" stroke-width="24" stroke-linejoin="round" d="M708 730 L 846 818 L 696 888 Z"/>
</g>'''


def mono(color):
    """The monitor and pointer alone, in one colour: tray and notification icons."""
    return f'''<g fill="{color}" fill-rule="evenodd">
<path d="M148 120 h728 a72 72 0 0 1 72 72 v440 a72 72 0 0 1 -72 72 h-728 a72 72 0 0 1 -72 -72 v-440 a72 72 0 0 1 72 -72 Z M176 208 v408 h672 v-408 Z"/>
<path d="M432 704 h160 l24 120 h-208 Z"/>
<rect x="296" y="808" width="432" height="88" rx="44"/>
<path d="M404 268 L 404 548 L 474 484 L 524 592 L 580 566 L 530 462 L 626 462 Z"/>
</g>'''


def svg(body, defs=""):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">'
            f'<defs>{defs}</defs>\n{body}\n</svg>\n')


def variants():
    full = svg(f'<rect width="1024" height="1024" fill="url(#bg)"/>\n{mark()}', GRADIENT + SHADOW)
    clip = lambda shape: f'<clipPath id="c">{shape}</clipPath>'
    rounded = lambda shadow: svg(
        f'<g clip-path="url(#c)"><rect width="1024" height="1024" fill="url(#bg)"/>\n{mark(shadow)}</g>',
        GRADIENT + (SHADOW if shadow else "") + clip('<rect width="1024" height="1024" rx="228"/>'))
    return {
        # Full square: iOS and the stores round it themselves.
        "app_icon": full,
        # Rounded square: Windows, Linux and inside the app.
        "app_icon_rounded": rounded(True),
        # The same without the shadow filter, for SVG readers that have none (the app's own).
        "app_icon_rounded_flat": rounded(False),
        # macOS: the rounded square on Apple's grid, with its margin.
        "app_icon_mac": svg(
            f'<g transform="translate(100 100) scale(0.8046875)"><g clip-path="url(#c)">'
            f'<rect width="1024" height="1024" fill="url(#bg)"/>\n{mark()}</g></g>',
            GRADIENT + SHADOW + clip('<rect width="1024" height="1024" rx="228"/>')),
        "app_icon_round": svg(
            f'<g clip-path="url(#c)"><rect width="1024" height="1024" fill="url(#bg)"/>\n'
            f'<g transform="translate(512 512) scale(0.86) translate(-512 -512)">{mark()}</g></g>',
            GRADIENT + SHADOW + clip('<circle cx="512" cy="512" r="512"/>')),
        # Android adaptive icon: the mark inside the safe zone, the gradient behind it.
        "app_icon_foreground": svg(
            f'<g transform="translate(512 512) scale(0.6) translate(-512 -512)">{mark()}</g>', SHADOW),
        "app_icon_background": svg('<rect width="1024" height="1024" fill="url(#bg)"/>', GRADIENT),
        "mark_white": svg(mono("#fff")),
        "mark_black": svg(mono("#000")),
    }


def render(svg_path, png_path, size=1024):
    with tempfile.TemporaryDirectory() as tmp:
        html = os.path.join(tmp, "p.html")
        with open(html, "w") as f:
            f.write(f'<html><body style="margin:0;background:transparent">'
                    f'<img src="file://{svg_path}" width="{size}" height="{size}" style="display:block"></body></html>')
        subprocess.run([CHROME, "--headless=new", "--disable-gpu", "--hide-scrollbars",
                        "--default-background-color=00000000", f"--window-size={size},{size}",
                        "--force-device-scale-factor=1", f"--user-data-dir={tmp}/profile",
                        f"--screenshot={png_path}", f"file://{html}"],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def resize(src, dst, size):
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    subprocess.run(["sips", "-z", str(size), str(size), src, "--out", dst],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def ico(src, dst, sizes):
    """An .ico whose entries are PNGs (read by Windows Vista and later)."""
    blobs = []
    with tempfile.TemporaryDirectory() as tmp:
        for s in sizes:
            p = os.path.join(tmp, f"{s}.png")
            resize(src, p, s)
            blobs.append(open(p, "rb").read())
    out = struct.pack("<HHH", 0, 1, len(sizes))
    offset = 6 + 16 * len(sizes)
    for s, b in zip(sizes, blobs):
        out += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(b), offset)
        offset += len(b)
    with open(dst, "wb") as f:
        f.write(out + b"".join(blobs))


def icns(src, dst):
    with tempfile.TemporaryDirectory() as tmp:
        iconset = os.path.join(tmp, "AppIcon.iconset")
        os.makedirs(iconset)
        for s in (16, 32, 128, 256, 512):
            resize(src, os.path.join(iconset, f"icon_{s}x{s}.png"), s)
            resize(src, os.path.join(iconset, f"icon_{s}x{s}@2x.png"), s * 2)
        subprocess.run(["iconutil", "-c", "icns", iconset, "-o", dst], check=True)


def main():
    png = {}
    for name, text in variants().items():
        path = os.path.join(HERE, name + ".svg")
        with open(path, "w") as f:
            f.write(text)
        png[name] = os.path.join(HERE, name + ".png")
        render(path, png[name])
    r = lambda *p: os.path.join(ROOT, *p)

    # Desktop core (res/).
    for name, size in (("32x32.png", 32), ("64x64.png", 64), ("128x128.png", 128),
                       ("128x128@2x.png", 256), ("icon.png", 1024)):
        resize(png["app_icon_rounded"], r("res", name), size)
    resize(png["app_icon_mac"], r("res", "mac-icon.png"), 1024)
    resize(png["mark_white"], r("res", "mac-tray-dark-x2.png"), 60)
    resize(png["mark_black"], r("res", "mac-tray-light-x2.png"), 48)
    ico(png["app_icon_rounded"], r("res", "icon.ico"), [16, 32, 48, 64, 128, 256])
    ico(png["app_icon_rounded"], r("res", "tray-icon.ico"), [32])
    for name in ("logo.svg", "scalable.svg"):
        with open(r("res", name), "w") as f:
            f.write(variants()["app_icon_rounded"])

    # Flutter app.
    with open(r("flutter", "assets", "icon.svg"), "w") as f:
        f.write(variants()["app_icon_rounded_flat"])
    icns(png["app_icon_mac"], r("flutter", "macos", "Runner", "AppIcon.icns"))
    ico(png["app_icon_rounded"], r("flutter", "windows", "runner", "resources", "app_icon.ico"),
        [16, 32, 48, 64, 128, 256])
    ios = r("flutter", "ios", "Runner", "Assets.xcassets", "AppIcon.appiconset")
    for f in os.listdir(ios):
        if f.endswith(".png"):
            base, scale = f[len("Icon-App-"):-len(".png")].split("@")
            resize(png["app_icon"], os.path.join(ios, f), round(float(base.split("x")[0]) * int(scale[0])))
    res = r("flutter", "android", "app", "src", "main", "res")
    for density, k in (("mdpi", 1), ("hdpi", 1.5), ("xhdpi", 2), ("xxhdpi", 3), ("xxxhdpi", 4)):
        d = os.path.join(res, f"mipmap-{density}")
        resize(png["app_icon_rounded"], os.path.join(d, "ic_launcher.png"), round(48 * k))
        resize(png["app_icon_round"], os.path.join(d, "ic_launcher_round.png"), round(48 * k))
        resize(png["app_icon_foreground"], os.path.join(d, "ic_launcher_foreground.png"), round(108 * k))
        resize(png["app_icon_background"], os.path.join(d, "ic_launcher_background.png"), round(108 * k))
        resize(png["mark_white"], os.path.join(d, "ic_stat_logo.png"), round(24 * k))
    # Only the master SVGs and the 1024 px full icon are kept beside this script.
    for name, path in png.items():
        if name != "app_icon":
            os.remove(path)


if __name__ == "__main__":
    sys.exit(main())
