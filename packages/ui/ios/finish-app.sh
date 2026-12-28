#!/bin/bash
# What dx 0.7.10 cannot do for the iOS app. Run on the finished app, before it
# is signed: finish-app.sh <path of the .app>
set -euo pipefail
APP="$1"
HERE="$(cd "$(dirname "$0")" && pwd)"

# The questions for the camera and Face ID in the language of the phone.
cp -R "$HERE"/*.lproj "$APP/"
plutil -lint "$APP"/*.lproj/InfoPlist.strings

# dx leaves out the ü.
plutil -replace CFBundleDisplayName -string "Süvea" "$APP/Info.plist"
plutil -lint "$APP/Info.plist"
