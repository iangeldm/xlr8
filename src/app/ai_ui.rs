//! OpenRouter from the app (SPEC 17): the `ai-worker` handle and its
//! answers (key status, model list, Settings' «Test») and the message
//! box's AI button (generate, stream, cancel, errors in a toast).

use std::path::PathBuf;
use std::time::Instant;

use super::App;
use crate::ai::AiError;
use crate::ai::models::batch_notice;
use crate::ai::secret::KeyStatus;
use crate::ai::worker::{AiJob, AiReply, AiWorker};
use crate::extensions::ExtensionId;
use crate::ui::scm::ScmTarget;
use crate::ui::scm::view::AiButton;
use crate::ui::toast::ToastKind;

/// A message being generated.
#[derive(Debug, Clone)]
pub(super) struct Generating {
    pub(super) repo: PathBuf,
    /// The box's text before: `Ctrl+Z` (and a cancel or error) bring it
    /// back.
    pub(super) previous: String,
    /// What arrived so far.
    pub(super) text: String,
}

impl App {
    /// Sends `job` to `ai-worker`, starting it the first time.
    pub(super) fn ai_send(&mut self, job: AiJob) {
        if self.bench_without_extensions() {
            return;
        }
        let proxy = self.proxy.clone();
        let data_dir = self.data_dir.clone();
        self.ai_worker
            .get_or_insert_with(|| AiWorker::spawn(proxy, data_dir))
            .send(job);
    }

    /// Asks `ai-worker` once where the API key comes from (the keyring may
    /// block: never on the UI thread).
    pub(super) fn ai_ask_key_status(&mut self) {
        if !self.ai_key_asked && self.extension_on(ExtensionId::AiCommit) {
            self.ai_key_asked = true;
            self.ai_send(AiJob::KeyStatus);
        }
    }

    /// What the AI button can do now.
    pub(super) fn ai_button_state(&self) -> AiButton {
        ai_button_for(
            self.ai_generating.is_some(),
            &self.settings.config.source_control.ai.model,
            self.ai_key_status.as_ref(),
        )
    }

    /// The AI button: generate a message for the panel's repo, or cancel
    /// the one running.
    pub(super) fn ai_generate(&mut self) {
        if let Some(job) = self.ai_generating.take() {
            if let Some(worker) = &self.ai_worker {
                worker.cancel();
            }
            return self.ai_restore_previous_of(&job);
        }
        let model = match generation_model(self.ai_button_state()) {
            Some(Ok(model)) => model,
            Some(Err(text)) => return self.push_toast(ToastKind::Warning, text),
            None => return,
        };
        let Some(repo) = self.changes.as_ref().map(|c| c.repo_root.clone()) else {
            return;
        };
        let previous = self
            .sidebar
            .scm
            .drafts
            .get(&repo)
            .map(|d| d.text().to_owned())
            .unwrap_or_default();
        let ai = self.settings.config.source_control.ai.clone();
        self.ai_generating = Some(Generating {
            repo: repo.clone(),
            previous,
            text: String::new(),
        });
        self.ai_send(AiJob::Generate {
            repo,
            model,
            max_diff_kb: ai.max_diff_kb,
            recent_commits: ai.recent_commits,
            system_prompt: ai.system_prompt,
        });
        self.schedule_redraw();
    }

    /// A cancel or an error: the box shows what it had before.
    fn ai_restore_previous_of(&mut self, job: &Generating) {
        let draft = self.sidebar.scm.drafts.entry(job.repo.clone()).or_default();
        if draft.text() != job.previous {
            draft.show_streaming(&job.previous);
        }
        self.schedule_redraw();
    }

    /// Its extension turned off: nothing is generated, asked nor kept. The
    /// message box has again what was in it.
    pub(super) fn ai_release(&mut self) {
        if let Some(job) = self.ai_generating.take() {
            self.ai_restore_previous_of(&job);
        }
        self.ai_worker = None;
        self.ai_key_status = None;
        self.ai_key_asked = false;
    }

