#!/usr/bin/env python3
"""Fonts and icons of the 7" styles as outlines (src/styles/*.dat): src/theme.rs draws them to
bitmaps in PSRAM, in the sizes the style in use asks for, so one weight of a font costs about 7 KB of
firmware whatever the sizes.

usage: genstyle.py <node_modules> [sheet.png]
  <node_modules>: a directory where these npm packages are installed (their licences: src/styles/README.md):
    @fontsource-variable/{plus-jakarta-sans,manrope,lexend,nunito,inter,space-grotesk}
    @fontsource/{be-vietnam-pro,ibm-plex-sans}
    @iconify-json/{solar,lucide,ph,material-symbols}
  needs: pip install brotli fonttools picosvg skia-pathops (sheet: pillow resvg_py)
  sheet.png: all icons on one picture, to look at them

A pack: u32 size of the data, then the data, raw deflate. In it: u16 contours, u16 glyphs, u16 ascent,
u16 descent (1/1024 of the font size, like all lengths); for every contour its number of points; for
every contour a bit per point, set = on the curve (quadratic curves as in TrueType); all x steps from
point to point, then all y steps (y down, the first point of a contour is its origin); for every glyph
u16 code point, i16 advance, u8 contours, u8 contours of the faded layer, and for each of them its
number and where its first point is. Numbers without a type: 7 bits a byte, low ones first, signed ones
as 2n or -2n-1.
"""
import json
import os
import re
import struct
import sys
import zlib

import pathops
from fontTools.cu2qu import curve_to_quadratic
from fontTools.pens.pointPen import SegmentToPointPen
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer
from picosvg.svg import SVG

from genfont import CHARS, DIGITS

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "src", "styles")
DIGITS = sorted(set(DIGITS) | {"/"})
CHARS = sorted(set(CHARS) | {"·"})
EM = 1024

# family: package, weights with all characters, weights with the figures only
FONTS = {
    "jakarta": ("plus-jakarta-sans", (500, 600, 700), ()),
    "manrope": ("manrope", (400, 500, 600, 700), (200,)),
    "plex": ("ibm-plex-sans", (400,), (300,)),
    "bevietnam": ("be-vietnam-pro", (400, 500, 600), (300,)),
    "lexend": ("lexend", (400, 500), (300, 600)),
    "nunito": ("nunito", (600, 800), (700,)),
    "grotesk": ("space-grotesk", (400, 500), (300,)),
    "inter": ("inter", (300, 500, 600), (200,)),
}
STATIC = ("be-vietnam-pro", "ibm-plex-sans")

# ---------------------------------------------------------------- icons
# code point (as in src/icons.rs, 0xf0xx = only here, src/cards.rs) -> name in the set, or an own drawing
# in its manner (24 x 24)

