//! Signing in to a Google account, as Google asks desktop apps to: the
//! system browser opens Google's sign-in page, and Google sends the browser
//! back to a one-off server on 127.0.0.1 with a code, which is swapped for
//! tokens (with PKCE, so a code caught by another app on the Mac is no use).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use sha2::Digest as _;

use crate::api::{self, GoogleError};
use crate::tokens::{self, ClientFile};

const AUTHORIZE: &str = "https://accounts.google.com/o/oauth2/v2/auth";
/// Reading calendars (the list of them), and reading and changing events.
const SCOPES: &str = "https://www.googleapis.com/auth/calendar.readonly \
                      https://www.googleapis.com/auth/calendar.events";
/// The most of a request read (its first line and headers): Google's
/// answer is far shorter, though a browser's cookies for 127.0.0.1 can add
/// a few kilobytes.
const MAX_REQUEST_BYTES: usize = 64 * 1024;
/// How long one connection gets to send its request.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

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
    /// account's address; the browser is told how it went once it has.
    /// Stops, with an error and nothing saved, once `cancelled` is set
    /// (unless the keychain is already being written).
    pub fn finish(self, wait: Duration, cancelled: &AtomicBool) -> Result<String, String> {
        let (code, mut browser) = self.wait_for_code(wait, cancelled)?;
        let outcome = self.save_tokens(&code, cancelled);
        let page = match &outcome {
            Ok(_) => "Signed in. You can close this tab and go back to Calenbear.",
            Err(_) => "The sign-in didn't work. Go back to Calenbear to try again.",
        };
        reply(&mut browser, 200, page);
        outcome
    }

    /// Swaps `code` for tokens and keeps the refresh token, unless the
    /// sign-in is cancelled first.
    fn save_tokens(&self, code: &str, cancelled: &AtomicBool) -> Result<String, String> {
        let tokens = api::exchange_code(&self.client, code, &self.redirect, &self.verifier)
            .map_err(|e| e.to_string())?;
        let refresh_token = tokens
            .refresh_token
            .ok_or("Google didn't send a refresh token")?;
        let email = api::read_primary_calendar_id(&tokens.access_token)
            .map_err(|e: GoogleError| e.to_string())?;
        if cancelled.load(Ordering::Relaxed) {
            return Err(CANCELLED.into());
        }
        tokens::save_sign_in(
            &email,
            &tokens::SavedSignIn {
                client_id: self.client.client_id.clone(),
                refresh_token,
            },
        )?;
        Ok(email)
    }

    /// Serves the one-off server until a request with this sign-in's state
    /// comes, and returns its code with the browser's connection, to answer
    /// once the code is used. Anything else (the browser asking for an
    /// icon, a connection that never sends, another page aiming a request
    /// at the port) is answered or dropped, and the wait goes on.
    fn wait_for_code(
        &self,
        wait: Duration,
        cancelled: &AtomicBool,
    ) -> Result<(String, TcpStream), String> {
        let deadline = Instant::now() + wait;
        self.listener
            .set_nonblocking(true)
            .map_err(|e| e.to_string())?;
        loop {
            check_still_wanted(deadline, cancelled)?;
            match self.listener.accept() {
                Ok((stream, _)) => {
                    let gives_up_at = deadline.min(Instant::now() + REQUEST_TIMEOUT);
                    if let Some(answer) = self.serve(stream, gives_up_at, cancelled) {
                        return answer;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(POLL_EVERY);
                }
                // A connection that failed as it was taken: wait for another.
                Err(_) => std::thread::sleep(POLL_EVERY),
            }
        }
    }

    /// One connection: `None` to keep waiting, else the code (and the
    /// connection, unanswered) or why there isn't one.
    fn serve(
        &self,
        mut stream: TcpStream,
        gives_up_at: Instant,
        cancelled: &AtomicBool,
    ) -> Option<Result<(String, TcpStream), String>> {
        let line = read_request(&stream, gives_up_at, cancelled)?;
        let (status, page, answer) = match judge_request(&line, &self.state) {
            Request::Other => (404, "", None),
            Request::WrongState => (
                400,
                "This isn't the sign-in Calenbear is waiting for.",
                None,
            ),
            Request::Code(code) => return Some(Ok((code, stream))),
            Request::Refused(reason) => (
                200,
                "The sign-in didn't work. Go back to Calenbear to try again.",
                Some(Err(format!("Google said: {reason}"))),
            ),
        };
        reply(&mut stream, status, page);
        answer
    }
}

