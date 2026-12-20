//! The `remote-files` thread (SPEC 33): what the phone asks that touches the
//! disk. It starts with the first request, takes them one at a time and ends
//! when Remote stops.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread;

use super::files::{self, Refused};
use super::protocol::{FRAME_FILE, ServerMsg, output_frame};
use super::tap::Outbox;
use super::{project, repo, web, ws};

/// Requests waiting: a client asks for one thing at a time.
const WAITING: usize = 16;

pub enum Kind {
    List {
        path: String,
    },
    Read {
        path: String,
        offset: u64,
    },
    Changes,
    Diff {
        path: String,
        staged: bool,
        commit: Option<String>,
    },
    Log,
    Commit {
        hash: String,
    },
    Project {
        cwd: PathBuf,
        data_dir: PathBuf,
    },
    Web {
        context: Box<web::Context>,
        action: web::Action,
    },
}

pub struct Job {
    pub outbox: Arc<Outbox>,
    pub seq: u64,
    /// The only folder the request can see.
    pub root: PathBuf,
    pub kind: Kind,
}

#[derive(Default)]
pub struct Jobs {
    queue: Option<SyncSender<Job>>,
}

impl Jobs {
    /// `false` when it cannot be taken now.
    pub fn send(&mut self, job: Job) -> bool {
        if self.queue.is_none() {
            let (queue, jobs) = sync_channel(WAITING);
            let spawned = thread::Builder::new()
                .name("remote-files".into())
                .spawn(move || work(&jobs));
            match spawned {
                Ok(_) => self.queue = Some(queue),
                Err(err) => log::warn!("remote: cannot start the files thread: {err}"),
            }
        }
        self.queue.as_ref().is_some_and(|q| q.try_send(job).is_ok())
    }
}

fn work(jobs: &Receiver<Job>) {
    while let Ok(job) = jobs.recv() {
        run(job);
    }
}

fn run(job: Job) {
    let Job {
        outbox,
        seq,
        root,
        kind,
    } = job;
    let refuse = |code: &str, message: &str| {
        outbox.send(&ServerMsg::error(Some(seq), code, message));
    };
    let outside = || refuse("no_path", "That is not in this folder");
    let answer = |result: Result<ServerMsg, repo::Refused>| match result {
        Ok(message) => outbox.send(&message),
        Err((code, message)) => refuse(code, message),
    };
    match kind {
        Kind::Project { cwd, data_dir } => {
            outbox.send(&project::project(seq, &cwd, &root, &data_dir));
        }
        Kind::Web { context, action } => match web::run(&context, seq, action) {
            Ok(message) => outbox.send(&message),
            Err((code, message)) => refuse(code, &message),
        },
        Kind::Changes => answer(repo::changes(&root, seq)),
        Kind::Diff {
            path,
            staged,
            commit,
        } => answer(repo::diff(&root, seq, &path, staged, commit.as_deref())),
        Kind::Log => answer(repo::log(&root, seq)),
        Kind::Commit { hash } => answer(repo::commit(&root, seq, &hash)),
        Kind::List { path } => {
            let Some(dir) = files::resolve(&root, &path) else {
                return outside();
            };
            match files::list(&dir) {
                Ok((entries, truncated)) => outbox.send(&ServerMsg::Dir {
                    seq,
                    root: root
                        .file_name()
                        .map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned()),
                    path,
                    entries,
                    truncated,
                }),
                Err(_) => refuse("unreadable", "Cannot read that folder"),
            }
        }
        Kind::Read { path, offset } => {
            let Some(file) = files::resolve(&root, &path) else {
                return outside();
            };
            match files::chunk(&file, offset) {
                Ok((size, data)) => {
                    let mut content = Vec::with_capacity(data.len() + 16);
                    content.extend_from_slice(&offset.to_be_bytes());
                    content.extend_from_slice(&size.to_be_bytes());
                    content.extend_from_slice(&data);
                    let frame = output_frame(FRAME_FILE, seq, &content);
                    outbox.send_frame(ws::encode_frame(ws::OP_BINARY, &frame));
                }
                Err(Refused::TooBig) => refuse("too_big", "Bigger than 200 MB"),
                Err(Refused::NotAFile) => refuse("not_a_file", "That is not a file"),
                Err(Refused::Unreadable) => refuse("unreadable", "Cannot read that file"),
            }
        }
    }
}