# solid, one layer
ROLL = '<path d="M12.7 2.3 21 7.1a2 2 0 0 1 1 1.7V20.5a1.5 1.5 0 0 1-1.5 1.5h-1.3V12.3a1.3 1.3 0 0 0-1.3-1.3H6.1a1.3 1.3 0 0 0-1.3 1.3V22H3.5A1.5 1.5 0 0 1 2 20.5V8.8a2 2 0 0 1 1-1.7l8.3-4.8a1.4 1.4 0 0 1 1.4 0Z"/><rect x="6.5" y="12.7" width="11" height="1.9"/><rect x="6.5" y="16" width="11" height="1.9" rx=".9"/>'
BLADE = '<path d="M11.2 10.1C8.6 8.9 7.4 6.9 7.7 4.9 8 3 9.6 2 11.6 2c2.6 0 4.6 1.8 4.6 4.1 0 1.9-1.2 3.2-2.6 4.3a2.6 2.6 0 0 0-2.4-.3Z" transform="rotate(%d 12 12)"/>'
FAN = "".join(BLADE % a for a in (0, 90, 180, 270)) + '<circle cx="12" cy="12" r="1.5"/>'
OVEN = '<path fill-rule="evenodd" d="M6 2h12a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4Zm1.2 2.7a1.4 1.4 0 1 0 0 2.8 1.4 1.4 0 0 0 0-2.8Zm4.8 0a1.4 1.4 0 1 0 0 2.8 1.4 1.4 0 0 0 0-2.8Zm4.8 0a1.4 1.4 0 1 0 0 2.8 1.4 1.4 0 0 0 0-2.8ZM7.2 10a1.7 1.7 0 0 0-1.7 1.7v5.1a1.7 1.7 0 0 0 1.7 1.7h9.6a1.7 1.7 0 0 0 1.7-1.7v-5.1a1.7 1.7 0 0 0-1.7-1.7H7.2Z"/>'
DOOR = '<path fill-rule="evenodd" d="M7.8 2h8.4A2.8 2.8 0 0 1 19 4.8v14.9h1.8a1.15 1.15 0 0 1 0 2.3H3.2a1.15 1.15 0 0 1 0-2.3H5V4.8A2.8 2.8 0 0 1 7.8 2Zm7.4 8.6a1.4 1.4 0 1 0 0 2.8 1.4 1.4 0 0 0 0-2.8Z"/>'
DOOR_OPEN = '<path fill-rule="evenodd" d="M12.6 2.1 6.4 3.7A2 2 0 0 0 5 5.6v14.1H3.2a1.15 1.15 0 0 0 0 2.3h2.3l7 .2a1.6 1.6 0 0 0 1.6-1.6V3.3a1.2 1.2 0 0 0-1.5-1.2Zm-1.6 8.5a1.3 1.3 0 1 0 0 2.6 1.3 1.3 0 0 0 0-2.6Z"/><path d="M15.6 4.4h1a2.4 2.4 0 0 1 2.4 2.4v12.9h1.8a1.15 1.15 0 0 1 0 2.3h-5.2v-2.3h1.1V7a.4.4 0 0 0-.4-.4h-.7V4.4Z"/>'
POWER = '<g fill="none" stroke="#fff" stroke-width="2.8" stroke-linecap="round"><path d="M12 3.2v8.6"/><path d="M7.2 5.9a8.1 8.1 0 1 0 9.6 0"/></g>'
WINDOW = '<path d="M6.3 2h4.9v7.7H3.5V4.8A2.8 2.8 0 0 1 6.3 2ZM12.8 2h4.9a2.8 2.8 0 0 1 2.8 2.8v4.9h-7.7V2ZM3.5 11.3h7.7V18H3.5v-6.7ZM12.8 11.3h7.7V18h-7.7v-6.7Z"/><rect x="2" y="19.6" width="20" height="2.4" rx="1.2"/>'
UP = '<path d="M10.3 7.3a2.2 2.2 0 0 1 3.4 0l5.2 6.3c.9 1.1.1 2.7-1.3 2.7H6.4c-1.4 0-2.2-1.6-1.3-2.7l5.2-6.3Z"/>'
STOP = '<rect x="6" y="6" width="12" height="12" rx="2.6"/>'
DOWN = '<path d="M10.3 16.7a2.2 2.2 0 0 0 3.4 0l5.2-6.3c.9-1.1.1-2.7-1.3-2.7H6.4c-1.4 0-2.2 1.6-1.3 2.7l5.2 6.3Z"/>'