const CANCELLED: &str = "the sign-in was cancelled";
/// How often the wait looks for a connection, or for more of a request,
/// and whether it's been cancelled.
const POLL_EVERY: Duration = Duration::from_millis(100);

fn check_still_wanted(deadline: Instant, cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(CANCELLED.into());
    }
    if Instant::now() >= deadline {
        return Err("the sign-in wasn't finished in time".into());
    }
    Ok(())
}

/// The request's first line ("GET /?code=... HTTP/1.1"), once the whole
/// request (that line and its headers, up to the blank line) is in, so
/// answering and closing doesn't leave any of it unread (which resets the
/// connection, and the browser shows an error rather than the answer).
/// `None` for a connection that doesn't send a whole request of at most
/// `MAX_REQUEST_BYTES`, readable, by `gives_up_at` (however slowly it
/// trickles in), or once the sign-in is cancelled.
fn read_request(
    mut stream: &TcpStream,
    gives_up_at: Instant,
    cancelled: &AtomicBool,
) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(POLL_EVERY)).ok()?;
    let mut request = Vec::new();
    let mut buffer = [0u8; 4096];
    let head_ends_at = loop {
        if let Some(at) = find_head_end(&request) {
            break at;
        }
        if request.len() > MAX_REQUEST_BYTES {
            return None;
        }
        check_still_wanted(gives_up_at, cancelled).ok()?;
        match stream.read(&mut buffer) {
            // Closed before the request was whole.
            Ok(0) => return None,
            Ok(read) => request.extend_from_slice(&buffer[..read]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) => {}
            Err(_) => return None,
        }
    };
    if head_ends_at > MAX_REQUEST_BYTES {
        return None;
    }
    let line_ends_at = request.iter().position(|b| *b == b'\n')?;
    String::from_utf8(request[..line_ends_at].to_vec()).ok()
}

/// Where a request's head ends: just after the blank line that ends its
/// headers (CRLF, or bare LF as some clients send).
fn find_head_end(request: &[u8]) -> Option<usize> {
    let crlf = request
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|at| at + 4);
    let lf = request
        .windows(2)
        .position(|w| w == b"\n\n")
        .map(|at| at + 2);
    match (crlf, lf) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// What a request to the one-off server is.
#[derive(Debug, PartialEq, Eq)]
enum Request {
    /// Not an answer at all (the browser asking for its icon).
    Other,
    /// An answer, but not to this sign-in: some other page can aim one at
    /// the port, so it's turned away and the wait goes on.
    WrongState,
    Code(String),
    /// Google's page said no (you cancelled there, say).
    Refused(String),
}

fn judge_request(line: &str, state: &str) -> Request {
    let path = line.split_whitespace().nth(1).unwrap_or("");
    let Ok(url) = url::Url::parse(&format!("http://127.0.0.1{path}")) else {
        return Request::Other;
    };
    let find = |key: &str| {
        url.query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    };
    let (code, error) = (find("code"), find("error"));
    if code.is_none() && error.is_none() {
        return Request::Other;
    }
    if find("state").as_deref() != Some(state) {
        return Request::WrongState;
    }
    match (code, error) {
        (Some(code), _) => Request::Code(code),
        (None, error) => Request::Refused(error.unwrap_or_else(|| "no".into())),
    }
}

