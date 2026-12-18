# Calenbear: rules for agents

Calenbear is Mike's Mac calendar: every calendar the Mac knows about (personal
Google, Convex Google Workspace, iCloud, subscriptions) in one week view, with
an invite sent to both of his addresses shown once and declined meetings
hidden. Standalone for now, written on Threadbear's GPUI (`gpui-kit =0.9.0`)
so it can move into Threadbear later.

## Privacy (hard rule)
- Work event titles, notes and guests never leave the Mac, and never reach an
  agent or model. Convex's admin blocks sharing them outside the company, and
  Calenbear exists to show them to Mike on his own Mac only.
- So: no network code in Calenbear. Don't log event titles. Don't screenshot
  the real app or print real events into a thread. For screenshots and checks,
  run on made-up data: `CALENBEAR_DEMO=1` (src/demo.rs), with
  `CALENBEAR_SETTINGS_DIR` pointed at a scratch folder.

## Layout
- `core/`: plain Rust, no Apple frameworks: merging double invites
  (`merge.rs`), declines, the day layout (`layout.rs`), weeks (`week.rs`).
  Unit tested. This is the part that moves into Threadbear as it is.
- `eventkit/`: the Mac's calendar store through `src/shim.m` (ARC Objective-C,
  plain C functions returning JSON), as Threadbear does with Apple frameworks.
- `vendor/gpui-base/`: the kit's base crate, 0.9.0 as published plus
  `TextView::on_link_hover` (for showing where a link in the notes goes).
  `git log -p vendor` is the whole fork; keep it on a gpui-kit bump, or drop
  it once the kit has its own hook.
- `app/`: the GPUI window. Lifecycles are explicit state types with their
  moves in one place (`access.rs`), not loose flags.

## Checks
- `scripts/check.sh`: fmt, clippy (`-D warnings`) and tests. Prefix local
  builds with `taskpolicy -b`.
- `scripts/install-app.sh`: release build, signed with the Apple Development
  identity (so the Calendars permission sticks), installed to /Applications.
  The bundle has no hardened runtime: with it, calendar access would need an
  entitlement.
- Check real data yourself rather than asking Mike to look, without
  seeing it: `open -n -W --env CALENBEAR_NOTES_CHECK=/tmp/x.json
  /Applications/Calenbear.app` parses every real event's notes and writes
  counts only (links, addresses left as text, leftover tags). Add counts
  there for new kinds of check. After installing, confirm
  /Applications/Calenbear.app's CFBundleVersion is HEAD and the running
  process started after the install.
