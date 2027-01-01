#!/usr/bin/env bash
# Makes the pictures and the film of the app for the website, and the picture of the
# README. They show the real
# app with invented pings. Needs ffmpeg, and a graphics driver as for the UI
# tests. Takes some minutes.
#
#   site/pictures/make.sh [VERSION]
#
# VERSION is the tag or commit to show, by default what is checked out. The
# additions in app.patch feed the app and move the pointer. They go into a copy,
# so that they are not part of the app. If they no longer fit, adapt them.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(git -C "$here" rev-parse --show-toplevel)
out=$root/site/static/pictures
export FFMPEG=${FFMPEG:-ffmpeg} TZ=UTC
export CARGO_TARGET_DIR=$root/target/pictures

work=$(mktemp -d "${TMPDIR:-/tmp}/lagtective-pictures.XXXXXX")
trap 'rm -rf "$work"' EXIT
export FILM_STILLS=$work/stills
mkdir -p "$work/app" "$FILM_STILLS"
git -C "$root" archive "${1:-HEAD}" | tar x -C "$work/app"
(cd "$work/app" && git apply "$here/app.patch")

app() {
  (cd "$work/app" && cargo test --locked -p lagtective-gui "app::tests::$1" -- --exact)
}
picture() { # name, name of the result, crop
  "$FFMPEG" -loglevel error -y -i "$FILM_STILLS/$1.png" ${3:+-vf "crop=$3"} \
    -c:v libwebp -quality 90 -compression_level 6 "$out/$2.webp"
}
film() { # theme, name, size, pixels per point
  FILM_THEME=$1 FILM_SIZE=$3 FILM_SCALE=$4 FILM_OUT=$work/film.mkv app film
  # The end fades into the beginning, so that it can go round and round.
  "$FFMPEG" -loglevel error -y -i "$work/film.mkv" -filter_complex "
    split[a][b];
    [a]trim=0.5:15.4,setpts=PTS-STARTPTS,settb=1/30[main];
    [b]trim=0:0.5,setpts=PTS-STARTPTS,settb=1/30[start];
    [main][start]xfade=transition=fade:duration=0.4:offset=14.5,
    scale=out_color_matrix=bt709:out_range=tv,format=yuv420p" \
    -an -c:v libx264 -preset veryslow -tune animation -crf 21 -r 30 \
    -colorspace bt709 -color_primaries bt709 -color_trc bt709 \
    -movflags +faststart "$out/$2-$1.mp4"
}

readme() {
  "$FFMPEG" -loglevel error -y -i "$FILM_STILLS/moment-light.png" \
    -vf scale=1680:-1:flags=lanczos -pix_fmt rgb24 "$root/docs/screenshot.png"
}

# Without the log and the field for the host, so that the text is larger.
part=1580:1270:0:170
app stills
readme
for theme in light dark; do
  picture "start-$theme" "start-$theme" 1400:860:420:250
  picture "log-$theme" "log-$theme"
  picture "log-$theme" "log-part-$theme" $part
  # Only the panel beside the graph, without its edge.
  picture "log-$theme" "verdict-$theme" 606:736:1600:196
  picture "recording-$theme" "recording-$theme" 606:420:1600:196
  picture "rows-$theme" "rows-$theme" $part
  picture "moment-$theme" "moment-$theme"
  picture "moment-$theme" "spike-$theme" $part
  picture "mark-$theme" "mark-$theme" $part
  picture "moment-narrow-$theme" "moment-narrow-$theme"
  # Only the dialog and a little around it.
  picture "settings-$theme" "settings-$theme" 960:1400:640:20
  film $theme film 1120x720 1.5
  film $theme film-narrow 470x800 2
done