SOLAR = {
    0xE0C0: "battery-full", 0xE0C4: "battery-low", 0xE5E8: "bell-bing", 0xE154: "graph-up",
    0xE61C: DOOR, 0xE7E6: DOOR_OPEN, 0xE210: "waterdrop", 0xE566: "waterdrop",
    0xE9F2: FAN, 0xE242: "fire", 0xE79E: "test-tube-minimalistic", 0xECD6: ROLL,
    0xE628: "speedometer-middle", 0xE638: "lamp", 0xE2DA: "leaf", 0xE2DC: "lightbulb",
    0xE2DE: "bolt", 0xE2FE: "lock-keyhole", 0xE300: "lock-keyhole-unlocked", 0xED8C: OVEN,
    0xE3A8: "user", 0xE730: "running", 0xE946: "socket", 0xE3DA: POWER,
    0xE776: "bath", 0xE5AA: "condicioner", 0xE44A: "speaker", 0xE472: "sun-2",
    0xE754: "tv", 0xE5C6: "temperature", 0xE5C8: "temperature", 0xE5CA: "temperature",
    0xE4E0: "danger-triangle", 0xEDE8: "washing-machine",
    0xF000: WINDOW, 0xF001: "videocamera", 0xF010: UP, 0xF011: STOP, 0xF012: DOWN,
    0xF020: "sun", 0xF021: "moon", 0xF022: "cloud-sun", 0xF023: "cloudy-moon", 0xF024: "clouds", 0xF025: "fog",
    0xF026: "cloud-waterdrop", 0xF027: "cloud-rain", 0xF028: "cloud-bolt", 0xF029: "cloud-snowfall",
}

# two layers: `faint` = the faded one
faint = lambda d: f'<path opacity=".5" d="{d}"/>'
SOLAR_DUO = {
    **SOLAR,
    0xE210: "waterdrops",
    0xE61C: faint("M7.8 2h8.4A2.8 2.8 0 0 1 19 4.8v14.9H5V4.8A2.8 2.8 0 0 1 7.8 2Z") + '<path d="M3.2 19.7h17.6a1.15 1.15 0 0 1 0 2.3H3.2a1.15 1.15 0 0 1 0-2.3Z"/><circle cx="15.2" cy="12" r="1.4"/>',
    0xE7E6: faint("M15.6 4.4h1a2.4 2.4 0 0 1 2.4 2.4v12.9h1.8a1.15 1.15 0 0 1 0 2.3h-5.2Z") + '<path fill-rule="evenodd" d="M12.6 2.1 6.4 3.7A2 2 0 0 0 5 5.6v14.1H3.2a1.15 1.15 0 0 0 0 2.3h2.3l7 .2a1.6 1.6 0 0 0 1.6-1.6V3.3a1.2 1.2 0 0 0-1.5-1.2Zm-1.6 8.5a1.3 1.3 0 1 0 0 2.6 1.3 1.3 0 0 0 0-2.6Z"/>',
    0xE9F2: "".join((BLADE % a).replace("<path", '<path opacity=".5"') if a % 180 else BLADE % a for a in (0, 90, 180, 270)) + '<circle cx="12" cy="12" r="1.5"/>',
    0xECD6: '<path d="M12.7 2.3 21 7.1a2 2 0 0 1 1 1.7V20.5a1.5 1.5 0 0 1-1.5 1.5h-1.3V12.3a1.3 1.3 0 0 0-1.3-1.3H6.1a1.3 1.3 0 0 0-1.3 1.3V22H3.5A1.5 1.5 0 0 1 2 20.5V8.8a2 2 0 0 1 1-1.7l8.3-4.8a1.4 1.4 0 0 1 1.4 0Z"/>' + faint("M6.5 12.7h11v2.4h-11ZM6.5 16.3h11v2.4h-11ZM6.5 19.9h11v2.1h-11Z"),
    0xED8C: faint("M6 2h12a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4H6a4 4 0 0 1-4-4V6a4 4 0 0 1 4-4Z") + '<circle cx="7.2" cy="6.1" r="1.4"/><circle cx="12" cy="6.1" r="1.4"/><circle cx="16.8" cy="6.1" r="1.4"/><rect x="5.5" y="10" width="13" height="8.5" rx="1.7"/>',
    0xF000: faint("M6.3 2h11.4a2.8 2.8 0 0 1 2.8 2.8V18h-17V4.8A2.8 2.8 0 0 1 6.3 2Z") + '<path d="M11.2 2h1.6v7.7h7.7v1.6h-7.7V18h-1.6v-6.7H3.5V9.7h7.7Z"/><rect x="2" y="19.6" width="20" height="2.4" rx="1.2"/>',
}

