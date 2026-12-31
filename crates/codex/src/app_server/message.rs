use std::borrow::Cow;

use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;

/// One JSON-RPC message from the server. Its content is not parsed yet: most messages
/// concern nobody, and some are megabytes long.
#[derive(Debug)]
pub enum Message<'a> {
    Response {
        id: u64,
        result: Result<&'a RawValue, ErrorBody>,
    },
    /// The server asks us something and waits for the answer.
    Request {
        id: Value,
        method: Cow<'a, str>,
    },
    Notification {
        method: Cow<'a, str>,
        params: &'a RawValue,
    },
}

#[derive(Debug, Deserialize)]
pub struct ErrorBody {
    #[serde(default)]
    pub message: String,
}

#[derive(Deserialize)]
struct Fields<'a> {
    id: Option<Value>,
    #[serde(borrow)]
    method: Option<Cow<'a, str>>,
    #[serde(borrow)]
    params: Option<&'a RawValue>,
    #[serde(borrow)]
    result: Option<&'a RawValue>,
    error: Option<ErrorBody>,
}

impl<'a> Message<'a> {
    pub fn parse(json: &'a str) -> Option<Self> {
        let Fields { id, method, params, result, error } = serde_json::from_str(json).ok()?;
        match (method, id) {
            (Some(method), Some(id)) => Some(Self::Request { id, method }),
            (Some(method), None) => Some(Self::Notification { method, params: params.unwrap_or(RawValue::NULL) }),
            // All ids we hand out are numbers.
            (None, Some(id)) => {
                let result = error.map_or(Ok(result.unwrap_or(RawValue::NULL)), Err);
                Some(Self::Response { id: id.as_u64()?, result })
            }
            (None, None) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_id_without_a_method_is_a_response() {
        let message = Message::parse(r#"{"id": 3, "result": {"ok": true}}"#);
        let Some(Message::Response { id: 3, result: Ok(result) }) = message else { panic!("{message:?}") };
        assert_eq!(result.get(), r#"{"ok": true}"#);
    }

    #[test]
    fn a_response_can_be_an_error_or_empty() {
        let message = Message::parse(r#"{"id": 6, "error": {"code": -32600, "message": "archived"}}"#);
        let Some(Message::Response { id: 6, result: Err(error) }) = message else { panic!("{message:?}") };
        assert_eq!(error.message, "archived");
        assert!(matches!(Message::parse(r#"{"id": 7}"#), Some(Message::Response { id: 7, result: Ok(_) })));
    }

    #[test]
    fn a_method_with_an_id_is_a_request_whatever_the_id_is() {
        for (json, expected) in [
            (r#"{"id": 7, "method": "item/commandExecution/requestApproval", "params": {}}"#, json!(7)),
            (r#"{"id": "req-1", "method": "item/commandExecution/requestApproval"}"#, json!("req-1")),
        ] {
            let message = Message::parse(json);
            let Some(Message::Request { id, method }) = message else { panic!("{message:?}") };
            assert_eq!(id, expected);
            assert_eq!(method, "item/commandExecution/requestApproval");
        }
    }

    #[test]
    fn a_method_without_an_id_is_a_notification() {
        let message = Message::parse(r#"{"method": "item/agentMessage/delta", "params": {"delta": "hi"}}"#);
        let Some(Message::Notification { method, params }) = message else { panic!("{message:?}") };
        assert_eq!(method, "item/agentMessage/delta");
        assert_eq!(params.get(), r#"{"delta": "hi"}"#);
    }

    #[test]
    fn anything_else_is_ignored() {
        for json in [r#"{"foo": 1}"#, r#"{"id": "not ours", "result": 1}"#, "[]", "garbage", ""] {
            assert!(Message::parse(json).is_none(), "{json}");
        }
    }
}