    /// `UserEvent::Ai`: the generator's pieces, and what Settings shows.
    pub(super) fn on_ai_reply(&mut self, reply: AiReply) {
        // Asked before it was turned off.
        if !self.extension_on(ExtensionId::AiCommit) {
            return;
        }
        match reply {
            AiReply::Delta(delta) => {
                if let Some(job) = &mut self.ai_generating {
                    job.text.push_str(&delta);
                    let (repo, text) = (job.repo.clone(), job.text.clone());
                    self.sidebar
                        .scm
                        .drafts
                        .entry(repo)
                        .or_default()
                        .show_streaming(&text);
                    self.schedule_redraw();
                }
                return;
            }
            AiReply::Generated(result) => {
                let Some(job) = self.ai_generating.take() else {
                    return;
                };
                match result {
                    Ok(text) if !text.is_empty() => {
                        self.sidebar
                            .scm
                            .drafts
                            .entry(job.repo.clone())
                            .or_default()
                            .finish_generated(&job.previous, &text);
                    }
                    Ok(_) => {
                        self.ai_restore_previous_of(&job);
                        self.push_toast(
                            ToastKind::Warning,
                            "The model answered nothing".to_owned(),
                        );
                    }
                    Err(AiError::Cancelled) => self.ai_restore_previous_of(&job),
                    Err(err) => {
                        self.ai_restore_previous_of(&job);
                        self.toasts
                            .push(ToastKind::Error, err.to_string(), Instant::now());
                    }
                }
                self.schedule_redraw();
                return;
            }
            AiReply::KeyStatus(..) | AiReply::Models(_) | AiReply::Test(_) => {}
        }
        if let AiReply::KeyStatus(status, _) = &reply {
            self.ai_key_status = Some(status.clone());
        }
        let Some(state) = &mut self.settings_ui else {
            self.schedule_redraw();
            return;
        };
        match reply {
            AiReply::KeyStatus(status, error) => {
                state.ai.key_status = Some(status);
                state.ai.key_error = error;
            }
            AiReply::Models(result) => {
                state.ai.models = Some(
                    result
                        .map(|(models, _)| std::sync::Arc::new(models))
                        .map_err(|err| err.to_string()),
                );
            }
            AiReply::Test(result) => {
                state.ai.testing = false;
                state.ai.test = Some(result.map_err(|err| err.to_string()));
            }
            AiReply::Delta(_) | AiReply::Generated(_) => {}
        }
        self.schedule_redraw();
    }
}

/// What Source Control shows of the work under way: the AI button, the
/// buttons that spin and the label of a commit or sync.
pub(super) fn scm_progress(
    on: bool,
    generating: bool,
    model: &str,
    key: Option<&KeyStatus>,
    pending: &[super::scm_ui::PendingScm],
) -> (AiButton, Vec<ScmTarget>, Option<&'static str>) {
    let pending = || pending.iter().filter(|p| !p.optimistic);
    let label = pending()
        .find(|p| matches!(p.target, ScmTarget::Commit | ScmTarget::Sync))
        .map(|p| p.label);
    (
        if on {
            ai_button_for(generating, model, key)
        } else {
            AiButton::Hidden
        },
        pending().map(|p| p.target.clone()).collect(),
        label,
    )
}

/// What the AI button can do: spinning while `generating`; ready with a
/// model and a key; else disabled.
pub(super) fn ai_button_for(generating: bool, model: &str, key: Option<&KeyStatus>) -> AiButton {
    if generating {
        return AiButton::Generating;
    }
    let model = model.trim();
    let has_key = matches!(
        key,
        Some(KeyStatus::Set(_) | KeyStatus::NoKeyring { env: true })
    );
    if model.is_empty() || !has_key {
        AiButton::Unavailable
    } else {
        AiButton::Ready(model.to_owned())
    }
}

/// The model a generation uses; the error says why chat cannot use the
/// configured one, and nothing is sent.
fn generation_model(button: AiButton) -> Option<Result<String, String>> {
    let AiButton::Ready(model) = button else {
        return None;
    };
    Some(match batch_notice(&model) {
        Some((text, _)) => Err(text),
        None => Ok(model),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::secret::KeySource;

    #[test]
    fn the_button_needs_a_key_and_a_model() {
        let key = KeyStatus::Set(KeySource::Keyring);
        assert_eq!(ai_button_for(false, "", Some(&key)), AiButton::Unavailable);
        assert_eq!(ai_button_for(false, "x/y", None), AiButton::Unavailable);
        assert_eq!(
            ai_button_for(false, "x/y", Some(&KeyStatus::Missing)),
            AiButton::Unavailable
        );
        assert_eq!(
            ai_button_for(false, " x/y ", Some(&key)),
            AiButton::Ready("x/y".to_owned())
        );
        let env_only = KeyStatus::NoKeyring { env: true };
        assert_eq!(
            ai_button_for(false, "x/y", Some(&env_only)),
            AiButton::Ready("x/y".to_owned())
        );
        assert_eq!(ai_button_for(true, "", None), AiButton::Generating);
    }

    #[test]
    fn a_batch_model_warns_instead_of_generating() {
        let ready = |m: &str| generation_model(AiButton::Ready(m.to_owned()));
        assert_eq!(ready("a/x:free"), Some(Ok("a/x:free".to_owned())));
        let warning = ready("a/x:batch").and_then(Result::err);
        assert!(warning.is_some_and(|t| t.contains("Use `a/x` instead")));
        assert_eq!(generation_model(AiButton::Unavailable), None);
    }
}
