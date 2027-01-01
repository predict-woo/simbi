//! Who is signed in to Codex, and how much they have left.

use gpui_kit::assets::IconName;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, IntoElement, ParentElement as _, Render, Styled as _, Task, Window, div,
    px, text,
};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use simbi_codex::{AccountStatus, UsageLimit};

use crate::app::Simbi;
use crate::ui::icon_button;

/// Above this, a limit is worth a warning.
const NEARLY_USED_UP: f64 = 75.;

/// The panel behind the Codex button. It asks Codex once when it opens.
pub struct AccountPanel {
    state: State,
}

enum State {
    Loading { _task: Task<()> },
    Loaded(AccountStatus),
    Failed,
}

impl AccountPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { state: Self::load(cx) }
    }

    fn load(cx: &mut Context<Self>) -> State {
        let server = Simbi::global(cx).codex.read(cx).server().clone();
        let task = cx.spawn(async move |this, cx| {
            let status = server.account_status().await;
            // The panel may be closed by now.
            _ = this.update(cx, |this, cx| {
                this.state = status.map_or_else(
                    |error| {
                        tracing::warn!("Codex doesn't say how much is left: {error}");
                        State::Failed
                    },
                    State::Loaded,
                );
                cx.notify();
            });
        });
        State::Loading { _task: task }
    }

    fn render_status(&self, status: &AccountStatus, cx: &mut Context<Self>) -> AnyElement {
        let account = status.account.as_ref();
        let email = account.and_then(|account| account.email.clone()).unwrap_or_else(|| "Signed in".into());
        let plan =
            account.and_then(|account| account.plan_type.as_deref()).map(|plan| format!("{} plan", titled(plan)));
        let reload = icon_button("reload", IconName::RefreshCw, "Refresh").on_click(cx.listener(|this, _, _, cx| {
            this.state = Self::load(cx);
            cx.notify();
        }));
        let resets = (status.resets_available > 0).then(|| match status.resets_available {
            1 => "You can reset a limit early, once.".to_owned(),
            times => format!("You can reset a limit early, {times} times."),
        });
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(email))
                            .children(plan.map(|plan| quiet(cx).child(plan))),
                    )
                    .child(reload),
            )
            .children(status.limits.iter().enumerate().map(|(index, limit)| render_limit(index, limit, cx)))
            .children(resets.map(|resets| quiet(cx).child(resets)))
            .into_any_element()
    }
}

fn quiet(cx: &App) -> Div {
    div().text_xs().text_color(cx.theme().muted_foreground)
}

fn render_limit(index: usize, limit: &UsageLimit, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let color = if limit.used_percent >= NEARLY_USED_UP { theme.warning } else { theme.primary };
    let used = format!("{:.0}% used", limit.used_percent);
    v_flex()
        .gap_1()
        .child(
            h_flex()
                .justify_between()
                .gap_2()
                .child(div().truncate().child(limit.name.clone()))
                .child(quiet(cx).flex_shrink_0().child(used)),
        )
        .child(Progress::new(("limit", index)).h_1().color(color).value(limit.used_percent as f32))
        .children(window_of(limit, &TimeZone::system()).map(|window| quiet(cx).child(window)))
}

/// Such as “weekly, resets 18 Aug”, or the time of day for a short window.
fn window_of(limit: &UsageLimit, zone: &TimeZone) -> Option<String> {
    let is_short = limit.window_minutes.is_some_and(|minutes| minutes < 24 * 60);
    let format = if is_short { "%H:%M" } else { "%-d %b" };
    let reset = |at: Timestamp| format!("resets {}", zone.to_datetime(at).strftime(format));
    let parts: Vec<_> = [limit.window(), limit.resets_at.map(reset)].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Codex says “plus”, people say “Plus”.
fn titled(plan: &str) -> String {
    if plan == "prolite" {
        return "Pro Lite".into();
    }
    let mut letters = plan.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

impl Render for AccountPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.state {
            State::Loading { .. } => {
                h_flex().gap_2().child(Spinner::new()).child(text!("Asking Codex…")).into_any_element()
            }
            State::Loaded(status) => self.render_status(&status.clone(), cx),
            State::Failed => div().child(text!("Codex doesn't answer. Try again in a moment.")).into_any_element(),
        };
        div().w(px(260.)).text_sm().child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_window_resets_at_a_time_and_a_long_one_on_a_day() {
        let resets_at = Some("2026-08-18T14:30:00Z".parse().unwrap());
        let limit = |window_minutes, resets_at| UsageLimit {
            name: "Codex".into(),
            used_percent: 10.,
            window_minutes,
            resets_at,
        };
        let window = |limit| window_of(&limit, &TimeZone::UTC);
        assert_eq!(window(limit(Some(300), resets_at)).as_deref(), Some("5-hour, resets 14:30"));
        assert_eq!(window(limit(Some(10_080), resets_at)).as_deref(), Some("weekly, resets 18 Aug"));
        assert_eq!(window(limit(None, None)), None);
    }
}
