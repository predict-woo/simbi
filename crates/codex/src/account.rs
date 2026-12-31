use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::Deserialize;
use serde_json::json;

use crate::app_server::{AppServer, AppServerError};

/// Who is signed in to Codex and how much they have left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AccountStatus {
    pub account: Option<Account>,
    /// Codex's own limits first, then those of single models by name.
    pub limits: Vec<UsageLimit>,
    /// How often the user can still reset their limits early.
    pub resets_available: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub email: Option<String>,
    /// Such as "plus" or "pro".
    pub plan_type: Option<String>,
}

/// How much of a limit is used up in one of its time windows. A limit usually has two.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageLimit {
    /// What it limits: "Codex", or the name of a model.
    pub name: String,
    pub used_percent: f64,
    pub window_minutes: Option<u32>,
    pub resets_at: Option<Timestamp>,
}

impl UsageLimit {
    /// The length of the window: "weekly" or, for example, "5-hour".
    pub fn window(&self) -> Option<String> {
        self.window_minutes.map(|minutes| match minutes {
            10_080 => "weekly".to_owned(),
            minutes => format!("{}-hour", minutes / 60),
        })
    }
}

impl AppServer {
    pub async fn account_status(&self) -> Result<AccountStatus, AppServerError> {
        let account = self.account().await?;
        let answer: LimitsAnswer = self.request("account/rateLimits/read", json!({})).await?;
        let (limits, resets_available) = answer.into_parts();
        Ok(AccountStatus { account, limits, resets_available })
    }

    pub async fn account(&self) -> Result<Option<Account>, AppServerError> {
        #[derive(Deserialize)]
        struct Answer {
            account: Option<Account>,
        }

        let Answer { account } = self.request("account/read", json!({})).await?;
        Ok(account)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LimitsAnswer {
    /// Only Codex's own limit.
    rate_limits: Option<Limit>,
    /// That one and all others. Older versions don't have it.
    rate_limits_by_limit_id: Option<BTreeMap<String, Limit>>,
    rate_limit_reset_credits: Option<ResetCredits>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Limit {
    limit_id: Option<String>,
    limit_name: Option<String>,
    primary: Option<Window>,
    secondary: Option<Window>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    used_percent: f64,
    window_duration_mins: Option<u32>,
    /// In seconds since 1970.
    resets_at: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResetCredits {
    #[serde(default)]
    available_count: u32,
}

impl LimitsAnswer {
    fn into_parts(self) -> (Vec<UsageLimit>, u32) {
        const CODEX: &str = "codex";

        let limits = match self.rate_limits_by_limit_id {
            Some(limits) => limits.into_values().collect(),
            None => Vec::from_iter(self.rate_limits),
        };
        let mut windows: Vec<(bool, UsageLimit)> = limits
            .into_iter()
            .filter_map(|limit| Some((limit.limit_id?, limit.limit_name, [limit.primary, limit.secondary])))
            .flat_map(|(id, name, windows)| {
                let is_codex = id == CODEX;
                let name = name.unwrap_or(if is_codex { "Codex".to_owned() } else { id });
                windows.into_iter().flatten().map(move |window| (is_codex, window.into_limit(name.clone())))
            })
            .collect();
        windows.sort_by(|(a_is_codex, a), (b_is_codex, b)| {
            (b_is_codex, &a.name, a.window_minutes).cmp(&(a_is_codex, &b.name, b.window_minutes))
        });
        let resets = self.rate_limit_reset_credits.map_or(0, |credits| credits.available_count);
        (windows.into_iter().map(|(_, limit)| limit).collect(), resets)
    }
}

impl Window {
    fn into_limit(self, name: String) -> UsageLimit {
        UsageLimit {
            name,
            used_percent: self.used_percent,
            window_minutes: self.window_duration_mins,
            resets_at: self.resets_at.and_then(|seconds| Timestamp::from_second(seconds).ok()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakeServer;

    #[tokio::test]
    async fn the_status_is_the_account_and_all_its_limits() {
        // As a live server answered.
        let (server, fake) = FakeServer::start();
        fake.answer(
            "account/read",
            json!({
                "account": {"type": "chatgpt", "email": "me@example.com", "planType": "pro"},
                "requiresOpenaiAuth": true,
            }),
        );
        let codex = json!({
            "limitId": "codex", "limitName": null,
            "primary": {"usedPercent": 2, "windowDurationMins": 10080, "resetsAt": 1_787_024_413},
            "secondary": null,
        });
        fake.answer(
            "account/rateLimits/read",
            json!({
                "rateLimits": codex,
                "rateLimitsByLimitId": {
                    "bengalfox": {
                        "limitId": "bengalfox", "limitName": "A model of its own",
                        "primary": {"usedPercent": 37.5, "windowDurationMins": 300, "resetsAt": 1_787_076_173},
                    },
                    "codex": codex,
                },
                "rateLimitResetCredits": {"availableCount": 1, "credits": []},
            }),
        );
        let limit = |name: &str, used_percent, minutes, resets_at| UsageLimit {
            name: name.into(),
            used_percent,
            window_minutes: Some(minutes),
            resets_at: Some(Timestamp::from_second(resets_at).unwrap()),
        };
        assert_eq!(
            server.account_status().await.unwrap(),
            AccountStatus {
                account: Some(Account { email: Some("me@example.com".into()), plan_type: Some("pro".into()) }),
                limits: vec![
                    limit("Codex", 2.0, 10_080, 1_787_024_413),
                    limit("A model of its own", 37.5, 300, 1_787_076_173),
                ],
                resets_available: 1,
            }
        );
    }

    fn limits(answer: serde_json::Value) -> (Vec<UsageLimit>, u32) {
        serde_json::from_value::<LimitsAnswer>(answer).unwrap().into_parts()
    }

    #[test]
    fn older_servers_only_name_codex_own_limit_and_its_shorter_window_comes_first() {
        let (limits, resets) = limits(json!({"rateLimits": {
            "limitId": "codex", "limitName": null,
            "primary": {"usedPercent": 97, "windowDurationMins": 10080, "resetsAt": 2},
            "secondary": {"usedPercent": 10, "windowDurationMins": 300, "resetsAt": 1},
        }}));
        let windows: Vec<_> = limits.iter().map(|limit| (limit.window().unwrap(), limit.used_percent)).collect();
        assert_eq!(windows, [("5-hour".to_owned(), 10.0), ("weekly".to_owned(), 97.0)]);
        assert_eq!(resets, 0);
    }

    #[tokio::test]
    async fn missing_parts_are_left_out() {
        let (server, _fake) = FakeServer::start();
        assert_eq!(server.account_status().await.unwrap(), AccountStatus::default());
        assert_eq!(limits(json!({"rateLimits": {"limitId": "codex"}})), (vec![], 0));
    }

    #[test]
    fn windows_are_named_by_their_length() {
        let window = |window_minutes| {
            UsageLimit { name: "x".into(), used_percent: 0.0, window_minutes, resets_at: None }.window()
        };
        assert_eq!(window(Some(10_080)).as_deref(), Some("weekly"));
        assert_eq!(window(Some(300)).as_deref(), Some("5-hour"));
        assert_eq!(window(Some(120)).as_deref(), Some("2-hour"));
        assert_eq!(window(None), None);
    }
}
