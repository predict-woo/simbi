use std::error::Error;
use std::iter;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::multipart::{Form, Part};
use serde::Deserialize;

use crate::Installation;
use crate::app_server::AppServer;
use crate::installation::Credentials;

const ENDPOINT: &str = "https://chatgpt.com/backend-api/transcribe";

/// The endpoint belongs to Codex Desktop, so requests look like its own.
const ORIGINATOR: &str = "Codex Desktop";
const USER_AGENT: &str = "Codex Desktop/26.707.72221 (Mac OS; arm64)";

const CONNECT_LIMIT: Duration = Duration::from_secs(20);

/// How long the server may take to answer.
const ANSWER_LIMIT: Duration = Duration::from_secs(60);

/// The slowest upload that is still waited for, in bytes per second. Minutes of audio
/// can take longer than [`ANSWER_LIMIT`] on a poor connection.
const SLOWEST_UPLOAD: f64 = 16_000.0;

/// Turns recorded audio into text through ChatGPT's own transcription endpoint, with
/// the sign-in of ChatGPT.app. Clones share their connections.
#[derive(Clone, Debug)]
pub struct TranscriptionClient {
    installation: Installation,
    server: AppServer,
    http: reqwest::Client,
    endpoint: String,
}

/// Why a piece of audio has no text yet, split by what the caller can do about it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TranscriptionError {
    /// There is no ChatGPT sign-in. Wait until the user signs in.
    #[error("not signed in to ChatGPT")]
    SignedOut,
    /// ChatGPT no longer accepts the sign-in, and renewing it didn't help. Wait until
    /// the user signs in again.
    #[error("ChatGPT rejected the sign-in (HTTP {status})")]
    SignInRejected { status: u16 },
    /// Offline, or the connection dropped. Wait and try again.
    #[error("ChatGPT can't be reached: {0}")]
    Unreachable(String),
    /// The account used up its share for now. Wait and try again.
    #[error("ChatGPT asks to wait: {0}")]
    RateLimited(String),
    /// The server failed or took too long. Usually an outage, but one piece of audio
    /// can cause it too, so give up on it after a while.
    #[error("ChatGPT's server failed: {0}")]
    ServerFailed(String),
    /// The server turned this piece of audio down. Others may still work.
    #[error("ChatGPT turned the audio down: {0}")]
    TurnedDown(String),
    /// The server accepted the audio but its answer holds no text field.
    #[error("ChatGPT's answer can't be read")]
    UnreadableAnswer,
}

impl TranscriptionClient {
    /// `server` renews an expired sign-in.
    pub fn new(installation: Installation, server: AppServer) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(CONNECT_LIMIT)
            .build()
            .expect("the settings above are valid");
        Self { installation, server, http, endpoint: ENDPOINT.to_owned() }
    }

    /// The text of one WebM/Opus file. Empty when nothing was said.
    ///
    /// This is a single attempt, and longer retries are up to the caller. Only an
    /// expired sign-in is renewed and the upload repeated once.
    pub async fn transcribe(&self, webm: Vec<u8>) -> Result<String, TranscriptionError> {
        let credentials = self.installation.credentials().ok_or(TranscriptionError::SignedOut)?;
        match self.upload(webm.clone(), &credentials).await {
            Err(TranscriptionError::SignInRejected { status: 401 }) => {
                let renewed = self.renewed(&credentials).await;
                self.upload(webm, &renewed.ok_or(TranscriptionError::SignInRejected { status: 401 })?).await
            }
            result => result,
        }
    }

    /// Different credentials than the `expired` ones. Access tokens last for days, and
    /// only Codex renews them: without this, a Mac where ChatGPT wasn't opened for a
    /// while could never transcribe again.
    async fn renewed(&self, expired: &Credentials) -> Option<Credentials> {
        let current = || self.installation.credentials().filter(|current| current != expired);
        if let Some(renewed) = current() {
            // Another upload was faster.
            return Some(renewed);
        }
        if let Err(error) = self.server.refresh_credentials().await {
            tracing::warn!("renewing the ChatGPT sign-in failed: {error}");
        }
        current()
    }

    async fn upload(&self, webm: Vec<u8>, credentials: &Credentials) -> Result<String, TranscriptionError> {
        #[derive(Deserialize)]
        struct Answer {
            text: String,
        }

        let limit = ANSWER_LIMIT + Duration::from_secs_f64(webm.len() as f64 / SLOWEST_UPLOAD);
        let file = Part::bytes(webm).file_name("codex.webm").mime_str("audio/webm;codecs=opus");
        let form = Form::new().part("file", file.expect("it is a valid media type"));
        let response = self
            .http
            .post(&self.endpoint)
            .bearer_auth(&credentials.access_token)
            .header("ChatGPT-Account-Id", &credentials.account_id)
            .header("originator", ORIGINATOR)
            .multipart(form)
            .timeout(limit)
            .send()
            .await?;
        let status = response.status();
        let body = response.bytes().await?;
        if let Some(error) = TranscriptionError::for_status(status, &body) {
            return Err(error);
        }
        let Answer { text } = serde_json::from_slice(&body).map_err(|_| TranscriptionError::UnreadableAnswer)?;
        Ok(text)
    }
}

