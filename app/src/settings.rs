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
    /// itself is on the Mac too. Returns whether anything changed.
    pub fn note_new_calendars(&mut self, calendars: &[CalendarInfo]) -> bool {
        let accounts: BTreeSet<&str> = calendars.iter().map(|c| c.account.as_str()).collect();
        let mut changed = false;
        for calendar in calendars {
            if self.seen_calendar_ids.insert(calendar.id.clone()) {
                changed = true;
                let is_shadow = calendar.title != calendar.account
                    && accounts.contains(calendar.title.as_str());
                if is_shadow {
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
        assert!(settings.note_new_calendars(&calendars));
        assert_eq!(
            settings.hidden_calendar_ids.iter().collect::<Vec<_>>(),
            vec!["shadow"]
        );

        settings.hidden_calendar_ids.clear();
        assert!(
            !settings.note_new_calendars(&calendars),
            "your choice sticks"
        );
        assert!(settings.hidden_calendar_ids.is_empty());
    }

    #[test]
    fn a_shadow_stays_when_its_account_isnt_on_the_mac() {
        let calendars = [calendar("shadow", "mike@work.example", "mike@example.com")];
        let mut settings = Settings::default();
        settings.note_new_calendars(&calendars);
        assert!(settings.hidden_calendar_ids.is_empty());
    }
}
