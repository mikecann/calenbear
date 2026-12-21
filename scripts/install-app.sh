#!/usr/bin/env bash
# Builds Calenbear.app (release), signs it with this Mac's Apple Development
# identity so macOS's Calendars permission sticks from one build to the next,
# and installs it to /Applications, restarting it if it was running.
#
#   scripts/install-app.sh            build, install, open
#   scripts/install-app.sh --no-open  build and install only (reopens it,
#                                     in the background, if it was running)
#   scripts/install-app.sh --demo     open only a copy on made-up data,
#                                     with settings in a scratch folder (the
#                                     real one, if running, is quit to install
#                                     and left closed)
#   scripts/install-app.sh --force    install even over a newer build
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
bundle_id="app.mikecann.calenbear"
open_after=true
open_demo=false
for arg in "$@"; do
  case "$arg" in
    --no-open) open_after=false ;;
    --demo) open_demo=true ;;
    --force) ;;
    *)
      echo "Unknown option: $arg (try --no-open, --demo or --force)" >&2
      exit 2
      ;;
  esac
done

cd "$root"

# Two threads can install from different checkouts. Refuse to put an older
# build over a newer one: the installed commit has to be in this one's
# history. --force skips the check.
installed="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' /Applications/Calenbear.app/Contents/Info.plist 2>/dev/null || true)"
if [[ " $* " != *" --force "* ]] && [ -n "$installed" ] \
  && git cat-file -e "$installed^{commit}" 2>/dev/null \
  && ! git merge-base --is-ancestor "$installed" HEAD; then
  echo "Not installing: /Applications has $installed, which this checkout ($(git rev-parse --short HEAD)) doesn't include." >&2
  echo "Rebase onto main first, or pass --force." >&2
  exit 1
fi

taskpolicy -b cargo build --release -p calenbear

out="$root/dist/Calenbear.app"
rm -rf "$out"
mkdir -p "$out/Contents/MacOS" "$out/Contents/Resources"
cp "$root/target/release/calenbear" "$out/Contents/MacOS/Calenbear"
if [ -f "$root/assets/Calenbear.icns" ]; then
  cp "$root/assets/Calenbear.icns" "$out/Contents/Resources/Calenbear.icns"
fi
commit="$(git -C "$root" rev-parse --short HEAD 2>/dev/null || echo unknown)"
cat > "$out/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Calenbear</string>
  <key>CFBundleDisplayName</key><string>Calenbear</string>
  <key>CFBundleIdentifier</key><string>$bundle_id</string>
  <key>CFBundleExecutable</key><string>Calenbear</string>
  <key>CFBundleIconFile</key><string>Calenbear</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>$commit</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSCalendarsFullAccessUsageDescription</key>
  <string>Calenbear shows the calendars on this Mac in one week view. It never sends them anywhere.</string>
  <key>NSCalendarsUsageDescription</key>
  <string>Calenbear shows the calendars on this Mac in one week view. It never sends them anywhere.</string>
</dict>
</plist>
PLIST

identity="$(security find-identity -v -p codesigning 2>/dev/null | awk '/"Apple Development:/ && !/CSSMERR_/ { print $2; exit }' || true)"
if [ -n "$identity" ]; then
  codesign --force --timestamp=none --sign "$identity" "$out"
else
  # Ad hoc: the requirement stays the default one, tied to this build's
  # hash. A bundle identifier alone would be met by any ad hoc app that
  # names itself the same, and keychain items trust that requirement.
  codesign --force --sign - "$out"
fi

was_running=false
if pgrep -x Calenbear >/dev/null; then
  was_running=true
  osascript -e 'tell application id "app.mikecann.calenbear" to quit' >/dev/null 2>&1 || pkill -x Calenbear || true
  for _ in $(seq 1 20); do pgrep -x Calenbear >/dev/null || break; sleep 0.25; done
fi
rm -rf /Applications/Calenbear.app
cp -R "$out" /Applications/Calenbear.app
echo "Installed /Applications/Calenbear.app ($commit)"
if [ "$open_demo" = true ]; then
  # Only a copy on made-up data, its settings and layout in a folder of its
  # own, so it never shows or changes the real ones.
  demo_settings="$(mktemp -d -t calenbear-demo)"
  open -n --env CALENBEAR_DEMO=1 --env CALENBEAR_SETTINGS_DIR="$demo_settings" /Applications/Calenbear.app
  echo "Opened a demo copy (settings in $demo_settings)"
elif [ "$open_after" = true ]; then
  open /Applications/Calenbear.app
elif [ "$was_running" = true ]; then
  # An update shouldn't leave it closed, or take the focus: back it comes,
  # behind whatever is in front.
  open -g /Applications/Calenbear.app
fi
