//! Signing in to a Google account, as Google asks desktop apps to: the
//! system browser opens Google's sign-in page, and Google sends the browser
//! back to a one-off server on 127.0.0.1 with a code, which is swapped for
//! tokens (with PKCE, so a code caught by another app on the Mac is no use).

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use base64::Engine as _;
use sha2::Digest as _;

use crate::api::{self, GoogleError};
use crate::tokens::{self, ClientFile};

const AUTHORIZE: &str = "https://accounts.google.com/o/oauth2/v2/auth";
/// Reading calendars (the list of them), and reading and changing events.
const SCOPES: &str = "https://www.googleapis.com/auth/calendar.readonly \
                      https://www.googleapis.com/auth/calendar.events";

/// A sign-in waiting for the browser to come back.
pub struct PendingSignIn {
    /// Open this in the browser.
    pub url: String,
    client: ClientFile,
    listener: TcpListener,
    redirect: String,
    verifier: String,
    state: String,
}

/// Gets a sign-in ready: listens on a free port on 127.0.0.1 and makes the
/// page to open. `hint` is an address to suggest on Google's page.
pub fn start_sign_in(client: &ClientFile, hint: Option<&str>) -> Result<PendingSignIn, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("couldn't listen for Google's answer: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let verifier = random_text(48)?;
    let state = random_text(16)?;
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(sha2::Sha256::digest(verifier.as_bytes()));
    let mut url = url::Url::parse(AUTHORIZE).map_err(|e| e.to_string())?;
    url.query_pairs_mut()
        .append_pair("client_id", &client.client_id)
        .append_pair("redirect_uri", &redirect)
        .append_pair("response_type", "code")
        .append_pair("scope", SCOPES)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("access_type", "offline")
        // Always ask, so Google sends a refresh token even for an account
        // that signed in before.
        .append_pair("prompt", "consent")
        .append_pair("state", &state);
    if let Some(hint) = hint {
        url.query_pairs_mut().append_pair("login_hint", hint);
    }
    Ok(PendingSignIn {
        url: url.into(),
        client: client.clone(),
        listener,
        redirect,
        verifier,
        state,
    })
}

impl PendingSignIn {
    /// Waits up to `wait` for the browser to come back, swaps the code for
    /// tokens, keeps the refresh token in the keychain, and returns the
    /// account's address.
    pub fn finish(self, wait: Duration) -> Result<String, String> {
        let code = self.wait_for_code(wait)?;
        let tokens = api::exchange_code(&self.client, &code, &self.redirect, &self.verifier)
            .map_err(|e| e.to_string())?;
        let refresh_token = tokens
            .refresh_token
            .ok_or("Google didn't send a refresh token")?;
        let email = api::read_primary_calendar_id(&tokens.access_token)
            .map_err(|e: GoogleError| e.to_string())?;
        tokens::save_sign_in(
            &email,
            &tokens::SavedSignIn {
                client_id: self.client.client_id.clone(),
                refresh_token,
            },
        )?;
        Ok(email)
    }

    fn wait_for_code(&self, wait: Duration) -> Result<String, String> {
        let deadline = Instant::now() + wait;
        self.listener
            .set_nonblocking(true)
            .map_err(|e| e.to_string())?;
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(answer) = self.read_answer(stream)? {
                        return answer;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() > deadline {
                        return Err("the sign-in wasn't finished in time".into());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(error) => return Err(error.to_string()),
            }
        }
    }

    /// One request to the server: `None` for one that isn't Google's answer
    /// (the browser asking for an icon), else the code or why there isn't one.
    fn read_answer(&self, mut stream: TcpStream) -> Result<Option<Result<String, String>>, String> {
        stream.set_nonblocking(false).map_err(|e| e.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| e.to_string())?;
        let mut line = String::new();
        BufReader::new(&stream)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        let path = line.split_whitespace().nth(1).unwrap_or("");
        let Ok(url) = url::Url::parse(&format!("http://127.0.0.1{path}")) else {
            return Ok(None);
        };
        let find = |key: &str| {
            url.query_pairs()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.into_owned())
        };
        let (code, error, state) = (find("code"), find("error"), find("state"));
        if code.is_none() && error.is_none() {
            reply(&mut stream, 404, "");
            return Ok(None);
        }
        let answer = if state.as_deref() != Some(self.state.as_str()) {
            Err("the sign-in page sent back the wrong state".to_string())
        } else if let Some(code) = code {
            Ok(code)
        } else {
            Err(format!(
                "Google said: {}",
                error.unwrap_or_else(|| "no".into())
            ))
        };
        let page = match &answer {
            Ok(_) => "Signed in. You can close this tab and go back to Calenbear.",
            Err(_) => "The sign-in didn't work. Go back to Calenbear to try again.",
        };
        reply(&mut stream, 200, page);
        Ok(Some(answer))
    }
}

fn reply(stream: &mut TcpStream, status: u16, text: &str) {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Calenbear</title>\
         <body style=\"font:16px -apple-system,sans-serif;padding:40px\">{text}</body>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 {status} OK\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// `bytes` random bytes as URL-safe text (PKCE's verifier, the state).
fn random_text(bytes: usize) -> Result<String, String> {
    let mut buffer = vec![0u8; bytes];
    getrandom::getrandom(&mut buffer).map_err(|e| e.to_string())?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buffer))
}
