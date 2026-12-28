#!/bin/bash
# What dx 0.7.10 cannot do for the iOS app. Run on the finished app, before it
# is signed: finish-app.sh <path of the .app>
# Pass --min-os to print the minimum iOS version for linking and Info.plist.
set -euo pipefail

# Lowest iOS version the app supports (color-mix() in style.css needs 16.2;
# native APIs need 13.0, Xcode 26 allows 15.0, rustc defaults to 10.0).
MIN_IOS="16.2"

if [ "${1:-}" = "--min-os" ]; then
  echo "$MIN_IOS"
  exit 0
fi

APP="$1"
HERE="$(cd "$(dirname "$0")" && pwd)"

# The questions for the camera and Face ID in the language of the phone.
cp -R "$HERE"/*.lproj "$APP/"
plutil -lint "$APP"/*.lproj/InfoPlist.strings

# dx leaves out the ü and MinimumOSVersion (needed by actool and the App Store).
plutil -replace CFBundleDisplayName -string "Süvea" "$APP/Info.plist"
plutil -replace MinimumOSVersion -string "$MIN_IOS" "$APP/Info.plist"
plutil -lint "$APP/Info.plist"
