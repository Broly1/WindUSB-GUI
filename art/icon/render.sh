#!/bin/bash
# Regenerates every app icon from art/icon/make_svg.py.
# Needs python3, rsvg-convert (librsvg) and ImageMagick 7 (magick).
# Run from anywhere; review the result with `git diff --stat`, then rebuild.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
RES="$ROOT/android/app/src/main/res"
APPDIR="$ROOT/WindUSB.AppDir"

python3 "$HERE/make_svg.py" "$HERE/icon.svg"          # transparent: Linux
python3 "$HERE/make_svg.py" "$HERE/icon-bg.svg" --bg  # dark background: Android

# Android adaptive icon foreground. The canvas is 108dp and launchers show the
# middle 72dp (circle, squircle, ...): the art is drawn at 82/108 of the canvas,
# so the 696px frame of the 1024px SVG fits the visible part with a margin.
# The fill colour must match ic_launcher_background in res/values/colors.xml.
for d in mdpi:108 hdpi:162 xhdpi:216 xxhdpi:324 xxxhdpi:432; do
    name=${d%%:*}; size=${d##*:}; art=$(( size * 82 / 108 ))
    rsvg-convert -w "$art" -h "$art" "$HERE/icon-bg.svg" \
        | magick - -background '#111820' -gravity center -extent "${size}x${size}" \
            -strip -define png:compression-level=9 "$RES/mipmap-$name/ic_launcher_foreground.png"
done

# Linux: 256px, transparent, cropped to the frame plus its glow.
rsvg-convert -w 1024 -h 1024 "$HERE/icon.svg" \
    | magick - -crop 744x744+140+140 +repage -filter Lanczos -resize 256x256 -strip \
        "PNG32:$APPDIR/io.github.windusb.png"
cp "$APPDIR/io.github.windusb.png" "$APPDIR/usr/share/icons/hicolor/256x256/apps/io.github.windusb.png"
cp "$APPDIR/io.github.windusb.png" "$APPDIR/.DirIcon"
echo "Icons written. Android's monochrome (themed) icon is the vector drawable/ic_launcher_monochrome.xml."
