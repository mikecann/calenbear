//! What signing in needs and leaves behind: the OAuth client (a "Desktop
//! app" client from Mike's Google Cloud project, in a file next to the
//! settings), and each account's refresh token, in the keychain.

use std::path::Path;

use serde::Deserialize;

/// The keychain item's service; the account is the Google address.
const KEYCHAIN_SERVICE: &str = "Calenbear Google sign-in";

/// The OAuth client Calenbear signs in with. Google treats a desktop
/// client's secret as not secret (anyone with the app has it), but it's kept
/// out of the repo all the same.
///
/// A Google Workspace (Convex's) may only take apps from its own Cloud
/// project, so there can be one client per place: personal, work.
#[derive(Clone, Debug, Deserialize)]
pub struct ClientFile {
    /// What the sign-in button calls it ("Personal", "Convex").
    #[serde(default)]
    pub label: Option<String>,
    pub client_id: String,
    pub client_secret: String,
}

impl ClientFile {
    /// From `path`: `{"clients": [{"label", "client_id", "client_secret"}]}`,
    /// one client on its own, or the JSON Google's console downloads
    /// (`{"installed": {...}}`). Empty when there's no file yet, so Google
    /// sign-in isn't set up.
    pub fn load_all(path: &Path) -> Vec<Self> {
        #[derive(Deserialize)]
        struct Downloaded {
            installed: ClientFile,
        }
        #[derive(Deserialize)]
        struct Several {
            clients: Vec<ClientFile>,
        }
        let Ok(bytes) = std::fs::read(path) else {
            return Vec::new();
        };
        serde_json::from_slice::<Several>(&bytes)
            .map(|s| s.clients)
            .or_else(|_| serde_json::from_slice::<Downloaded>(&bytes).map(|d| vec![d.installed]))
            .or_else(|_| serde_json::from_slice::<ClientFile>(&bytes).map(|c| vec![c]))
            .unwrap_or_default()
    }
}

/// What the keychain keeps for an account: which client signed it in, and
/// the refresh token Google gave that client.
#[derive(serde::Serialize, Deserialize)]
pub(crate) struct SavedSignIn {
    pub client_id: String,
    pub refresh_token: String,
}

pub(crate) fn read_sign_in(email: &str) -> Option<SavedSignIn> {
    let saved = keyring::Entry::new(KEYCHAIN_SERVICE, email)
        .ok()?
        .get_password()
        .ok()?;
    // Saved before there could be several clients: the token alone.
    Some(serde_json::from_str(&saved).unwrap_or(SavedSignIn {
        client_id: String::new(),
        refresh_token: saved,
    }))
}

pub(crate) fn save_sign_in(email: &str, saved: &SavedSignIn) -> Result<(), String> {
    let text = serde_json::to_string(saved).map_err(|e| e.to_string())?;
    keyring::Entry::new(KEYCHAIN_SERVICE, email)
        .and_then(|entry| entry.set_password(&text))
        .map_err(|e| format!("couldn't save the sign-in to the keychain: {e}"))
}

/// Removes an account's sign-in from the keychain.
pub fn forget_account(email: &str) {
    if let Ok(entry) = keyring::Entry::new(KEYCHAIN_SERVICE, email) {
        let _ = entry.delete_credential();
    }
}
