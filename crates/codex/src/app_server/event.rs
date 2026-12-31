use serde::Deserialize;
use serde_json::value::RawValue;

/// Something that happened on the server, in any thread: those of Simbi's jobs, and
/// those the user takes part in from a viewer terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerEvent {
    TurnStarted {
        thread: String,
        turn: Option<String>,
    },
    TurnEnded {
        thread: String,
        turn: Option<String>,
        /// Why it didn't run to its end: a usage limit, no network, or someone stopped
        /// it. `None` when it did.
        failure: Option<String>,
    },
    /// The agent said something. At the end of a turn it is its reply.
    AgentMessage {
        thread: String,
        text: String,
    },
    /// The server is gone, and with it every turn that was running. The next request
    /// starts a new one.
    ConnectionLost,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurnParams {
    thread_id: String,
    turn: Option<Turn>,
}

#[derive(Default, Deserialize)]
struct Turn {
    id: Option<String>,
    status: Option<String>,
    error: Option<TurnError>,
}

#[derive(Deserialize)]
struct TurnError {
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemParams {
    thread_id: String,
    item: Item,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Item {
    AgentMessage {
        text: String,
    },
    #[serde(other)]
    Other,
}

impl ServerEvent {
    /// `None` for the many notifications that no job needs.
    pub(super) fn parse(method: &str, params: &RawValue) -> Option<Self> {
        match method {
            "turn/started" => {
                let TurnParams { thread_id, turn } = parse(method, params)?;
                Some(Self::TurnStarted { thread: thread_id, turn: turn.and_then(|turn| turn.id) })
            }
            "turn/completed" => {
                let TurnParams { thread_id, turn } = parse(method, params)?;
                let Turn { id, status, error } = turn.unwrap_or_default();
                let failure = status
                    .filter(|status| status != "completed")
                    .map(|status| error.map_or(status, |error| error.message));
                Some(Self::TurnEnded { thread: thread_id, turn: id, failure })
            }
            "item/completed" => match parse(method, params)? {
                ItemParams { thread_id, item: Item::AgentMessage { text } } => {
                    Some(Self::AgentMessage { thread: thread_id, text })
                }
                ItemParams { item: Item::Other, .. } => None,
            },
            _ => None,
        }
    }
}

fn parse<'a, T: Deserialize<'a>>(method: &str, params: &'a RawValue) -> Option<T> {
    serde_json::from_str(params.get())
        .inspect_err(|error| tracing::warn!("Codex sent a {method} that can't be read: {error}"))
        .ok()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn event(method: &str, params: &Value) -> Option<ServerEvent> {
        ServerEvent::parse(method, &serde_json::value::to_raw_value(params).unwrap())
    }

    #[test]
    fn a_turn_ends_with_or_without_a_failure() {
        let ended = |turn: Value| match event("turn/completed", &json!({"threadId": "t", "turn": turn})) {
            Some(ServerEvent::TurnEnded { thread, turn, failure }) => {
                assert_eq!(thread, "t");
                (turn, failure)
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(ended(json!({"id": "1", "status": "completed", "error": null})), (Some("1".into()), None));
        let failed = json!({"id": "1", "status": "failed", "error": {"message": "usage limit reached"}});
        assert_eq!(ended(failed), (Some("1".into()), Some("usage limit reached".into())));
        let interrupted = json!({"id": "1", "status": "interrupted"});
        assert_eq!(ended(interrupted), (Some("1".into()), Some("interrupted".into())));
        assert_eq!(ended(Value::Null), (None, None));
    }

    #[test]
    fn a_started_turn_has_an_id() {
        assert_eq!(
            event("turn/started", &json!({"threadId": "t", "turn": {"id": "1", "status": "inProgress"}})),
            Some(ServerEvent::TurnStarted { thread: "t".into(), turn: Some("1".into()) })
        );
    }

    #[test]
    fn of_all_items_only_the_agents_messages_matter() {
        let item = |item: Value| event("item/completed", &json!({"threadId": "t", "item": item}));
        assert_eq!(
            item(json!({"id": "i1", "type": "agentMessage", "text": "DONE"})),
            Some(ServerEvent::AgentMessage { thread: "t".into(), text: "DONE".into() })
        );
        assert_eq!(item(json!({"id": "i2", "type": "reasoning", "text": "hmm"})), None);
    }

    #[test]
    fn other_and_broken_notifications_are_ignored() {
        assert_eq!(event("item/agentMessage/delta", &json!({"threadId": "t", "delta": "h"})), None);
        assert_eq!(event("turn/completed", &json!("junk")), None);
        assert_eq!(event("item/completed", &json!({"threadId": "t"})), None);
    }
}
