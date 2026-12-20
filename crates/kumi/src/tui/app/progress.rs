//! A short, live update for long stretches without a reply. Derived from events already on screen,
//! so it works even during a single slow call and never becomes part of the conversation.

use super::super::{
    transcript::{doing_label, Step},
    width::{text_width, truncate},
};
use super::drawing::st;
use super::*;

/// Long enough to leave short answers alone. A busy run of steps can fill the window sooner.
const QUIET_MS: f64 = 15_000.;

impl TuiApp {
    pub(super) fn draw_progress(&self, screen: &mut Screen, area: &mut Rect) {
        let state = self.0.state.borrow();
        let Some(entry) = state.current.as_ref() else { return };
        if !self.0.preferences.get().progress_line || area.height < 4 || state.suppress || state.cancelling || !state.view.is_following() {
            return;
        }
        let entry = entry.borrow();
        let Entry::Assistant { steps, started_at: Some(start), status: AnswerStatus::Running, .. } = &*entry else { return };
        let now = perf_now();
        let elapsed = now - start;
        let (since, already) = state.spoke_at.unwrap_or((*start, 0));
        if now - since < QUIET_MS && steps.len().saturating_sub(already) < 5 {
            return;
        }
        let retry = state.retry.as_ref().is_some_and(|(_, until)| *until > now);
        let action = if retry {
            self.now_said(false).detail
        } else if let Some(step) = steps.iter().rev().find(|step| step.state == StepState::Running) {
            step.doing.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| doing_label(step.tool.as_deref(), &step.label))
        } else if state.planning.is_some() {
            "writing the plan".into()
        } else {
            "waiting for the model".into()
        };
        let summary = progress_summary(steps, state.turn_changes, elapsed);
        let x = area.x + 3;
        let width = area.width - 5;
        let y = area.y + area.height - 1;
        let title = format!("Progress · {summary}");
        let full = text_width(&title);
        let two = full + text_width(&action) + 3 > width && area.height >= 8;
        area.height -= if two { 2 } else { 1 };
        if two {
            screen.put(x, y - 1, &truncate(&title, width), &st::ACCENT);
            screen.put(x, y, &truncate(&action, width), &st::DIM);
        } else {
            let prefix = if full + 12 <= width { title } else { helpers::clock_of(elapsed) };
            let end = screen.put(x, y, &prefix, &st::ACCENT);
            screen.put(end, y, &truncate(&format!(" · {action}"), width - (end - x)), &st::DIM);
        }
    }
}

fn progress_summary(steps: &[Step], changes: usize, elapsed: f64) -> String {
    let mut parts = vec![helpers::clock_of(elapsed)];
    let finished = steps.iter().filter(|step| step.state != StepState::Running).count();
    let failed = steps.iter().filter(|step| step.state == StepState::Error).count();
    if finished > 0 {
        parts.push(format!("{finished} {}", if finished == 1 { "step" } else { "steps" }));
    }
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    if changes > 0 {
        parts.push(format!("{changes} {}", if changes == 1 { "change" } else { "changes" }));
    }
    parts.join(" · ")
}