impl TranscriptionError {
    /// `None` for success.
    fn for_status(status: StatusCode, body: &[u8]) -> Option<Self> {
        let answer = || {
            let body: String = String::from_utf8_lossy(body).chars().take(200).collect();
            format!("HTTP {} {body}", status.as_u16())
        };
        match status.as_u16() {
            200 => None,
            status @ (401 | 403) => Some(Self::SignInRejected { status }),
            429 => Some(Self::RateLimited(answer())),
            408 | 500..=599 => Some(Self::ServerFailed(answer())),
            _ => Some(Self::TurnedDown(answer())),
        }
    }
}

impl From<reqwest::Error> for TranscriptionError {
    fn from(error: reqwest::Error) -> Self {
        // The message itself only says that sending failed.
        let causes = iter::successors(Some(&error as &dyn Error), |error| (*error).source());
        let message = causes.map(ToString::to_string).collect::<Vec<_>>().join(": ");
        // A network that swallows everything is no fault of the server.
        if error.is_timeout() && !error.is_connect() { Self::ServerFailed(message) } else { Self::Unreachable(message) }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tokio::net::TcpListener;
    use wiremock::matchers::{header, method};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::testing::{FakeServer, TemporaryInstallation};

    struct Fixture {
        client: TranscriptionClient,
        installation: Arc<TemporaryInstallation>,
        codex: FakeServer,
    }

    impl Fixture {
        fn new(endpoint: &str) -> Self {
            let installation = Arc::new(TemporaryInstallation::empty());
            let (server, codex) = FakeServer::start();
            let mut client = TranscriptionClient::new(Installation::clone(&installation), server);
            client.endpoint = endpoint.to_owned();
            Self { client, installation, codex }
        }

        async fn transcribe(&self) -> Result<String, TranscriptionError> {
            self.client.transcribe(b"webm".to_vec()).await
        }
    }

    /// Answers uploads that carry `token`.
    async fn answer(chatgpt: &MockServer, token: &str, answer: ResponseTemplate) {
        let token = header("Authorization", format!("Bearer {token}"));
        Mock::given(method("POST")).and(token).respond_with(answer).mount(chatgpt).await;
    }

    fn text(text: &str) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(serde_json::json!({"text": text}))
    }

    #[tokio::test]
    async fn the_upload_looks_like_one_from_codex_desktop() {
        let chatgpt = MockServer::start().await;
        answer(&chatgpt, "secret", text("hello")).await;
        let fixture = Fixture::new(&chatgpt.uri());
        fixture.installation.sign_in("secret", "acct-1");
        assert_eq!(fixture.transcribe().await.unwrap(), "hello");

        let [request] = &chatgpt.received_requests().await.unwrap()[..] else { panic!("one upload") };
        let header = |name: &str| request.headers[name].to_str().unwrap();
        assert_eq!(header("ChatGPT-Account-Id"), "acct-1");
        assert_eq!(header("originator"), "Codex Desktop");
        assert_eq!(header("User-Agent"), USER_AGENT);
        let boundary = header("Content-Type").strip_prefix("multipart/form-data; boundary=").unwrap();
        assert_eq!(
            String::from_utf8_lossy(&request.body),
            format!(
                "--{boundary}\r\n\
                 Content-Disposition: form-data; name=\"file\"; filename=\"codex.webm\"\r\n\
                 Content-Type: audio/webm;codecs=opus\r\n\r\n\
                 webm\r\n\
                 --{boundary}--\r\n"
            )
        );
    }

