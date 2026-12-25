#!/bin/bash
# Fetches the icon detector, which goes inside the app. Only needed to build Wherezit yourself.
set -euo pipefail
cd "$(dirname "$0")"
folder="${WHEREZIT_MODELS:-models}"
file=icon_detect_v3.mlpackage.tar.gz
mkdir -p "$folder"
curl -fL --progress-bar -o "$folder/$file" "https://github.com/mcaupybugs/wherezit/releases/download/detector/$file"
echo "3751e4d1c4b8b6557b20655dae2544b852a1ab5033c8dbee30cbf0f1ec12e9e7  $folder/$file" | shasum -a 256 -c -
tar -xzf "$folder/$file" -C "$folder"
rm "$folder/$file"
