#!/usr/bin/env python3
"""WindUSB icon: a rainy window with a glowing USB symbol (no lightning).
Writes an SVG; render.sh turns it into the app icons.
usage: make_svg.py <out.svg> [--bg]   (--bg: dark full-bleed background, for Android)"""
import random
import sys

out = sys.argv[1]
bg = "--bg" in sys.argv
rnd = random.Random(7)

# Glass area (inside the sash), in a 1024 canvas.
GX0, GY0, GX1, GY1 = 268, 258, 756, 766

drops = []
for _ in range(85):
    x = rnd.uniform(GX0 + 8, GX1 - 8)
    y = rnd.uniform(GY0 + 8, GY1 - 8)
    r = rnd.choice([2.2, 2.8, 3.4, 4.2, 5.5, 7])
    drops.append(
        f'<g opacity="{rnd.uniform(0.6, 1.0):.2f}">'
        f'<ellipse cx="{x:.1f}" cy="{y:.1f}" rx="{r * 0.8:.1f}" ry="{r:.1f}" fill="url(#drop)"/>'
        f'<ellipse cx="{x - r * 0.25:.1f}" cy="{y - r * 0.35:.1f}" rx="{r * 0.22:.1f}" ry="{r * 0.3:.1f}" fill="#ffffff" opacity="0.85"/></g>'
    )
streaks = []
for _ in range(14):
    x = rnd.uniform(GX0 + 20, GX1 - 20)
    y = rnd.uniform(GY0 + 10, GY1 - 160)
    ln = rnd.uniform(60, 150)
    w1, w2 = rnd.uniform(-6, 6), rnd.uniform(-6, 6)
    streaks.append(
        f'<path d="M{x:.0f} {y:.0f} c {w1:.1f} {ln * 0.33:.0f} {w2:.1f} {ln * 0.66:.0f} {w1 * 0.5:.1f} {ln:.0f}" '
        f'stroke="#dce8f5" stroke-width="{rnd.uniform(1.4, 2.6):.1f}" stroke-linecap="round" fill="none" opacity="{rnd.uniform(0.18, 0.35):.2f}"/>'
    )
rain = []
for _ in range(40):
    x = rnd.uniform(GX0, GX1)
    y = rnd.uniform(GY0, GY1)
    rain.append(f'<line x1="{x:.0f}" y1="{y:.0f}" x2="{x - 10:.0f}" y2="{y + 42:.0f}" stroke="#c9d6ea" stroke-width="1.3" opacity="0.18"/>')

# USB trident (stroke paths), centred on x=512.
usb = """
  <path d="M512 352 V 648" />
  <path d="M512 300 L 482 352 H 542 Z" stroke-linejoin="round"/>
  <path d="M512 598 L 452 560 V 502" stroke-linejoin="round"/>
  <rect x="430" y="458" width="44" height="44" rx="3"/>
  <path d="M512 552 L 584 512 V 472" stroke-linejoin="round"/>
  <circle cx="584" cy="446" r="26"/>
  <circle cx="512" cy="684" r="36"/>
"""

