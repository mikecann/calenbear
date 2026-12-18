#!/usr/bin/env bash
# Exercise only the pre-build checks, with a private Git history and plist.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/scripts"
awk '
  /^taskpolicy -b cargo build / { found=1; exit }
  { sub("/Applications/Calenbear.app/Contents/Info.plist", "./Info.plist"); print }
  END { if (!found) exit 1 }
' install-app.sh > "$scratch/scripts/preflight.sh"

cd "$scratch"
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
git init -q
git config user.name Test
git config user.email test@example.invalid
git -c commit.gpgsign=false commit -qm first --allow-empty
first="$(git rev-parse --short HEAD)"
git -c commit.gpgsign=false commit -qm second --allow-empty
second="$(git rev-parse --short HEAD)"

# Upgrades and reinstalling the same version must still work.
printf '<plist version="1.0"><dict><key>CFBundleVersion</key><string>%s</string></dict></plist>\n' "$first" > Info.plist
bash scripts/preflight.sh
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $second" Info.plist
bash scripts/preflight.sh

# A stale checkout cannot replace the newer app without an explicit override.
git checkout -q --detach "$first"
if bash scripts/preflight.sh --no-open 2> refusal; then
  echo "Installer allowed a downgrade from $second to $first" >&2
  exit 1
fi
grep -q "$second" refusal
bash scripts/preflight.sh --no-open --force
