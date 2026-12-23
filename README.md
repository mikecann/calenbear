# <img src="docs/icon.png" width="24" height="24" alt=""> Calenbear

My work and personal calendars in one Mac app, with an invite sent to both my addresses shown once

macOS 14 or later

<!-- media: hero -->
<a href="docs/media/calenbear.mp4"><img src="docs/media/calenbear.gif" alt="Calenbear's bear moans about Mike missing the same meeting in two calendars, then heckles from the corner while the app shows the week, a double invite shown once, Going getting clicked, the month, and the panels being dragged around" width="720"></a>

<sub>43 s. Click for the video with sound.</sub>
<!-- /media: hero -->

## What it is

My work's Google Workspace only shares free/busy outside the company, so in my personal calendar every work meeting was just a grey "busy" block, and any invite that went to both my addresses showed up twice. So I made Calenbear, a little Mac calendar that reads both accounts and shows them together, with the real meeting names.

![Calenbear's week view on made-up data: calendars down the left, the week in the middle, what's coming up and an invite's details on the right](docs/week.png)

- Google accounts are read straight from Google, so you can answer invites (Going, Maybe, Not going) and edit your own events from the Details panel.
- Everything else your Mac already has (iCloud, subscribed calendars, Birthdays) comes from the Mac's own calendar store.
- An invite that went to two of your addresses shows once, and answering it answers both. A "busy" block from a free/busy share folds into the real meeting.
- Meetings you've said no to everywhere are hidden.
- Week, Month, Upcoming and Details are panels you can drag around, split or pull out into their own window, and it remembers where you put them.
- Drag one of your own events to move it, or its bottom edge to change how long it is. Drag over empty time to make a new one. If anyone else is invited it asks before emailing them, and there's an Undo.
- Swipe between weeks with two fingers, and pinch to stretch the hours.
- The hours down the side are the sky, with the sun where the time is now. It says how long you've got free, and Join fills up as a call gets close.
- Option-click a calendar to see only that one.
- ← and → move between weeks or months, T goes to today, Esc closes an event, ⌘Z undoes the last change.

![Calenbear with the Month panel dragged out under Week](docs/panels.png)

It's written in Rust on GPUI, the same as [Threadbear](https://github.com/mikecann/threadbear), the app I run my agents in, and the panels are Threadbear's own dock, borrowed straight from its repo. The plan is for it to end up inside Threadbear one day.

![Calenbear banner](docs/header.webp)

## Get it

Paste this into your AI coding agent (Claude Code, Codex, Cursor...):

> Fork https://github.com/mikecann/calenbear to my GitHub account and clone my fork
> (if I don't use GitHub, or want to keep my copy private, just clone it instead),
> then make it my own. It's one of Mike Cann's personal tools, so read the README
> first, change anything specific to his setup to suit mine, then help me get it
> running.

### Or set it up by hand

You'll need macOS 14 or later, [Rust](https://rustup.rs) and Xcode or the Command Line Tools.

```bash
git clone https://github.com/mikecann/calenbear.git
cd calenbear
scripts/install-app.sh
```

That builds it, signs it and puts it in `/Applications`. The first time it asks for access to your calendars. If you have an Apple Development certificate it signs with that, so macOS remembers the permission between builds; without one it signs it ad hoc and may ask again after a rebuild.

Want to look around first? `CALENBEAR_DEMO=1 cargo run -p calenbear` opens it on made-up calendars.

## Google accounts

Without this Calenbear still shows whatever's on your Mac, including Google accounts you've added in System Settings > Internet Accounts (read-only, as the Mac sees them). To answer invites and edit events it needs to sign in to Google itself, and for that you need your own OAuth client:

1. In the [Google Cloud console](https://console.cloud.google.com), make a project (or use one you have) and turn on the [Google Calendar API](https://console.cloud.google.com/apis/library/calendar-json.googleapis.com).
2. Set up the OAuth consent screen. For a personal Gmail account pick External and add yourself as a test user (or publish it, as test sign-ins expire after 7 days). Add the `.../auth/calendar.events` and `.../auth/calendar.readonly` scopes.
3. Under Credentials, create an OAuth client ID of type **Desktop app** and download its JSON.
4. Save it as `~/Library/Application Support/Calenbear/google-client.json`.

Then click Connect a Google account in the window and sign in in your browser. The sign-in is kept in your keychain.

If your work Google account is on a Workspace that blocks apps from outside the company (mine says "Access blocked: your institution's admin needs to review"), make a second client in a Cloud project owned by your work account, with the consent screen set to Internal. Calenbear can hold both, with a button each:

```json
{
  "clients": [
    { "label": "Personal", "client_id": "...", "client_secret": "..." },
    { "label": "Work", "client_id": "...", "client_secret": "..." }
  ]
}
```

Google says a desktop app's client secret isn't really secret, but keep the file out of git all the same.

## Privacy

Calenbear only talks to Google (signing in, and reading and changing your calendars). Nothing else goes online, there's no analytics, and your events are only kept in memory while it's open. The rest comes from your Mac's calendar store and stays on your Mac.

## Building on it

`AGENTS.md` has the layout and the rules my agents follow in here. `scripts/check.sh` runs fmt, clippy and the tests.

MIT licensed.
