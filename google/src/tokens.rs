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

/// Why google-client.json gave no clients.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientFileProblem {
    /// There's no file: Google sign-in isn't set up.
    Missing,
    /// It's there but isn't what it should be. Says where, never what the
    /// file holds.
    Unreadable(String),
}

impl std::fmt::Display for ClientFileProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientFileProblem::Missing => write!(f, "there's no google-client.json"),
            ClientFileProblem::Unreadable(why) => write!(f, "google-client.json {why}"),
        }
    }
}

impl ClientFile {
    /// From `path`: `{"clients": [{"label", "client_id", "client_secret"}]}`,
    /// one client on its own, or the JSON Google's console downloads
    /// (`{"installed": {...}}`).
    pub fn load_all(path: &Path) -> Result<Vec<Self>, ClientFileProblem> {
        match std::fs::read(path) {
            Ok(bytes) => Self::parse_all(&bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(ClientFileProblem::Missing)
            }
            Err(error) => Err(ClientFileProblem::Unreadable(format!(
                "can't be read: {}",
                error.kind()
            ))),
        }
    }

    fn parse_all(bytes: &[u8]) -> Result<Vec<Self>, ClientFileProblem> {
        #[derive(Deserialize)]
        struct Downloaded {
            installed: ClientFile,
        }
        #[derive(Deserialize)]
        struct Several {
            clients: Vec<ClientFile>,
        }
        let clients = serde_json::from_slice::<Several>(bytes)
            .map(|s| s.clients)
            .or_else(|_| serde_json::from_slice::<Downloaded>(bytes).map(|d| vec![d.installed]))
            .or_else(|_| serde_json::from_slice::<ClientFile>(bytes).map(|c| vec![c]))
            .map_err(|error| {
                // serde's message can quote the file; its line and kind can't.
                ClientFileProblem::Unreadable(match error.classify() {
                    serde_json::error::Category::Syntax | serde_json::error::Category::Eof => {
                        format!(
                            "isn't valid JSON (line {}, column {})",
                            error.line(),
                            error.column()
                        )
                    }
                    _ => "has no client_id and client_secret".to_string(),
                })
            })?;
        if clients.is_empty() {
            return Err(ClientFileProblem::Unreadable("lists no clients".into()));
        }
        Ok(clients)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shape_of_client_file_is_read() {
        let one = br#"{"client_id": "a", "client_secret": "b"}"#;
        assert_eq!(ClientFile::parse_all(one).unwrap().len(), 1);
        let downloaded = br#"{"installed": {"client_id": "a", "client_secret": "b"}}"#;
        assert_eq!(ClientFile::parse_all(downloaded).unwrap()[0].client_id, "a");
        let several =
            br#"{"clients": [{"label": "Personal", "client_id": "a", "client_secret": "b"},
            {"label": "Work", "client_id": "c", "client_secret": "d"}]}"#;
        assert_eq!(ClientFile::parse_all(several).unwrap().len(), 2);
    }

    #[test]
    fn a_broken_client_file_says_so_without_quoting_it() {
        let broken = ClientFile::parse_all(b"{\"client_id\": \"abc\",").unwrap_err();
        assert!(
            matches!(&broken, ClientFileProblem::Unreadable(why) if why.starts_with("isn't valid JSON"))
        );
        let wrong = ClientFile::parse_all(br#"{"client_id": "secret-ish"}"#).unwrap_err();
        assert_eq!(
            wrong,
            ClientFileProblem::Unreadable("has no client_id and client_secret".into())
        );
        assert!(!wrong.to_string().contains("secret-ish"));
        assert_eq!(
            ClientFile::parse_all(br#"{"clients": []}"#).unwrap_err(),
            ClientFileProblem::Unreadable("lists no clients".into())
        );
        assert_eq!(
            ClientFile::load_all(Path::new("/nonexistent/google-client.json")).unwrap_err(),
            ClientFileProblem::Missing
        );
    }
}