fn reply(stream: &mut TcpStream, status: u16, text: &str) {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Calenbear</title>\
         <body style=\"font:16px -apple-system,sans-serif;padding:40px\">{text}</body>"
    );
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        _ => "Not Found",
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\n\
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

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = "s3cret";

    #[test]
    fn only_an_answer_with_this_sign_ins_state_ends_the_wait() {
        assert_eq!(
            judge_request("GET /?code=abc&state=s3cret HTTP/1.1\r\n", STATE),
            Request::Code("abc".into())
        );
        assert_eq!(
            judge_request("GET /?error=access_denied&state=s3cret HTTP/1.1", STATE),
            Request::Refused("access_denied".into())
        );
        // Another page's <img src="http://127.0.0.1:port/?error=1">.
        assert_eq!(
            judge_request("GET /?error=1 HTTP/1.1", STATE),
            Request::WrongState
        );
        assert_eq!(
            judge_request("GET /?code=x&state=guess HTTP/1.1", STATE),
            Request::WrongState
        );
        assert_eq!(
            judge_request("GET /favicon.ico HTTP/1.1", STATE),
            Request::Other
        );
        assert_eq!(judge_request("", STATE), Request::Other);
    }

    #[test]
    fn bad_connections_are_turned_away_and_the_wait_goes_on() {
        let client = ClientFile {
            label: None,
            client_id: "id".into(),
            client_secret: "secret".into(),
        };
        let pending = start_sign_in(&client, None).unwrap();
        let address = pending.listener.local_addr().unwrap();
        let state = pending.state.clone();
        let cancelled = AtomicBool::new(false);
        let sender = std::thread::spawn(move || {
            let send = |bytes: &[u8]| {
                let mut stream = TcpStream::connect(address).unwrap();
                let _ = stream.write_all(bytes);
                let _ = stream.flush();
                let mut answer = String::new();
                let _ = stream.read_to_string(&mut answer);
                answer
            };
            // Sends, then says it's done sending.
            let send_and_close = |bytes: &[u8]| {
                let mut stream = TcpStream::connect(address).unwrap();
                let _ = stream.write_all(bytes);
                let _ = stream.shutdown(std::net::Shutdown::Write);
                let mut answer = String::new();
                let _ = stream.read_to_string(&mut answer);
                answer
            };
            // Not UTF-8, then a wrong state, then too long a request, then
            // one cut off before its headers end: none of them answered
            // with a code.
            assert_eq!(send(b"\xff\xfe\r\n\r\n"), "");
            assert!(send(b"GET /?error=1 HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 400"));
            let long = format!("GET /?x={} HTTP/1.1\r\n\r\n", "a".repeat(100_000));
            assert_eq!(send(long.as_bytes()), "");
            let cut = format!("GET /?code=cut&state={state} HTTP/1.1\r\nHost: x\r\n");
            assert_eq!(send_and_close(cut.as_bytes()), "");
            // The browser's real request, headers and all.
            send(
                format!(
                    "GET /?code=good&state={state} HTTP/1.1\r\nHost: 127.0.0.1\r\n\
                     Cookie: {}\r\n\r\n",
                    "c".repeat(10_000)
                )
                .as_bytes(),
            )
        });
        let (code, mut browser) = pending
            .wait_for_code(Duration::from_secs(20), &cancelled)
            .unwrap();
        assert_eq!(code, "good");
        // The browser hears nothing until the code's been used.
        reply(&mut browser, 200, "done");
        drop(browser);
        assert!(sender.join().unwrap().starts_with("HTTP/1.1 200"));
    }

    #[test]
    fn a_connection_trickling_its_request_cant_outlast_the_wait() {
        let client = ClientFile {
            label: None,
            client_id: "id".into(),
            client_secret: "secret".into(),
        };
        let pending = start_sign_in(&client, None).unwrap();
        let address = pending.listener.local_addr().unwrap();
        let _trickler = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            for _ in 0..100 {
                if stream.write_all(b"G").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let started = Instant::now();
        let waited = pending.wait_for_code(Duration::from_millis(800), &AtomicBool::new(false));
        assert!(waited.is_err());
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_cancelled_sign_in_stops_waiting() {
        let client = ClientFile {
            label: None,
            client_id: "id".into(),
            client_secret: "secret".into(),
        };
        let pending = start_sign_in(&client, None).unwrap();
        let cancelled = AtomicBool::new(true);
        assert!(pending
            .wait_for_code(Duration::from_secs(20), &cancelled)
            .is_err());
    }
}
