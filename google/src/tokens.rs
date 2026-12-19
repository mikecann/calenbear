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
#[derive(Clone, Debug, Deserialize)]
pub struct ClientFile {
    pub client_id: String,
    pub client_secret: String,
}

impl ClientFile {
    /// From `path`: `{"client_id", "client_secret"}`, or the JSON Google's
    /// console downloads (`{"installed": {...}}`). `None` when there's no file
    /// yet, so Google sign-in isn't set up.
    pub fn load(path: &Path) -> Option<Self> {
        #[derive(Deserialize)]
        struct Downloaded {
            installed: ClientFile,
        }
        let bytes = std::fs::read(path).ok()?;
        serde_json::from_slice::<Downloaded>(&bytes)
            .map(|d| d.installed)
            .or_else(|_| serde_json::from_slice::<ClientFile>(&bytes))
            .ok()
    }
}

pub(crate) fn read_refresh_token(email: &str) -> Option<String> {
    keyring::Entry::new(KEYCHAIN_SERVICE, email)
        .ok()?
        .get_password()
        .ok()
}

pub(crate) fn save_refresh_token(email: &str, token: &str) -> Result<(), String> {
    keyring::Entry::new(KEYCHAIN_SERVICE, email)
        .and_then(|entry| entry.set_password(token))
        .map_err(|e| format!("couldn't save the sign-in to the keychain: {e}"))
}

/// Removes an account's sign-in from the keychain.
pub fn forget_account(email: &str) {
    if let Ok(entry) = keyring::Entry::new(KEYCHAIN_SERVICE, email) {
        let _ = entry.delete_credential();
    }
}
