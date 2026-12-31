//! The client against a stand-in for `codex app-server`: a websocket server in this
//! process, and a script in place of the binary that prints its address the way the real
//! one does. Being real connections, they need real time. None of them waits for any.

use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, watch};
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message as Frame;

use super::{AppServer, AppServerError, ServerEvent};
use crate::Installation;
use crate::testing::TemporaryInstallation;

struct StandIn {
    installation: Arc<TemporaryInstallation>,
    /// Everything it was sent.
    received: watch::Receiver<Vec<Value>>,
    commands: broadcast::Sender<Order>,
}

/// What a test has the stand-in do on every open connection.
#[derive(Clone)]
enum Order {
    Say(Value),
    HangUp,
}

/// Requests for it stay unanswered.
const IGNORED: &str = "hang";

impl StandIn {
    async fn start() -> Self {
        let installation = Arc::new(TemporaryInstallation::empty());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        installation.install(&format!(
            "echo 'codex app-server (WebSockets)' >&2\n\
             echo '  listening on: ws://127.0.0.1:{port}' >&2\n\
             exec sleep 60"
        ));
        let (requests, received) = watch::channel(Vec::new());
        let (commands, _) = broadcast::channel(8);
        let requests = Arc::new(requests);
        let (home, orders) = (installation.clone(), commands.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (home, requests, mut orders) = (home.clone(), requests.clone(), orders.subscribe());
                tokio::spawn(async move {
                    let mut socket = accept_async(stream).await.unwrap();
                    loop {
                        let reply = tokio::select! {
                            frame = socket.next() => {
                                let Some(Ok(frame)) = frame else { return };
                                let Ok(message) = serde_json::from_str::<Value>(frame.to_text().unwrap()) else { continue };
                                requests.send_modify(|requests| requests.push(message.clone()));
                                answer(&message, &home)
                            }
                            order = orders.recv() => match order.unwrap() {
                                Order::Say(message) => Some(message),
                                Order::HangUp => return,
                            },
                        };
                        if let Some(reply) = reply {
                            // The client may be gone.
                            _ = socket.send(Frame::text(reply.to_string())).await;
                        }
                    }
                });
            }
        });
        Self { installation, received, commands }
    }

    async fn signed_in() -> Self {
        let server = Self::start().await;
        server.installation.sign_in("token", "a");
        server
    }

    fn client(&self) -> AppServer {
        AppServer::new(Installation::clone(&self.installation), "1.2.3")
    }

    fn order(&self, order: Order) {
        assert!(self.commands.send(order).is_ok(), "nobody is connected");
    }

    fn received(&self, method: &str) -> Vec<Value> {
        self.received.borrow().iter().filter(|message| message["method"] == method).cloned().collect()
    }

    async fn asked(&self, method: &str) {
        let asked = |messages: &Vec<Value>| messages.iter().any(|message| message["method"] == method);
        self.received.clone().wait_for(asked).await.unwrap();
    }
}

fn answer(message: &Value, installation: &TemporaryInstallation) -> Option<Value> {
    let id = message.get("id")?;
    let result = match message["method"].as_str()? {
        IGNORED => return None,
        "account/read" => {
            let account = installation.credentials().map(|_| json!({"type": "chatgpt"}));
            json!({"account": account, "requiresOpenaiAuth": true})
        }
        "refuse" => return Some(json!({"id": id, "error": {"code": -32600, "message": "archived"}})),
        // As much as resuming a long thread can bring, and more than websocket clients
        // accept by default.
        "large" => json!({"text": "x".repeat(17 * 1024 * 1024)}),
        _ => json!({}),
    };
    Some(json!({"id": id, "result": result}))
}

#[tokio::test]
async fn requests_that_come_together_share_one_server() {
    let server = StandIn::signed_in().await;
    let client = server.client();
    let other = client.clone();
    let (first, second) = tokio::join!(client.tell("one", json!({})), other.tell("two", json!({})));
    first.unwrap();
    second.unwrap();
    let introductions = server.received("initialize");
    assert_eq!(introductions.len(), 1);
    assert_eq!(
        introductions[0]["params"],
        json!({"clientInfo": {"name": "simbi", "title": "Simbi", "version": "1.2.3"}})
    );
    assert_eq!(server.received("initialized").len(), 1);
}

#[tokio::test]
async fn viewers_connect_to_the_same_server() {
    let server = StandIn::signed_in().await;
    let address = server.client().address().await.unwrap();
    let (_socket, _) = tokio_tungstenite::connect_async(address).await.unwrap();
}

#[tokio::test]
async fn a_server_that_started_while_signed_out_is_not_kept() {
    let server = StandIn::start().await;
    let client = server.client();
    assert_eq!(client.tell("one", json!({})).await, Err(AppServerError::SignedOut));
    server.installation.sign_in("token", "a");
    client.tell("one", json!({})).await.unwrap();
    assert_eq!(server.received("one").len(), 1);
}

#[tokio::test]
async fn without_the_app_requests_fail_until_it_is_installed() {
    let installation = TemporaryInstallation::empty();
    let client = AppServer::new(installation.clone(), "1.2.3");
    assert_eq!(client.tell("one", json!({})).await, Err(AppServerError::NotInstalled));
    installation.install("echo 'error: out of order' >&2");
    let error = client.tell("one", json!({})).await.unwrap_err();
    assert!(matches!(&error, AppServerError::NotStarted(_)), "{error}");
}