svg = f"""<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
<defs>
  <radialGradient id="bgg" cx="50%" cy="45%" r="70%">
    <stop offset="0" stop-color="#222c3a"/><stop offset="1" stop-color="#111820"/>
  </radialGradient>
  <linearGradient id="frame" x1="0" y1="0" x2="1" y2="1">
    <stop offset="0" stop-color="#7b8aa0"/><stop offset="0.45" stop-color="#4a5569"/>
    <stop offset="1" stop-color="#5d4f85"/>
  </linearGradient>
  <linearGradient id="frameEdge" x1="0" y1="0" x2="1" y2="1">
    <stop offset="0" stop-color="#b9c7da"/><stop offset="0.5" stop-color="#6c7a90"/>
    <stop offset="1" stop-color="#9b86d6"/>
  </linearGradient>
  <linearGradient id="inner" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#1b222d"/><stop offset="1" stop-color="#2a3040"/>
  </linearGradient>
  <linearGradient id="glass" x1="0" y1="0" x2="1" y2="1">
    <stop offset="0" stop-color="#97a6b8"/><stop offset="0.4" stop-color="#5a6884"/>
    <stop offset="1" stop-color="#4b3a86"/>
  </linearGradient>
  <radialGradient id="cloud"><stop offset="0" stop-color="#1e2536" stop-opacity="0.75"/><stop offset="1" stop-color="#1e2536" stop-opacity="0"/></radialGradient>
  <radialGradient id="glowSpot"><stop offset="0" stop-color="#8fc8ff" stop-opacity="0.55"/><stop offset="0.5" stop-color="#9b7bff" stop-opacity="0.25"/><stop offset="1" stop-color="#9b7bff" stop-opacity="0"/></radialGradient>
  <radialGradient id="drop" cx="40%" cy="35%"><stop offset="0" stop-color="#ffffff" stop-opacity="0.85"/><stop offset="1" stop-color="#b8c8dc" stop-opacity="0.5"/></radialGradient>
  <linearGradient id="shine" x1="0" y1="0" x2="1" y2="0">
    <stop offset="0" stop-color="#ffffff" stop-opacity="0"/><stop offset="0.5" stop-color="#ffffff" stop-opacity="0.16"/>
    <stop offset="1" stop-color="#ffffff" stop-opacity="0"/>
  </linearGradient>
  <filter id="blurBig" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="22"/></filter>
  <filter id="blurMid" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="9"/></filter>
  <filter id="blurSm" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="3"/></filter>
  <filter id="shadow" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="14"/></filter>
  <clipPath id="glassClip"><rect x="{GX0}" y="{GY0}" width="{GX1 - GX0}" height="{GY1 - GY0}" rx="6"/></clipPath>
</defs>
{'<rect width="1024" height="1024" fill="url(#bgg)"/>' if bg else ''}
<!-- drop shadow + coloured rim glow -->
<rect x="170" y="176" width="696" height="696" rx="112" fill="#000" opacity="0.55" filter="url(#shadow)"/>
<rect x="160" y="160" width="704" height="704" rx="112" fill="none" stroke="#5aa8ff" stroke-width="10" opacity="0.35" filter="url(#blurMid)"/>
<!-- frame -->
<rect x="164" y="164" width="696" height="696" rx="108" fill="url(#frame)"/>
<rect x="166" y="166" width="692" height="692" rx="106" fill="none" stroke="url(#frameEdge)" stroke-width="4"/>
<rect x="196" y="196" width="632" height="632" rx="80" fill="url(#inner)"/>
<rect x="196" y="196" width="632" height="632" rx="80" fill="none" stroke="#0e131a" stroke-width="3" opacity="0.8"/>
<!-- sash -->
<rect x="236" y="226" width="552" height="572" rx="10" fill="#2c3444" stroke="#465269" stroke-width="3"/>
<rect x="252" y="242" width="520" height="540" rx="8" fill="#1a202b"/>
<!-- glass -->
<g clip-path="url(#glassClip)">
  <rect x="{GX0}" y="{GY0}" width="{GX1 - GX0}" height="{GY1 - GY0}" fill="url(#glass)"/>
  <ellipse cx="380" cy="420" rx="200" ry="110" fill="url(#cloud)"/>
  <ellipse cx="660" cy="330" rx="180" ry="90" fill="url(#cloud)"/>
  <ellipse cx="620" cy="700" rx="230" ry="120" fill="url(#cloud)"/>
  <ellipse cx="512" cy="500" rx="260" ry="260" fill="url(#glowSpot)"/>
  {''.join(rain)}
  <polygon points="{GX0 + 40},{GY1} {GX0 + 230},{GY0} {GX0 + 330},{GY0} {GX0 + 140},{GY1}" fill="url(#shine)"/>
  <polygon points="{GX0 + 330},{GY1} {GX0 + 500},{GY0} {GX0 + 540},{GY0} {GX0 + 370},{GY1}" fill="url(#shine)" opacity="0.7"/>
  {''.join(streaks)}
  {''.join(drops)}
  <rect x="{GX0}" y="{GY0}" width="{GX1 - GX0}" height="{GY1 - GY0}" fill="none" stroke="#000" stroke-width="10" opacity="0.35" filter="url(#blurSm)"/>
</g>
<!-- mullions -->
<rect x="504" y="{GY0}" width="16" height="{GY1 - GY0}" fill="#2a3242"/>
<rect x="{GX0}" y="504" width="{GX1 - GX0}" height="16" fill="#2a3242"/>
<rect x="504" y="{GY0}" width="3" height="{GY1 - GY0}" fill="#56637a"/>
<rect x="{GX0}" y="504" width="{GX1 - GX0}" height="3" fill="#56637a"/>
<!-- USB symbol: wide soft glow, tight glow, bright core -->
<g fill="none" stroke-linecap="round">
  <g stroke="#6aa8ff" stroke-width="40" opacity="0.55" filter="url(#blurBig)">{usb}</g>
  <g stroke="#b294ff" stroke-width="22" opacity="0.65" filter="url(#blurMid)">{usb}</g>
  <g stroke="#9fd2ff" stroke-width="13" opacity="0.9" filter="url(#blurSm)">{usb}</g>
  <g stroke="#f4f8ff" stroke-width="7">{usb}</g>
</g>
</svg>
"""
open(out, "w").write(svg)