    #[tokio::test]
    async fn an_expired_token_is_renewed_and_the_upload_repeated() {
        let chatgpt = MockServer::start().await;
        answer(&chatgpt, "old", ResponseTemplate::new(401)).await;
        answer(&chatgpt, "new", text("hello")).await;
        let fixture = Fixture::new(&chatgpt.uri());
        fixture.installation.sign_in("old", "a");
        let installation = fixture.installation.clone();
        fixture.codex.on("account/read", move || installation.sign_in("new", "a"));
        assert_eq!(fixture.transcribe().await.unwrap(), "hello");
        assert_eq!(fixture.codex.requests("account/read"), [serde_json::json!({"refreshToken": true})]);
    }

    #[tokio::test]
    async fn a_token_that_another_upload_has_renewed_is_just_used() {
        let chatgpt = MockServer::start().await;
        answer(&chatgpt, "new", text("hello")).await;
        let fixture = Fixture::new(&chatgpt.uri());
        fixture.installation.sign_in("new", "a");
        let expired = Credentials { access_token: "old".into(), account_id: "a".into() };
        assert!(fixture.client.renewed(&expired).await.is_some_and(|renewed| renewed.access_token == "new"));
        assert!(fixture.codex.requests("account/read").is_empty());
    }

    #[tokio::test]
    async fn a_token_that_cannot_be_renewed_asks_for_a_sign_in_after_one_upload() {
        let chatgpt = MockServer::start().await;
        answer(&chatgpt, "old", ResponseTemplate::new(401)).await;
        let fixture = Fixture::new(&chatgpt.uri());
        fixture.installation.sign_in("old", "a");
        fixture.codex.refuse("account/read", 1);
        assert_eq!(fixture.transcribe().await, Err(TranscriptionError::SignInRejected { status: 401 }));
        assert_eq!(chatgpt.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn without_a_sign_in_nothing_is_sent() {
        let chatgpt = MockServer::start().await;
        let fixture = Fixture::new(&chatgpt.uri());
        assert_eq!(fixture.transcribe().await, Err(TranscriptionError::SignedOut));
        assert!(chatgpt.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn being_offline_is_told_apart_from_a_server_that_takes_too_long() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fixture = Fixture::new(&format!("http://{}", listener.local_addr().unwrap()));
        fixture.installation.sign_in("token", "a");

        // It accepts the connection, but nobody ever answers.
        let accepted = async {
            let connection = listener.accept().await.unwrap();
            tokio::time::pause();
            connection
        };
        let (result, _connection) = tokio::join!(fixture.transcribe(), accepted);
        assert!(matches!(result, Err(TranscriptionError::ServerFailed(_))), "{result:?}");
        tokio::time::resume();

        drop(listener);
        let result = fixture.transcribe().await;
        assert!(matches!(result, Err(TranscriptionError::Unreachable(_))), "{result:?}");
    }

    #[tokio::test]
    async fn an_answer_without_text_is_an_error() {
        let chatgpt = MockServer::start().await;
        answer(&chatgpt, "token", ResponseTemplate::new(200).set_body_string("{}")).await;
        let fixture = Fixture::new(&chatgpt.uri());
        fixture.installation.sign_in("token", "a");
        assert_eq!(fixture.transcribe().await, Err(TranscriptionError::UnreadableAnswer));
    }

    #[test]
    fn every_status_says_what_to_do_about_it() {
        let error = |status| TranscriptionError::for_status(StatusCode::from_u16(status).unwrap(), b"x");
        assert_eq!(error(200), None);
        assert_eq!(error(401), Some(TranscriptionError::SignInRejected { status: 401 }));
        assert_eq!(error(403), Some(TranscriptionError::SignInRejected { status: 403 }));
        assert_eq!(error(429), Some(TranscriptionError::RateLimited("HTTP 429 x".into())));
        assert_eq!(error(503), Some(TranscriptionError::ServerFailed("HTTP 503 x".into())));
        assert_eq!(error(408), Some(TranscriptionError::ServerFailed("HTTP 408 x".into())));
        assert_eq!(error(413), Some(TranscriptionError::TurnedDown("HTTP 413 x".into())));
    }
}