#[tokio::test]
async fn another_account_gets_another_server_but_a_login_file_being_rewritten_does_not() {
    let server = StandIn::signed_in().await;
    let client = server.client();
    client.tell("one", json!({})).await.unwrap();

    server.installation.write_auth("");
    client.tell("two", json!({})).await.unwrap();
    assert_eq!(server.received("initialize").len(), 1);

    let mut events = client.events();
    server.installation.sign_in("token", "b");
    client.tell("three", json!({})).await.unwrap();
    assert_eq!(server.received("initialize").len(), 2);
    assert_eq!(events.recv().await, Some(ServerEvent::ConnectionLost), "the old one's turns are gone");
}

#[tokio::test]
async fn a_lost_connection_fails_open_requests_tells_everyone_and_is_recovered_from() {
    let server = StandIn::signed_in().await;
    let client = server.client();
    let mut events = client.events();
    let (hanging, ()) = tokio::join!(client.tell(IGNORED, json!({})), async {
        server.asked(IGNORED).await;
        server.order(Order::HangUp);
    });
    assert_eq!(hanging, Err(AppServerError::ConnectionLost));
    assert_eq!(events.recv().await, Some(ServerEvent::ConnectionLost));

    client.tell("after", json!({})).await.unwrap();
    assert_eq!(server.received("after").len(), 1);
}

#[tokio::test]
async fn an_unanswered_request_times_out_and_the_server_stays() {
    let server = StandIn::signed_in().await;
    let client = server.client();
    client.tell("one", json!({})).await.unwrap();
    let (hanging, ()) = tokio::join!(client.tell(IGNORED, json!({})), async {
        server.asked(IGNORED).await;
        tokio::time::pause();
    });
    assert_eq!(hanging, Err(AppServerError::TimedOut { method: IGNORED }));
    tokio::time::resume();
    client.tell("two", json!({})).await.unwrap();
    assert_eq!(server.received("initialize").len(), 1);
}

#[tokio::test]
async fn answers_can_be_refusals_or_very_long() {
    let server = StandIn::signed_in().await;
    let client = server.client();
    let refused = client.tell("refuse", json!({})).await;
    assert_eq!(refused, Err(AppServerError::Refused { method: "refuse", message: "archived".into() }));
    client.tell("large", json!({})).await.unwrap();
    let unexpected = client.request::<String>("one", json!({})).await;
    assert_eq!(unexpected, Err(AppServerError::UnexpectedAnswer { method: "one" }));
}

#[tokio::test]
async fn events_reach_everyone_who_listens() {
    let server = StandIn::signed_in().await;
    let client = server.client();
    let (mut first, mut second) = (client.events(), client.events());
    client.tell("one", json!({})).await.unwrap();
    server.order(Order::Say(json!({"method": "hook/started", "params": {}})));
    server.order(Order::Say(json!({
        "method": "item/completed",
        "params": {"threadId": "t", "item": {"type": "agentMessage", "text": "hi"}},
    })));
    let message = Some(ServerEvent::AgentMessage { thread: "t".into(), text: "hi".into() });
    assert_eq!(first.recv().await, message);
    assert_eq!(second.recv().await, message);
}

#[tokio::test]
async fn a_question_from_the_server_gets_an_answer_because_it_waits_for_one() {
    let server = StandIn::signed_in().await;
    let client = server.client();
    client.tell("one", json!({})).await.unwrap();
    server.order(Order::Say(json!({"id": "req-1", "method": "item/fileChange/requestApproval", "params": {}})));
    let answered = |messages: &Vec<Value>| messages.iter().any(|message| message["id"] == "req-1");
    let messages = server.received.clone().wait_for(answered).await.unwrap().clone();
    let answer = messages.iter().find(|message| message["id"] == "req-1").unwrap();
    assert_eq!(answer["error"]["code"], -32601);
}

#[tokio::test]
async fn only_refreshing_the_credentials_asks_codex_to_renew_them() {
    let server = StandIn::signed_in().await;
    server.client().refresh_credentials().await.unwrap();
    let asked: Vec<_> = server.received("account/read").iter().map(|read| read["params"].clone()).collect();
    assert_eq!(asked, [json!({"refreshToken": false}), json!({"refreshToken": true})]);
}

#[tokio::test]
async fn a_thread_is_archived_when_nobody_holds_it_any_more() {
    let server = StandIn::signed_in().await;
    let client = server.client();
    let (job, viewer) = (client.hold("thread-1"), client.hold("thread-1"));
    drop(job);
    client.tell("one", json!({})).await.unwrap();
    assert!(server.received("thread/archive").is_empty());
    drop(viewer);
    client.tell("two", json!({})).await.unwrap();
    assert_eq!(server.received("thread/archive")[0]["params"], json!({"threadId": "thread-1"}));

    drop(client.hold("thread-1"));
    server.asked("thread/archive").await;
    client.tell("three", json!({})).await.unwrap();
    assert_eq!(server.received("thread/archive").len(), 2, "it can be opened again later");
}