LINE = lambda body: f'<g fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{body}</g>'
OVEN_LINE = LINE('<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M3 9h18M7.5 6h.01M12 6h.01M16.5 6h.01"/><rect x="7" y="12.5" width="10" height="5" rx="1"/>')
WINDOW_LINE = LINE('<rect x="4.5" y="2.5" width="15" height="16" rx="1"/><path d="M12 2.5v16M4.5 10.5h15M2.5 21.5h19"/>')
LUCIDE = {
    0xE0C0: "battery-full", 0xE0C4: "battery-low", 0xE5E8: "bell-ring", 0xE154: "chart-line",
    0xE61C: "door-closed", 0xE7E6: "door-open", 0xE210: "droplet", 0xE566: "droplet",
    0xE9F2: "fan", 0xE242: "flame", 0xE79E: "flask-conical", 0xECD6: "warehouse",
    0xE628: "gauge", 0xE638: "lamp", 0xE2DA: "leaf", 0xE2DC: "lightbulb",
    0xE2DE: "zap", 0xE2FE: "lock-keyhole", 0xE300: "lock-keyhole-open", 0xED8C: OVEN_LINE,
    0xE3A8: "user", 0xE730: "footprints", 0xE946: "plug", 0xE3DA: "power",
    0xE776: "shower-head", 0xE5AA: "snowflake", 0xE44A: "speaker", 0xE472: "sun",
    0xE754: "tv", 0xE5C6: "thermometer", 0xE5C8: "thermometer", 0xE5CA: "thermometer",
    0xE4E0: "triangle-alert", 0xEDE8: "washing-machine",
    0xF000: WINDOW_LINE, 0xF001: "video",
    0xF020: "sun", 0xF021: "moon", 0xF022: "cloud-sun", 0xF023: "cloud-moon", 0xF024: "cloudy", 0xF025: "cloud-fog",
    0xF026: "cloud-drizzle", 0xF027: "cloud-rain", 0xF028: "cloud-lightning", 0xF029: "cloud-snow",
}
# thin lines, the round forms of the drawings the styles were chosen by
THIN = {
    **LUCIDE,
    0xECD6: LINE('<path d="M2.7 21V9.2a1.4 1.4 0 0 1 .7-1.2L12 3l8.6 5a1.4 1.4 0 0 1 .7 1.2V21"/><path d="M6.5 21v-9.8h11V21M6.5 14.5h11"/>'),
    0xE946: LINE('<path d="M8.5 2.5v5M15.5 2.5v5M12 17.5v4"/><path d="M5.5 7.5h13V11a6.5 6.5 0 0 1-13 0V7.5Z"/>'),
    0xE5C6: LINE('<path d="M8.5 13.6V5a3.5 3.5 0 0 1 7 0v8.6a5 5 0 1 1-7 0Z"/><path d="M12 9v6.5"/><circle cx="12" cy="17.4" r="1.6"/>'),
    0xF024: LINE('<path d="M12 4C6 4 6 8 6 10C4.33333 10 1 11 1 15C1 19 4.33333 20 6 20H18C19.6667 20 23 19 23 15C23 11 19.6667 10 18 10C18 8 18 4 12 4Z"/>'),
}
THIN[0xE5C8] = THIN[0xE5CA] = THIN[0xE5C6]
THIN[0xE210] = THIN[0xE566] = LINE('<path d="M20 14C20 9.58172 12 2 12 2C12 2 4 9.58172 4 14C4 18.4183 7.58172 22 12 22C16.4183 22 20 18.4183 20 14Z"/>')

