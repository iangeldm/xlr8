//! `ai-worker` (SPEC 17): the thread that talks to OpenRouter. One job at
//! a time; a new job cancels the one running (its flag is set). Answers
//! come back as `UserEvent::Ai`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

use winit::event_loop::EventLoopProxy;

use super::AiError;
use super::generate;
use super::models::{self, ModelInfo};
use super::openrouter;
use super::secret::{self, ApiKey, KeyStatus, KeyringStore, SecretStore};
use crate::event::UserEvent;

/// What `ai-worker` is asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiJob {
    /// The model list (`force`: skip the 24 h cache).
    Models { force: bool },
    /// Where the API key comes from (the keyring can block: here).
    KeyStatus,
    /// Saves the key in the keyring.
    SaveKey(ApiKey),
    /// Removes the key from the keyring.
    DeleteKey,
    /// Settings' «Test» with `model`.
    Test { model: String },
    /// A commit message for the repo at `repo` (cancels the one running).
    Generate {
        repo: PathBuf,
        model: String,
        max_diff_kb: u32,
        recent_commits: u32,
        system_prompt: Option<String>,
    },
}

/// What `ai-worker` answers.
#[derive(Debug, Clone, PartialEq)]
pub enum AiReply {
    /// The model list, and whether it came from the cache.
    Models(Result<(Vec<ModelInfo>, bool), AiError>),
    /// The key's status, and the error of a save/remove that failed.
    KeyStatus(KeyStatus, Option<String>),
    /// «Test»: the model that answered.
    Test(Result<String, AiError>),
    /// A piece of the message being generated.
    Delta(String),
    /// The generation ended: the whole (tidied) message, or why not.
    Generated(Result<String, AiError>),
}

/// Handle to the `ai-worker` thread (started the first time it is needed).
pub struct AiWorker {
    tx: mpsc::Sender<(AiJob, Arc<AtomicBool>)>,
    /// The cancel flag of the last generation.
    current: Arc<AtomicBool>,
}

impl AiWorker {
    /// Starts `ai-worker`; `data_dir` holds the model cache.
    pub fn spawn(proxy: EventLoopProxy<UserEvent>, data_dir: Option<PathBuf>) -> Self {
        Self::spawn_with(data_dir, move |reply| {
            let _ = proxy.send_event(UserEvent::Ai(reply));
        })
    }

    fn spawn_with<E>(data_dir: Option<PathBuf>, mut emit: E) -> Self
    where
        E: FnMut(AiReply) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<(AiJob, Arc<AtomicBool>)>();
        let spawned = thread::Builder::new()
            .name("ai-worker".into())
            .spawn(move || {
                while let Ok((job, cancel)) = rx.recv() {
                    if cancel.load(Ordering::Acquire) {
                        continue;
                    }
                    match job {
                        AiJob::KeyStatus => {
                            let env = secret::env_key();
                            emit(AiReply::KeyStatus(
                                secret::status(&KeyringStore, env.as_deref()),
                                None,
                            ));
                        }
                        AiJob::SaveKey(key) => {
                            let error = KeyringStore.set(&key).err();
                            let env = secret::env_key();
                            emit(AiReply::KeyStatus(
                                secret::status(&KeyringStore, env.as_deref()),
                                error,
                            ));
                        }
                        AiJob::DeleteKey => {
                            let error = KeyringStore.delete().err();
                            let env = secret::env_key();
                            emit(AiReply::KeyStatus(
                                secret::status(&KeyringStore, env.as_deref()),
                                error,
                            ));
                        }
                        AiJob::Test { model } => {
                            let env = secret::env_key();
                            let result = match secret::resolve(&KeyringStore, env.as_deref()) {
                                None => Err(AiError::NoKey),
                                Some((key, _)) => openrouter::test(&key, &model),
                            };
                            emit(AiReply::Test(result));
                        }
                        AiJob::Generate {
                            repo,
                            model,
                            max_diff_kb,
                            recent_commits,
                            system_prompt,
                        } => {
                            let env = secret::env_key();
                            let Some((key, _)) = secret::resolve(&KeyringStore, env.as_deref())
                            else {
                                emit(AiReply::Generated(Err(AiError::NoKey)));
                                continue;
                            };
                            let input = generate::collect_input(&repo, recent_commits, max_diff_kb);
                            let (system, user) =
                                generate::build_messages(&input, system_prompt.as_deref());
                            let body = generate::request_body(&model, &system, &user);
                            let mut text = String::new();
                            let result = generate::stream(&key, &body, &cancel, |delta| {
                                text.push_str(&delta);
                                emit(AiReply::Delta(delta));
                            });
                            let result = match result {
                                Ok(()) if cancel.load(Ordering::Acquire) => Err(AiError::Cancelled),
                                Ok(()) => Ok(generate::tidy_message(&text)),
                                Err(err) => Err(err),
                            };
                            emit(AiReply::Generated(result));
                        }
                        AiJob::Models { force } => {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map_or(0, |d| d.as_secs() as i64);
                            let result = match &data_dir {
                                Some(dir) => models::load_models(
                                    &dir.join(models::CACHE_FILE),
                                    now,
                                    force,
                                    models::fetch_models,
                                ),
                                None => models::fetch_models().map(|m| (m, false)),
                            };
                            emit(AiReply::Models(result));
                        }
                    }
                }
            });
        if let Err(err) = spawned {
            log::warn!("ai-worker thread failed to start: {err}");
        }
        Self {
            tx,
            current: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Queues `job`. Only a new generation cancels the one running.
    pub fn send(&mut self, job: AiJob) {
        if matches!(job, AiJob::Generate { .. }) {
            self.current.store(true, Ordering::Release);
            self.current = Arc::default();
        }
        let cancel = match job {
            AiJob::Generate { .. } => Arc::clone(&self.current),
            // Cancelling a generation leaves the rest alone.
            _ => Arc::default(),
        };
        if self.tx.send((job, cancel)).is_err() {
            log::warn!("ai-worker is gone");
        }
    }

    /// Cancels the generation.
    pub fn cancel(&self) {
        self.current.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::ai::models::{CACHE_VERSION, ModelCache, write_cache};

    #[test]
    fn models_come_from_a_fresh_cache_without_network() {
        let dir = std::env::temp_dir().join(format!("xlr8-ai-worker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let model = ModelInfo {
            id: "x/y".to_owned(),
            name: "Y".to_owned(),
            context_length: 1,
            prompt_per_mtok: 1.0,
            completion_per_mtok: 2.0,
        };
        write_cache(
            &dir.join(models::CACHE_FILE),
            &ModelCache {
                version: CACHE_VERSION,
                fetched_at: now,
                models: vec![model.clone()],
            },
        )
        .expect("cache");
        let (tx, rx) = mpsc::channel();
        let mut worker = AiWorker::spawn_with(Some(dir.clone()), move |reply| {
            let _ = tx.send(reply);
        });
        // A cancelled generation does not take later jobs with it.
        worker.cancel();
        worker.send(AiJob::Models { force: false });
        let reply = rx.recv_timeout(Duration::from_secs(10)).expect("reply");
        assert_eq!(reply, AiReply::Models(Ok((vec![model], true))));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
