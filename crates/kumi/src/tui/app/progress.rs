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
    /// Returns whether the progress line is on screen, so the box can offer live details.
    pub(super) fn draw_progress(&self, screen: &mut Screen, area: &mut Rect) -> bool {
        let state = self.0.state.borrow();
        let Some(entry) = state.current.as_ref() else { return false };
        if !self.0.preferences.get().progress_line
            || area.height < 4
            || state.suppress
            || state.cancelling
            || state.stop_requested
            || !state.view.is_following()
        {
            return false;
        }
        let entry_id = entry.id;
        let entry = entry.borrow();
        let Entry::Assistant { steps, started_at: Some(start), status: AnswerStatus::Running, .. } = &*entry else { return false };
        let now = perf_now();
        let elapsed = now - start;
        let (since, already) = state.spoke_at.unwrap_or((*start, 0));
        if now - since < QUIET_MS && steps.len().saturating_sub(already) < 5 {
            return false;
        }
        let retry = state.retry.as_ref().is_some_and(|(_, until)| *until > now);
        let activity = StepProgress::from_steps(steps);
        let mut action = if retry {
            self.now_said(false).detail
        } else if let Some(step) = activity.running {
            let doing = step.doing.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| doing_label(step.tool.as_deref(), &step.label));
            match step.started_at {
                Some(at) if at - start >= 1000. && now - at >= QUIET_MS => format!("{doing} · this step {}", helpers::clock_of(now - at)),
                _ => doing,
            }
        } else if state.planning.is_some() {
            "writing the plan".into()
        } else {
            "waiting for the model".into()
        };
        let clock = helpers::clock_of(elapsed);
        let x = area.x + 3;
        let width = area.width - 5;
        let y = area.y + area.height - 1;
        let title = activity.summary(&clock, state.turn_changes, width);
        let full = text_width(&title);
        // A tool can also return when work moves to a job. Do not mark that work as finished.
        if let Some((index, step)) = activity.last.filter(|_| !retry && !state.backgrounding) {
            let done = if step.state == StepState::Error {
                let what = doing_label(step.tool.as_deref(), &step.label);
                format!("{what} failed")
            } else if let Some((_, _, job)) = state.handoff.filter(|&(id, count, _)| id == entry_id && index < count) {
                format!("moved to job {job}")
            } else {
                format!("✓ {}", step.label)
            };
            let room = if area.height >= 8 { width } else { width - full - 3 };
            if text_width(&done) + 3 + text_width(&action) <= room {
                action = format!("{done} → {action}");
            }
        }
        let two = full + text_width(&action) + 3 > width && area.height >= 8;
        area.height -= if two { 2 } else { 1 };
        if two {
            screen.put(x, y - 1, &truncate(&title, width), &st::ACCENT);
            screen.put(x, y, &truncate(&action, width), &st::DIM);
        } else {
            let prefix = if full + 12 <= width { title } else { activity.short(&clock) };
            let end = screen.put(x, y, &prefix, &st::ACCENT);
            screen.put(end, y, &truncate(&format!(" · {action}"), width - (end - x)), &st::DIM);
        }
        true
    }

    pub(super) fn background_key(&self) -> Option<String> {
        if !self.can().jobs || self.0.state.borrow().backgrounding || !self.session().can_background() {
            return None;
        }
        let key = self.0.keymap.key("app.background")?;
        Some(if self.0.profile.tmux && key == "ctrl+b" { format!("{key} twice") } else { key })
    }

    /// Keep stop visible on small screens. While a long request is quiet, show how to inspect it
    /// or move an eligible step to the background without surrendering the next draft.
    pub(super) fn progress_keys(&self, width: i32) -> String {
        let background = self.background_key().map(|key| format!("{key} background"));
        let mut parts: Vec<(&[&str], &str)> = vec![(&["conversation.details"], "live details")];
        if let Some(key) = &background {
            parts.push((&[], key));
        }
        parts.push((&["app.stop"], "to stop"));
        for hint in [
            self.keys_hint(&parts),
            if background.is_some() { self.keys_hint(&parts[1..]) } else { String::new() },
            self.keys_hint(&[(&["conversation.details"], "details"), (&["app.stop"], "stop")]),
        ] {
            if !hint.is_empty() && text_width(&hint) <= width {
                return hint;
            }
        }
        self.keys_hint(&[(&["app.stop"], "to stop")])
    }
}

#[derive(Default)]
struct StepProgress<'a> {
    running: Option<&'a Step>,
    last: Option<(usize, &'a Step)>,
    finished: usize,
    failed: usize,
}

impl<'a> StepProgress<'a> {
    /// Parallel calls can finish in a different order than they started.
    fn from_steps(steps: &'a [Step]) -> Self {
        let mut seen = Self::default();
        for (index, step) in steps.iter().enumerate() {
            if step.state == StepState::Running {
                seen.running = Some(step);
                continue;
            }
            seen.finished += 1;
            seen.failed += usize::from(step.state == StepState::Error);
            if seen.last.is_none_or(|(_, last)| step.ended_at >= last.ended_at) {
                seen.last = Some((index, step));
            }
        }
        seen
    }

    fn short(&self, clock: &str) -> String {
        if self.failed == 0 {
            clock.into()
        } else {
            format!("{clock} · {} failed", self.failed)
        }
    }

    fn summary(&self, clock: &str, changes: usize, width: i32) -> String {
        let (finished, failed) = (self.finished, self.failed);
        let mut parts = vec![clock.to_string()];
        if finished > 0 {
            parts.push(format!("{finished} {}", if finished == 1 { "step" } else { "steps" }));
        }
        if failed > 0 {
            parts.push(format!("{failed} failed"));
        }
        if changes > 0 {
            parts.push(format!("{changes} {}", if changes == 1 { "change" } else { "changes" }));
        }
        let summary = parts.join(" · ");
        let title = format!("Progress · {summary}");
        if text_width(&title) <= width {
            title
        } else if text_width(&summary) <= width {
            summary
        } else if failed == 0 && finished > 0 {
            format!("{clock} · {}", parts[1])
        } else {
            self.short(clock)
        }
    }
}