# 256 x 256
DUO = lambda shape, line: f'<g opacity=".2">{shape}</g><g fill="none" stroke="#fff" stroke-width="16" stroke-linecap="round" stroke-linejoin="round">{line}</g>'
PH = {
    0xE0C0: "battery-full", 0xE0C4: "battery-low", 0xE5E8: "bell-ringing", 0xE154: "chart-line",
    0xE61C: "door", 0xE7E6: "door-open", 0xE210: "drop", 0xE566: "drop-half",
    0xE9F2: "fan", 0xE242: "fire", 0xE79E: "flask",
    0xECD6: DUO('<path d="M72 128h112v40H72z"/>', '<path d="M24 216h208M40 216V100l88-52 88 52v116M72 216v-88h112v88M72 168h112"/>'),
    0xE628: "gauge", 0xE638: "lamp", 0xE2DA: "leaf", 0xE2DC: "lightbulb",
    0xE2DE: "lightning", 0xE2FE: "lock-key", 0xE300: "lock-key-open", 0xED8C: "oven",
    0xE3A8: "person", 0xE730: "person-simple-run", 0xE946: "plug", 0xE3DA: "power",
    0xE776: "shower", 0xE5AA: "snowflake", 0xE44A: "speaker-high", 0xE472: "sun",
    0xE754: "television-simple", 0xE5C6: "thermometer-simple", 0xE5C8: "thermometer-cold", 0xE5CA: "thermometer-hot",
    0xE4E0: "warning", 0xEDE8: "washing-machine",
    0xF000: DUO('<rect x="48" y="32" width="160" height="160" rx="8"/>', '<rect x="48" y="32" width="160" height="160" rx="8"/><path d="M128 32v160M48 112h160M28 224h200"/>'),
    0xF001: "video-camera",
    0xF010: DUO('<path d="M128 72 212 176H44Z"/>', '<path d="M128 72 212 176H44Z"/>'),
    0xF011: DUO('<rect x="64" y="64" width="128" height="128" rx="8"/>', '<rect x="64" y="64" width="128" height="128" rx="8"/>'),
    0xF012: DUO('<path d="M128 184 44 80H212Z"/>', '<path d="M128 184 44 80H212Z"/>'),
    0xF020: "sun", 0xF021: "moon", 0xF022: "cloud-sun", 0xF023: "cloud-moon", 0xF024: "cloud", 0xF025: "cloud-fog",
    0xF026: "cloud-rain", 0xF027: "cloud-rain", 0xF028: "cloud-lightning", 0xF029: "cloud-snow",
}

