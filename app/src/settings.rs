//! What you've chosen to show, kept between launches in
//! ~/Library/Application Support/Calenbear/settings.json.

use std::collections::BTreeSet;
use std::path::PathBuf;

use calenbear_core::CalendarInfo;
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
pub struct Settings {
    /// Calendars you've turned off.
    #[serde(default)]
    pub hidden_calendar_ids: BTreeSet<String>,
    /// Calendars Calenbear has seen, so a new one gets its default once and
    /// your choice after that sticks.
    #[serde(default)]
    pub seen_calendar_ids: BTreeSet<String>,
    /// Google accounts signed in (their sign-ins are in the keychain).
    #[serde(default)]
    pub google_accounts: Vec<String>,
    /// How tall an hour is in a Week, in pixels, once it's been pinched.
    #[serde(default)]
    pub hour_height: Option<f32>,
    /// The calendar the last new event went on, for the next one.
    #[serde(default)]
    pub new_event_calendar_id: Option<String>,
}

impl Settings {
    pub fn load() -> Self {
        settings_path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = settings_path() else { return };
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    /// Gives calendars seen for the first time their default. A calendar
    /// named after another account's address is that account seen through a
    /// free/busy share (all "busy"), so it starts hidden when the account
    /// itself is on the Mac too. One that took over from another (a Google
    /// calendar now read from Google, in `took_over` as (old id, new id))
    /// keeps the old one's choice. Returns whether anything changed.
    pub fn note_new_calendars(
        &mut self,
        calendars: &[CalendarInfo],
        took_over: &[(String, String)],
    ) -> bool {
        let accounts: BTreeSet<&str> = calendars.iter().map(|c| c.account.as_str()).collect();
        let mut changed = false;
        for calendar in calendars {
            if self.seen_calendar_ids.insert(calendar.id.clone()) {
                changed = true;
                let old = took_over
                    .iter()
                    .find(|(_, new)| *new == calendar.id)
                    .filter(|(old, _)| self.seen_calendar_ids.contains(old));
                let hide = match old {
                    Some((old, _)) => self.hidden_calendar_ids.contains(old),
                    None => {
                        calendar.starts_hidden
                            || calendar.title != calendar.account
                                && accounts.contains(calendar.title.as_str())
                    }
                };
                if hide {
                    self.hidden_calendar_ids.insert(calendar.id.clone());
                }
            }
        }
        changed
    }
}

fn settings_path() -> Option<PathBuf> {
    Some(find_settings_folder()?.join("settings.json"))
}

/// Where Calenbear keeps what it remembers: ~/Library/Application
/// Support/Calenbear, or `CALENBEAR_SETTINGS_DIR` for checks on made-up data.
pub fn find_settings_folder() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(match std::env::var_os("CALENBEAR_SETTINGS_DIR") {
        Some(folder) => PathBuf::from(folder),
        None => PathBuf::from(home).join("Library/Application Support/Calenbear"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use calenbear_core::CalendarKind;

    fn calendar(id: &str, title: &str, account: &str) -> CalendarInfo {
        CalendarInfo {
            id: id.into(),
            title: title.into(),
            account: account.into(),
            color: 0,
            kind: CalendarKind::Regular,
            starts_hidden: false,
            writable: false,
            owned: false,
            account_kind: None,
            account_id: String::new(),
        }
    }

    #[test]
    fn a_free_busy_shadow_of_an_account_on_the_mac_starts_hidden() {
        let calendars = [
            calendar("shadow", "mike@work.example", "mike@example.com"),
            calendar("work", "Calendar", "mike@work.example"),
            calendar("me", "mike cann", "mike@example.com"),
        ];
        let mut settings = Settings::default();
        assert!(settings.note_new_calendars(&calendars, &[]));
        assert_eq!(
            settings.hidden_calendar_ids.iter().collect::<Vec<_>>(),
            vec!["shadow"]
        );

        settings.hidden_calendar_ids.clear();
        assert!(
            !settings.note_new_calendars(&calendars, &[]),
            "your choice sticks"
        );
        assert!(settings.hidden_calendar_ids.is_empty());
    }

    #[test]
    fn a_calendar_read_from_google_keeps_the_choice_made_on_the_mac() {
        let mac = [
            calendar("uuid-team", "Team", "me@x"),
            calendar("uuid-me", "me@x", "me@x"),
        ];
        let mut settings = Settings::default();
        settings.note_new_calendars(&mac, &[]);
        settings.hidden_calendar_ids.insert("uuid-team".into());
        let mut extra = calendar("google|me@x|extra", "Extra", "me@x");
        extra.starts_hidden = true;
        let google = [
            calendar("google|me@x|team", "Team", "me@x"),
            calendar("google|me@x|me@x", "me@x", "me@x"),
            extra,
        ];
        let took_over = [
            ("uuid-team".to_string(), "google|me@x|team".to_string()),
            ("uuid-me".to_string(), "google|me@x|me@x".to_string()),
        ];
        settings.note_new_calendars(&google, &took_over);
        let hidden: Vec<&String> = settings.hidden_calendar_ids.iter().collect();
        assert_eq!(
            hidden,
            ["google|me@x|extra", "google|me@x|team", "uuid-team"]
        );
    }

    #[test]
    fn a_shadow_stays_when_its_account_isnt_on_the_mac() {
        let calendars = [calendar("shadow", "mike@work.example", "mike@example.com")];
        let mut settings = Settings::default();
        settings.note_new_calendars(&calendars, &[]);
        assert!(settings.hidden_calendar_ids.is_empty());
    }
}
