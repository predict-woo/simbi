use serde::Deserialize;
use serde_json::json;
use simbi_core::ModelChoice;

use crate::app_server::AppServer;

/// A model the user can choose for a job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    /// How hard it can be told to think. Empty when Codex doesn't say.
    pub efforts: Vec<Effort>,
    pub default_effort: Option<String>,
    /// Codex uses it when no other is chosen.
    pub is_default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Effort {
    #[serde(rename = "reasoningEffort")]
    pub id: String,
    pub description: Option<String>,
}

impl AppServer {
    /// The models to choose from. Empty when Codex can't be reached: its defaults still
    /// work then, there is just nothing to choose.
    pub async fn models(&self) -> Vec<Model> {
        match self.request::<Answer>("model/list", json!({})).await {
            Ok(answer) => answer.into_models(),
            Err(error) => {
                tracing::warn!("fetching the list of models failed: {error}");
                Vec::new()
            }
        }
    }
}

/// The efforts to offer when the model `chosen` is, or when none is.
pub fn efforts_for<'a>(chosen: Option<&str>, models: &'a [Model]) -> &'a [Effort] {
    let model = models.iter().find(|model| chosen.map_or(model.is_default, |chosen| model.id == chosen));
    model.map_or(&[], |model| &model.efforts)
}

/// What agents start out with on the user's plan, such as "plus": good enough for the job
/// without using the plan up. `None` when the account doesn't have that model, because every
/// agent would fail with it.
pub fn suggested_choice(plan: Option<&str>, models: &[Model]) -> Option<ModelChoice> {
    let (model, effort) = match plan.map(str::to_lowercase).as_deref() {
        Some(
            "prolite"
            | "pro"
            | "self_serve_business_usage_based"
            | "ent26"
            | "enterprise_cbp_automation"
            | "enterprise_cbp_usage_based",
        ) => ("gpt-6-sol", "high"),
        Some("plus" | "team" | "self_serve_business_prolite" | "business" | "enterprise" | "edu") => {
            ("gpt-6-luna", "high")
        }
        _ => ("gpt-6-luna", "medium"),
    };
    let is_offered = models.iter().any(|offered| offered.id == model);
    is_offered.then(|| ModelChoice { model: Some(model.into()), effort: Some(effort.into()) })
}

/// Codex has sent this list in several shapes. All of them are understood, because
/// Simbi has to work with whatever version ChatGPT.app contains.
#[derive(Deserialize)]
#[serde(untagged)]
enum Answer {
    List(Vec<Entry>),
    Object {
        #[serde(default, alias = "models", alias = "items")]
        data: Vec<Entry>,
    },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    Id(String),
    #[serde(rename_all = "camelCase")]
    Model {
        id: Option<String>,
        #[serde(alias = "slug")]
        model: Option<String>,
        #[serde(default)]
        supported_reasoning_efforts: Vec<Effort>,
        default_reasoning_effort: Option<String>,
        #[serde(default)]
        is_default: bool,
    },
    Unknown(serde::de::IgnoredAny),
}

impl Answer {
    fn into_models(self) -> Vec<Model> {
        let (Self::List(entries) | Self::Object { data: entries }) = self;
        entries.into_iter().filter_map(Entry::into_model).collect()
    }
}

impl Entry {
    fn into_model(self) -> Option<Model> {
        match self {
            Self::Id(id) => Some(Model { id, efforts: Vec::new(), default_effort: None, is_default: false }),
            Self::Model { id, model, supported_reasoning_efforts, default_reasoning_effort, is_default } => {
                Some(Model {
                    id: id.or(model)?,
                    efforts: supported_reasoning_efforts,
                    default_effort: default_reasoning_effort,
                    is_default,
                })
            }
            Self::Unknown(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::testing::FakeServer;

    fn parse(answer: Value) -> Vec<Model> {
        serde_json::from_value::<Answer>(answer).unwrap().into_models()
    }

    fn effort(id: &str, description: Option<&str>) -> Effort {
        Effort { id: id.into(), description: description.map(Into::into) }
    }

    #[test]
    fn every_shape_the_server_has_used_is_understood() {
        let ids = |answer| parse(answer).into_iter().map(|model| model.id).collect::<Vec<_>>();
        assert_eq!(ids(json!({"models": [{"id": "gpt-5.6"}, {"id": "gpt-5.6-mini"}]})), ["gpt-5.6", "gpt-5.6-mini"]);
        assert_eq!(ids(json!({"models": ["a", "b"]})), ["a", "b"]);
        assert_eq!(ids(json!(["x", {"slug": "y"}, 3, {"displayName": "no id"}])), ["x", "y"]);
        assert!(ids(json!({"nope": 1})).is_empty());
    }

    #[tokio::test]
    async fn models_come_with_their_efforts_and_the_default_one_is_marked() {
        let (server, fake) = FakeServer::start();
        // As a live server answered.
        fake.answer(
            "model/list",
            json!({"data": [
                {
                    "id": "gpt-5.6-sol", "model": "gpt-5.6-sol", "displayName": "GPT-5.6-Sol", "hidden": false,
                    "supportedReasoningEfforts": [
                        {"reasoningEffort": "low", "description": "Fast"},
                        {"reasoningEffort": "ultra", "description": "Maximum"},
                    ],
                    "defaultReasoningEffort": "low", "isDefault": true,
                },
                {"id": "gpt-5.5", "supportedReasoningEfforts": [{"reasoningEffort": "medium"}], "isDefault": false},
            ]}),
        );
        assert_eq!(
            server.models().await,
            [
                Model {
                    id: "gpt-5.6-sol".into(),
                    efforts: vec![effort("low", Some("Fast")), effort("ultra", Some("Maximum"))],
                    default_effort: Some("low".into()),
                    is_default: true,
                },
                Model {
                    id: "gpt-5.5".into(),
                    efforts: vec![effort("medium", None)],
                    default_effort: None,
                    is_default: false,
                },
            ]
        );
    }

    #[tokio::test]
    async fn without_codex_there_is_nothing_to_choose() {
        let (server, fake) = FakeServer::start();
        fake.refuse("model/list", 1);
        assert!(server.models().await.is_empty());
    }

    #[test]
    fn efforts_belong_to_the_chosen_model_or_else_to_the_default_one() {
        let model = |id: &str, efforts: &[&str], is_default| Model {
            id: id.into(),
            efforts: efforts.iter().map(|id| effort(id, None)).collect(),
            default_effort: None,
            is_default,
        };
        let models = [model("a", &["low", "high"], false), model("b", &["low"], true)];
        assert_eq!(efforts_for(Some("a"), &models), models[0].efforts);
        assert_eq!(efforts_for(None, &models), models[1].efforts);
        assert!(efforts_for(Some("unknown"), &models).is_empty());
        assert!(efforts_for(None, &[]).is_empty());
    }
}