THERMO = '<path fill-rule="evenodd" d="M12 1.500A3.500 3.500 0 0 1 15.500 5v8.300a5.600 5.600 0 1 1-7 0V5A3.500 3.500 0 0 1 12 1.500Zm0 5.300a1 1 0 0 0-1 1v7.200a2.900 2.900 0 1 0 2 0V7.800a1 1 0 0 0-1-1Z"/>'
MATERIAL = {
    0xE0C0: "battery-full-rounded", 0xE0C4: "battery-1-bar-rounded", 0xE5E8: "notifications-active-rounded", 0xE154: "monitoring-rounded",
    0xE61C: "door-front-rounded", 0xE7E6: "door-open-rounded", 0xE210: "water-drop-rounded", 0xE566: "humidity-percentage-rounded",
    0xE9F2: "mode-fan-rounded", 0xE242: "local-fire-department-rounded", 0xE79E: "science-rounded", 0xECD6: ROLL,
    0xE628: "speed-rounded", 0xE638: "floor-lamp-rounded", 0xE2DA: "eco-rounded", 0xE2DC: "lightbulb-rounded",
    0xE2DE: "bolt-rounded", 0xE2FE: "lock-rounded", 0xE300: "lock-open-rounded", 0xED8C: "oven-gen-rounded",
    0xE3A8: "person-rounded", 0xE730: "directions-run-rounded",
    0xE946: '<path d="M7.2 2.2a1.1 1.1 0 0 1 1.1 1.1V7h7.4V3.300a1.100 1.100 0 0 1 2.200 0V7h.3a1.300 1.300 0 0 1 1.300 1.300V13.500L14.500 18.500V20.800a1.200 1.200 0 0 1-1.200 1.200H10.700a1.200 1.200 0 0 1-1.200-1.200V18.500L4.500 13.500V8.300A1.300 1.300 0 0 1 5.800 7h.3V3.300A1.100 1.100 0 0 1 7.200 2.200Z"/>',
    0xE3DA: "power-settings-new-rounded",
    0xE776: "shower-rounded", 0xE5AA: "ac-unit-rounded", 0xE44A: "speaker-rounded", 0xE472: "light-mode-rounded",
    0xE754: "tv-rounded", 0xE5C6: THERMO, 0xE5C8: THERMO, 0xE5CA: THERMO,
    0xE4E0: "warning-rounded", 0xEDE8: "local-laundry-service-rounded",
    0xF000: WINDOW, 0xF001: "videocam-rounded",
    0xF010: '<path d="M12 7.500 18.200 16.800H5.800Z"/>', 0xF011: '<rect x="7" y="7" width="10" height="10"/>', 0xF012: '<path d="M12 16.500 5.800 7.200H18.200Z"/>',
    0xF020: "sunny-rounded", 0xF021: "bedtime-rounded", 0xF022: "partly-cloudy-day-rounded", 0xF023: "partly-cloudy-night-rounded",
    0xF024: "cloud", 0xF025: "foggy-rounded", 0xF026: "rainy-rounded", 0xF027: "rainy-rounded",
    0xF028: "thunderstorm-rounded", 0xF029: "weather-snowy-rounded",
}

# pack: icon set, suffix of its names, width of its lines (in a 24 x 24 icon), icons
ICONS = {
    "solar": ("solar", "-bold", None, SOLAR),
    "solarduo": ("solar", "-bold-duotone", None, SOLAR_DUO),
    "lucide": ("lucide", "", 1.7, LUCIDE),
    "thin": ("lucide", "", 1.25, THIN),
    "phosphor": ("ph", "-duotone", None, PH),
    "material": ("material-symbols", "", None, MATERIAL),
}


# ---------------------------------------------------------------- packing


def num(v):
    out = b""
    while v > 127:
        out += bytes([v & 127 | 128])
        v >>= 7
    return out + bytes([v])


def signed(v):
    return num(2 * v if v >= 0 else -2 * v - 1)


class Pack:
    """`add` takes contours as lists of (x, y, on the curve) in units of the font size, y down."""

    def __init__(self, ascent, descent):
        self.metrics, self.pool, self.glyphs = (round(ascent * EM), round(descent * EM)), {}, []

    def part(self, c):
        x0, y0 = c[0][0] * EM, c[0][1] * EM
        # the same contour elsewhere (a letter under another accent) is stored once
        key = tuple((round(x * EM - x0), round(y * EM - y0), on) for x, y, on in c)
        return self.pool.setdefault(key, len(self.pool)), round(x0), round(y0)

    def add(self, cp, adv, main, faded=()):
        self.glyphs.append((cp, round(adv * EM), [self.part(c) for c in main], [self.part(c) for c in faded]))

    def save(self, name):
        count = flags = xs = ys = tail = b""
        for c in self.pool:
            count += num(len(c))
            bits = [on for _, _, on in c] + [0] * (-len(c) % 8)
            flags += bytes(sum(1 << k for k in range(8) if bits[i + k]) for i in range(0, len(bits), 8))
            for (px, py, _), (x, y, _) in zip(c, c[1:]):
                xs += signed(x - px)
                ys += signed(y - py)
        for cp, adv, main, faded in sorted(self.glyphs):
            tail += struct.pack("<HhBB", cp, adv, len(main), len(faded))
            tail += b"".join(num(i) + signed(x) + signed(y) for i, x, y in main + faded)
        raw = struct.pack("<HHHH", len(self.pool), len(self.glyphs), *self.metrics) + count + flags + xs + ys + tail
        z = zlib.compressobj(9, zlib.DEFLATED, -15)
        data = struct.pack("<I", len(raw)) + z.compress(raw) + z.flush()
        with open(os.path.join(OUT, name + ".dat"), "wb") as f:
            f.write(data)
        print(f"{name}: {len(self.glyphs)} glyphs, {len(raw)} bytes, packed {len(data)}")
        return len(data)


