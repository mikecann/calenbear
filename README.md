# Calenbear

A Mac calendar that shows every calendar on your Mac in one week view, and
shows an invite sent to two of your addresses once.

- Reads the calendars macOS already has (System Settings > Internet
  Accounts), so a work Google account that won't share details with your
  personal one still shows real meeting names. Nothing leaves the Mac.
- Double invites merge: same invite and start time, or same time and title.
  A "busy" block from a free/busy share folds into the real event.
- Meetings you declined everywhere are hidden.
- ← and → move between weeks, T goes to this week, Esc closes an event.

Build and install: `scripts/install-app.sh`. Try it on made-up data:
`CALENBEAR_DEMO=1 cargo run -p calenbear`.
