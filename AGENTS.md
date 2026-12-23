# Calenbear: rules for agents

Calenbear is Mike's Mac calendar: every calendar the Mac knows about (personal
Google, Convex Google Workspace, iCloud, subscriptions) in one week view, with
an invite sent to both of his addresses shown once and declined meetings
hidden. Standalone for now, written on Threadbear's GPUI (`gpui-kit =0.9.0`)
so it can move into Threadbear later.

## Privacy (hard rule)
- Work event titles, notes and guests never leave the Mac except to and from
  Google itself, and never reach an agent or model. Convex's admin blocks
  sharing them outside the company, and Calenbear exists to show them to Mike
  on his own Mac only.
- So: the only network code is `google/`, and it only talks to Google's
  sign-in and Calendar servers (Mike chose this on 19 Dec 2026, so he can
  answer invites from Calenbear: Apple's EventKit can't). Nothing else in
  Calenbear goes online. Don't log event titles. Don't screenshot the real
  app or print real events into a thread. For screenshots and checks, run on
  made-up data: `CALENBEAR_DEMO=1` (src/demo.rs), with
  `CALENBEAR_SETTINGS_DIR` pointed at a scratch folder.

## Google
- Google accounts are read from Google (`google/`), everything else (iCloud,
  subscriptions, Birthdays) from the Mac's calendar store, with the store's
  copies of signed-in Google accounts left out (`app/src/source.rs`).
- Sign-in: two "Desktop app" OAuth clients named Calenbear, one per Google
  Cloud project, labelled in
  `~/Library/Application Support/Calenbear/google-client.json` (0600, not in
  the repo): "Personal" in Mike's personal Cloud project (External,
  published) and "Convex" in a Cloud project owned by the Convex account
  (Internal), because Convex's Workspace blocks
  apps from outside its own projects ("Access blocked: your institution's
  admin needs to review"). Refresh tokens are in the keychain ("Calenbear
  Google sign-in"), per address, with the client that got them.
- Check it without seeing events: `open -n -W --env
  CALENBEAR_GOOGLE_CHECK=/tmp/g.json /Applications/Calenbear.app` (counts per
  account, Google next to the Mac's store). `CALENBEAR_GOOGLE_SIGN_IN=/tmp/s.json`
  signs an account in without the window: it writes the page to open to
  `/tmp/s.url` (open it in Mike's Chrome with BrowserBear: the personal
  profile for gmail, the Convex profile for convex.dev);
  `CALENBEAR_GOOGLE_CLIENT=Convex` picks the client.
- Answering and editing touch real calendars, so test them only on an
  event made for the test (on Mike's own calendar, no outside guests) and
  delete it afterwards: `CALENBEAR_GOOGLE_ANSWER_TEST` (with
  `_ANSWER_UID` and `_ANSWER=yes|maybe|no`) and `CALENBEAR_GOOGLE_EDIT_TEST`
  (with `_EDIT_UID`) write what happened, never the event's text.
  `CALENBEAR_GOOGLE_MOVE_TEST` makes its own event three weeks out on each
  account's main calendar, moves it, undoes that and deletes it, so it needs
  nothing set up; `left_behind` must be 0.
- Nothing that would email people is sent by a drag alone: moving an event
  with guests, and undoing that, wait for a yes first (`moving.rs`), and
  Google is asked again for guests just before saving.

## Layout
- `core/`: plain Rust, no Apple frameworks: merging double invites
  (`merge.rs`), declines, the day layout (`layout.rs`), weeks (`week.rs`).
  Unit tested. This is the part that moves into Threadbear as it is.
- `google/`: Google Calendar: sign-in, reading, answering invites. The only
  network code.
- `eventkit/`: the Mac's calendar store through `src/shim.m` (ARC Objective-C,
  plain C functions returning JSON), as Threadbear does with Apple frameworks.
- `vendor/gpui-base/`: the kit's base crate, 0.9.0 as published plus
  `TextView::on_link_hover` (for showing where a link in the notes goes).
  `git log -p vendor` is the whole fork; keep it on a gpui-kit bump, or drop
  it once the kit has its own hook.
- `app/`: the GPUI window. Lifecycles are explicit state types with their
  moves in one place (`access.rs`), not loose flags.

## Motion
- Everything that moves goes through `app/src/motion.rs`: springs (`Glide`)
  stepped once a frame in `render`, and a `Stage` per panel that slides its
  boxes to new places and lets ones that go leave. A panel works out its
  layout only when the store or its size changes, then asks for another
  frame only while something's still moving, so it costs nothing at rest.
- With Reduce Motion each step is a minute long, so all of it has arrived.
- Nothing pulses or loops. Text is laid out at the size its box is going to,
  not the size it is on the way.
- GPUI can't scale, turn or blur a div: move, resize, fade and shade.
- What's in the hand in Week is `grab.rs`; what's shown before Google has it
  is `shown_edits.rs`; a move on its way to Google is `moving.rs`.
- Check it with real pointer and trackpad events on Tinker Desk, never on
  Mike's Mac, on made-up data.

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