class Points:
    """Pen that keeps the points of the contours."""

    def __init__(self):
        self.contours = []

    def beginPath(self, *_, **__):
        self.contours.append([])

    def endPath(self):
        pass

    def addPoint(self, pt, segmentType=None, *_, **__):
        self.contours[-1].append((*pt, segmentType is not None))


def font(nm, name, pkg, weight, chars):
    faces = []
    for part in ("latin", "vietnamese"):
        if pkg in STATIC:
            f = TTFont(f"{nm}/@fontsource/{pkg}/files/{pkg}-{part}-{weight}-normal.woff2")
        else:
            f = TTFont(f"{nm}/@fontsource-variable/{pkg}/files/{pkg}-{part}-wght-normal.woff2")
            f = instancer.instantiateVariableFont(f, {"wght": weight})
        faces.append((f, f.getBestCmap(), f.getGlyphSet(), f["head"].unitsPerEm))
    hhea, upem = faces[0][0]["hhea"], faces[0][3]
    p = Pack(hhea.ascent / upem, -hhea.descent / upem)
    for ch in chars:
        face = next((f for f in faces if ord(ch) in f[1]), None)
        if face is None:
            sys.exit(f"{name}: no {ch!r}")
        _, cmap, glyphs, upem = face
        g = glyphs[cmap[ord(ch)]]
        rec, pts = DecomposingRecordingPen(glyphs), Points()
        g.draw(rec)
        rec.replay(SegmentToPointPen(pts))
        # "21,7°C": the sign hangs over the letter, closer than its own width asks for
        adv = g.width / upem - (0.07 if ch == "°" else 0)
        p.add(ord(ch), adv, [[(x / upem, -y / upem, on) for x, y, on in c] for c in pts.contours if len(c) > 1])
    return p.save(name)


def outline(paths, box):
    """Contours of the union of SVG paths, curves as quadratic ones."""
    if not paths:
        return []
    p = pathops.Path(fillType=pathops.FillType.WINDING)
    for path in paths:
        path.draw(p.getPen(glyphSet=None))
    p.simplify(fix_winding=True)
    out = []
    for verb, pts in p.segments:
        if pts and pts[-1] is None:
            # a closed curve without a point on it
            out.append([(x / box, y / box, False) for x, y in pts[:-1]])
            continue
        pts = [(x / box, y / box) for x, y in pts]
        if verb == "moveTo":
            out.append([(*pts[0], True)])
        elif verb == "lineTo":
            out[-1].append((*pts[0], True))
        elif verb == "qCurveTo":
            out[-1] += [(*q, False) for q in pts[:-1]] + [(*pts[-1], True)]
        elif verb == "curveTo":
            quad = curve_to_quadratic([out[-1][-1][:2], *pts], 0.8 / EM)
            out[-1] += [(*q, False) for q in quad[1:-1]] + [(*quad[-1], True)]
    # closed by itself: the end point need not be the first one again
    for c in out:
        if len(c) > 2 and max(abs(c[0][0] - c[-1][0]), abs(c[0][1] - c[-1][1])) < 0.4 / EM and c[-1][2]:
            c.pop()
    return [c for c in out if len(c) > 2]


