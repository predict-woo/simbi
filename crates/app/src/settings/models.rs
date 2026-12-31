//! Choosing a model for an agent, and how hard it thinks.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::{App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window};
use simbi_codex::{Model, efforts_for};
use simbi_core::{AgentRole, ModelChoice};

/// What Codex picks by itself.
const DEFAULT: &str = "Default";

/// Two menus side by side: the model, and the efforts that this model knows.
#[derive(IntoElement)]
pub struct ModelPicker {
    role: AgentRole,
    choice: ModelChoice,
    models: Vec<Model>,
    on_change: OnChange,
}

type OnChange = Rc<dyn Fn(ModelChoice, &mut App)>;

impl ModelPicker {
    pub fn new(
        role: AgentRole,
        choice: ModelChoice,
        models: &[Model],
        on_change: impl Fn(ModelChoice, &mut App) + 'static,
    ) -> Self {
        Self { role, choice, models: models.to_vec(), on_change: Rc::new(on_change) }
    }
}

impl RenderOnce for ModelPicker {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self { role, choice, models, on_change } = self;
        let efforts = efforts_for(choice.model.as_deref(), &models);
        let pick_model = {
            let (choice, on_change) = (choice.clone(), on_change.clone());
            move |model, cx: &mut App| on_change(ModelChoice { model, ..choice.clone() }, cx)
        };
        let pick_effort = {
            let choice = choice.clone();
            move |effort, cx: &mut App| on_change(ModelChoice { effort, ..choice.clone() }, cx)
        };
        let model_ids = models.iter().map(|model| model.id.clone()).collect();
        let effort_ids = efforts.iter().map(|effort| effort.id.clone()).collect();
        h_flex().gap_2().child(menu("model", role, choice.model, model_ids, pick_model)).child(menu(
            "effort",
            role,
            choice.effort,
            effort_ids,
            pick_effort,
        ))
    }
}

fn menu(
    kind: &'static str,
    role: AgentRole,
    chosen: Option<String>,
    offered: Vec<String>,
    on_pick: impl Fn(Option<String>, &mut App) + 'static,
) -> impl IntoElement {
    let label: SharedString = chosen.clone().unwrap_or_else(|| DEFAULT.into()).into();
    let choices = choices(chosen.as_deref(), offered);
    let on_pick = Rc::new(on_pick);
    Button::new((kind, role as usize))
        .outline()
        .small()
        .label(label)
        .dropdown_caret(true)
        .accessibility_label(format!("{}: {kind}", role.title()))
        .dropdown_menu(move |menu: PopupMenu, _, _| {
            choices.iter().cloned().fold(menu.scrollable(true), |menu, choice| {
                let label = choice.clone().unwrap_or_else(|| DEFAULT.into());
                let on_pick = on_pick.clone();
                let item = PopupMenuItem::new(label).checked(choice == chosen);
                menu.item(item.on_click(move |_, _, cx| on_pick(choice.clone(), cx)))
            })
        })
}

/// What a menu offers. A saved choice stays in it even if Codex no longer has it, or can't be
/// asked.
fn choices(chosen: Option<&str>, offered: Vec<String>) -> Vec<Option<String>> {
    let missing = chosen.filter(|chosen| !offered.iter().any(|offer| offer == chosen)).map(str::to_owned);
    [None].into_iter().chain(missing.into_iter().chain(offered).map(Some)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_choice_stays_when_codex_does_not_offer_it() {
        let offered = || vec!["high".to_owned(), "low".to_owned()];
        let names =
            |choices: Vec<Option<String>>| choices.into_iter().map(Option::unwrap_or_default).collect::<Vec<_>>();
        assert_eq!(names(choices(Some("high"), offered())), ["", "high", "low"]);
        assert_eq!(names(choices(Some("extreme"), offered())), ["", "extreme", "high", "low"]);
        assert_eq!(names(choices(None, Vec::new())), [""]);
    }
}