def icon_svg(sets, spec, v):
    family, suffix, width, _ = spec
    if v.startswith("<"):
        box, body = 256 if 'width="16"' in v else 24, v
    else:
        sets.setdefault(family, None)
        data = sets[family]
        n = v + suffix
        n = data["aliases"][n]["parent"] if n in data.get("aliases", {}) else n
        body = data["icons"][n]["body"]
        box = data["icons"][n].get("width", data.get("width", 24))
    if width:
        body = re.sub(r'stroke-width="[\d.]+"', f'stroke-width="{width}"', body)
    return box, body.replace("currentColor", "#fff").replace("#fff", "#000")


def picosvg_paths(box, body):
    svg = f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {box} {box}">{body}</svg>'
    main, faded = [], []
    for shape in SVG.fromstring(svg).topicosvg().shapes():
        p = pathops.Path()
        pen = p.getPen(glyphSet=None)
        at = (0, 0)
        for cmd, a in shape.as_cmd_seq().absolute().explicit_lines().expand_shorthand().arcs_to_cubics():
            if cmd == "M":
                pen.moveTo(a)
            elif cmd == "L":
                pen.lineTo(a)
            elif cmd == "C":
                pen.curveTo(a[:2], a[2:4], a[4:])
            elif cmd == "Q":
                pen.qCurveTo(a[:2], a[2:])
            elif cmd == "Z":
                pen.closePath()
            else:
                sys.exit(f"path command {cmd}")
        (faded if shape.opacity < 1 else main).append(p)
    return main, faded


# what can be on, in the thin set: also as filled forms (theme.rs `filled`), 0x2000 below the drawing
FILLED = (0xE946, 0xE2DC, 0xE638, 0xE9F2, 0xE242, 0xE44A, 0xE754, 0xEDE8, 0xE776, 0xE3DA)


def filled(body):
    """The drawing with its closed shapes filled: the circles and paths that end where they start."""
    shapes = re.sub(r'fill="none"', 'fill="#000"', body)
    return body, f"<g>{shapes}</g>"


def icons(nm, name):
    spec = ICONS[name]
    sets = {spec[0]: json.load(open(f"{nm}/@iconify-json/{spec[0]}/icons.json"))}
    p = Pack(0, 1)  # the top of the line is the top of the icon
    for cp, v in sorted(spec[3].items()):
        box, body = icon_svg(sets, spec, v)
        main, faded = picosvg_paths(box, body)
        p.add(cp, 1, outline(main, box), outline(faded, box))
        if name == "thin" and cp in FILLED:
            main = [q for b in filled(body) for q in picosvg_paths(box, b)[0]]
            p.add(cp - 0x2000, 1, outline(main, box))
    return p.save(name)


def sheet(nm, path):
    import io

    import resvg_py
    from PIL import Image

    px, cols = 48, max(len(s[3]) for s in ICONS.values())
    out = Image.new("L", (cols * (px + 8), len(ICONS) * (px + 8)), 30)
    for row, spec in enumerate(ICONS.values()):
        sets = {spec[0]: json.load(open(f"{nm}/@iconify-json/{spec[0]}/icons.json"))}
        for k, (cp, v) in enumerate(sorted(spec[3].items())):
            box, body = icon_svg(sets, spec, v)
            svg = f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {box} {box}">{body}</svg>'
            mask = Image.open(io.BytesIO(bytes(resvg_py.svg_to_bytes(svg_string=svg, width=px, height=px)))).convert("RGBA").getchannel("A")
            out.paste(255, (k * (px + 8) + 4, row * (px + 8) + 4), mask)
    out.save(path)


if __name__ == "__main__":
    nm = sys.argv[1]
    total = 0
    for fam, (pkg, full, figures) in FONTS.items():
        for w in full:
            total += font(nm, f"{fam}{w}", pkg, w, CHARS)
        for w in figures:
            total += font(nm, f"{fam}{w}", pkg, w, DIGITS)
    for n in ICONS:
        total += icons(nm, n)
    print("total", total)
    if len(sys.argv) > 2:
        sheet(nm, sys.argv[2])
