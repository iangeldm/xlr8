//! AI usage statistics (SPEC 12): tokens, estimated cost and active time of
//! the AI coding agents, read from the logs they keep on this machine.
//!
//! | Tool | Log |
//! | --- | --- |
//! | Claude Code | `~/.claude/projects/**/*.jsonl` (assistant messages, `usage`) |
//! | Codex CLI | `~/.codex/sessions/**/*.jsonl` (`token_count` events) |
//! | Gemini CLI | `~/.gemini/tmp/*/chats/*.json` (`gemini` messages, `tokens`) |
//! | OpenCode | `~/.local/share/opencode/storage/message/**/*.json` (`tokens`, `cost`) |
//!
//! The scan is incremental: each file keeps a mark (bytes or messages
//! already counted), so a file is read once and then only its new part.
//! Totals stay in `ai_usage.json` even after a tool deletes its old logs.
//! The scan runs on its own thread when the Stats screen opens; the data is
//! read-only (exported with the profile, never edited).
//!
//! Costs are estimates from a price table (USD per million tokens, list
//! prices); OpenCode records its own cost, which is used as is. Models
//! without a price count tokens only. Local models cost nothing.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::localtime;

/// Current `ai_usage.json` format version. Version 2 (v0.16.0) adds the
/// tasks; a version 1 file is read again from the logs and keeps the days
/// whose logs are gone.
pub const AI_VERSION: u32 = 2;
/// A pause between two messages longer than this does not count as active
/// time.
const IDLE_GAP_SECS: i64 = 300;
/// Days of usage kept.
const RETENTION_DAYS: i64 = 400;

/// Tokens, cost and time of one tool (or model) on one day.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// Estimated cost in millionths of a USD.
    pub cost_micros: u64,
    pub messages: u64,
    pub active_secs: u64,
    /// Tasks: the prompts a person sent to the agent (v0.16.0), to weigh
    /// tokens and cost per task.
    pub tasks: u64,
}

impl Usage {
    pub fn tokens(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }

    pub fn add(&mut self, other: &Usage) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
        self.cost_micros += other.cost_micros;
        self.messages += other.messages;
        self.active_secs += other.active_secs;
        self.tasks += other.tasks;
    }

    /// Tokens per task; `None` without tasks.
    pub fn tokens_per_task(&self) -> Option<u64> {
        (self.tasks > 0).then(|| self.tokens() / self.tasks)
    }

    /// Cost per task in USD; `None` without tasks.
    pub fn cost_per_task(&self) -> Option<f64> {
        (self.tasks > 0).then(|| self.cost_usd() / self.tasks as f64)
    }

    pub fn cost_usd(&self) -> f64 {
        self.cost_micros as f64 / 1_000_000.0
    }
}

/// What was already counted of one log file.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileMark {
    /// Bytes read (JSONL) or messages counted (JSON).
    pub offset: u64,
    /// Last message id counted (Claude Code repeats a message per block).
    pub last_id: String,
    /// Last running total (Codex repeats a `token_count` event).
    pub last_total: u64,
    /// Unix seconds of the last message (active time across scans).
    pub last_ts: i64,
}

/// `ai_usage.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiStats {
    pub version: u32,
    /// Local `YYYY-MM-DD` → tool → usage.
    pub days: BTreeMap<String, BTreeMap<String, Usage>>,
    /// Model → usage, all time.
    pub models: BTreeMap<String, Usage>,
    /// Tokens per local hour of the day, all time.
    pub hours: Vec<u64>,
    /// Log file → what was counted.
    pub files: BTreeMap<String, FileMark>,
}

impl Default for AiStats {
    fn default() -> Self {
        Self {
            version: AI_VERSION,
            days: BTreeMap::new(),
            models: BTreeMap::new(),
            hours: vec![0; 24],
            files: BTreeMap::new(),
        }
    }
}

/// One message with its usage, as read from a log; a person's prompt is a
/// task (`usage.tasks == 1`, nothing else).
#[derive(Debug, Clone, PartialEq)]
struct Event {
    ts: i64,
    model: String,
    usage: Usage,
}

impl Event {
    fn task(ts: i64) -> Self {
        Self {
            ts,
            model: String::new(),
            usage: Usage {
                tasks: 1,
                ..Usage::default()
            },
        }
    }

    fn is_task(&self) -> bool {
        self.usage.tasks > 0 && self.usage.tokens() == 0
    }
}

impl AiStats {
    /// Parses `ai_usage.json`; `None` when invalid or of another version.
    pub fn from_json(text: &str) -> Option<Self> {
        let mut stats: AiStats = serde_json::from_str(text).ok()?;
        if stats.version != AI_VERSION && stats.version != 1 {
            return None;
        }
        stats.hours.resize(24, 0);
        Some(stats)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.days.is_empty() && self.models.is_empty()
    }

    /// Totals per tool, all time, largest first.
    pub fn by_tool(&self) -> Vec<(String, Usage)> {
        let mut map: BTreeMap<&str, Usage> = BTreeMap::new();
        for tools in self.days.values() {
            for (tool, u) in tools {
                map.entry(tool).or_default().add(u);
            }
        }
        let mut list: Vec<(String, Usage)> =
            map.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        list.sort_by(|a, b| b.1.tokens().cmp(&a.1.tokens()).then(a.0.cmp(&b.0)));
        list
    }

    /// Models, largest first.
    pub fn by_model(&self) -> Vec<(String, Usage)> {
        let mut list: Vec<(String, Usage)> =
            self.models.iter().map(|(k, v)| (k.clone(), *v)).collect();
        list.sort_by(|a, b| b.1.tokens().cmp(&a.1.tokens()).then(a.0.cmp(&b.0)));
        list
    }

    /// Total of every tool on `day` (`YYYY-MM-DD`).
    pub fn day_total(&self, day: &str) -> Usage {
        let mut total = Usage::default();
        if let Some(tools) = self.days.get(day) {
            for u in tools.values() {
                total.add(u);
            }
        }
        total
    }

    pub fn total(&self) -> Usage {
        let mut total = Usage::default();
        for (_, u) in self.by_tool() {
            total.add(&u);
        }
        total
    }

    /// A fresh scan (`self`) keeps what an older file (`old`) knew and the
    /// logs no longer have: its days and models missing here, and the
    /// larger count of each hour.
    pub fn merge_missing(&mut self, old: &AiStats) {
        for (day, tools) in &old.days {
            self.days
                .entry(day.clone())
                .or_insert_with(|| tools.clone());
        }
        for (model, usage) in &old.models {
            self.models.entry(model.clone()).or_insert(*usage);
        }
        for (mine, theirs) in self.hours.iter_mut().zip(&old.hours) {
            *mine = (*mine).max(*theirs);
        }
    }

    /// Tasks of every tool on `day`.
    pub fn day_tasks(&self, day: &str) -> u64 {
        self.days
            .get(day)
            .map_or(0, |tools| tools.values().map(|u| u.tasks).sum())
    }

    fn record(&mut self, tool: &str, event: &Event, prev_ts: i64, offset: i32) {
        if event.is_task() {
            // A prompt: a task of the day, no tokens, model or time.
            let day = localtime::date_string(event.ts, offset);
            self.days
                .entry(day)
                .or_default()
                .entry(tool.to_owned())
                .or_default()
                .tasks += 1;
            return;
        }
        let mut usage = event.usage;
        let gap = event.ts - prev_ts;
        if prev_ts > 0 && (0..=IDLE_GAP_SECS).contains(&gap) {
            usage.active_secs = u64::try_from(gap).unwrap_or(0);
        }
        let day = localtime::date_string(event.ts, offset);
        self.days
            .entry(day)
            .or_default()
            .entry(tool.to_owned())
            .or_default()
            .add(&usage);
        self.models
            .entry(event.model.clone())
            .or_default()
            .add(&usage);
        let hour = (event.ts + i64::from(offset)).rem_euclid(86_400) / 3_600;
        if let Some(slot) = self.hours.get_mut(hour as usize) {
            *slot += usage.tokens();
        }
    }

    /// Drops the days older than the retention.
    fn trim(&mut self, now_secs: i64, offset: i32) {
        let oldest = localtime::date_string(now_secs - RETENTION_DAYS * 86_400, offset);
        self.days.retain(|day, _| day.as_str() >= oldest.as_str());
    }

    /// Reads what is new in the logs under `home`.
    pub fn scan(&mut self, home: &Path, now_secs: i64, offset: i32) {
        let claude = home.join(".claude").join("projects");
        for path in files_with(&claude, "jsonl") {
            self.scan_jsonl(&path, "Claude Code", offset, claude_event);
        }
        let codex = home.join(".codex").join("sessions");
        for path in files_with(&codex, "jsonl") {
            self.scan_codex(&path, offset);
        }
        let gemini = home.join(".gemini").join("tmp");
        for path in files_with(&gemini, "json") {
            if path.components().any(|c| c.as_os_str() == "chats") {
                self.scan_messages(&path, "Gemini CLI", offset, gemini_events);
            }
        }
        let opencode = home
            .join(".local")
            .join("share")
            .join("opencode")
            .join("storage")
            .join("message");
        for path in files_with(&opencode, "json") {
            self.scan_messages(&path, "OpenCode", offset, opencode_events);
        }
        self.trim(now_secs, offset);
    }

    /// New lines of an append-only JSONL log.
    fn scan_jsonl(
        &mut self,
        path: &Path,
        tool: &str,
        offset: i32,
        parse: fn(&str, &mut FileMark) -> Option<Event>,
    ) {
        let key = path.to_string_lossy().into_owned();
        let mut mark = self.files.get(&key).cloned().unwrap_or_default();
        let Some(text) = read_from(path, &mut mark.offset) else {
            return;
        };
        for line in text.lines() {
            if let Some(event) = parse(line, &mut mark) {
                self.record(tool, &event, mark.last_ts, offset);
                if !event.is_task() {
                    mark.last_ts = event.ts;
                }
            }
        }
        self.files.insert(key, mark);
    }

    fn scan_codex(&mut self, path: &Path, offset: i32) {
        let key = path.to_string_lossy().into_owned();
        let mut mark = self.files.get(&key).cloned().unwrap_or_default();
        let Some(text) = read_from(path, &mut mark.offset) else {
            return;
        };
        // The model comes in a `turn_context` line before the counts.
        let mut model = if mark.last_id.is_empty() {
            "codex".to_owned()
        } else {
            mark.last_id.clone()
        };
        for line in text.lines() {
            if line.contains("\"turn_context\"") || line.contains("\"session_meta\"") {
                if let Ok(v) = serde_json::from_str::<Value>(line)
                    && let Some(m) = v.pointer("/payload/model").and_then(Value::as_str)
                {
                    model = m.to_owned();
                }
                continue;
            }
            if let Some(event) = codex_event(line, &model, &mut mark) {
                self.record("Codex CLI", &event, mark.last_ts, offset);
                if !event.is_task() {
                    mark.last_ts = event.ts;
                }
            }
        }
        mark.last_id = model;
        self.files.insert(key, mark);
    }

    /// New messages of a whole-file JSON log (`offset` = messages counted).
    fn scan_messages(
        &mut self,
        path: &Path,
        tool: &str,
        offset: i32,
        parse: fn(&Value) -> Vec<Event>,
    ) {
        let key = path.to_string_lossy().into_owned();
        let mut mark = self.files.get(&key).cloned().unwrap_or_default();
        let len = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        // `last_total` keeps the size read: an unchanged file is skipped.
        if len == mark.last_total && mark.offset > 0 {
            return;
        }
        let Some(value) = fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            return;
        };
        let events = parse(&value);
        let start = usize::try_from(mark.offset).unwrap_or(usize::MAX);
        for event in events.iter().skip(start) {
            self.record(tool, event, mark.last_ts, offset);
            if !event.is_task() {
                mark.last_ts = event.ts;
            }
        }
        mark.offset = events.len() as u64;
        mark.last_total = len;
        self.files.insert(key, mark);
    }
}

/// Loads `ai_usage.json`, reads what is new in the logs and saves it back.
/// Runs on the `ai-usage` thread.
pub fn scan_and_save() -> AiStats {
    let file = crate::config::paths::Paths::detect().map(|p| p.ai_usage_file());
    scan_and_save_in(dirs::home_dir(), file)
}

/// [`scan_and_save`] with the logs of `home` and its own `file` (the
/// benches never read the user's).
pub fn scan_and_save_in(home: Option<PathBuf>, file: Option<PathBuf>) -> AiStats {
    let loaded = file
        .as_deref()
        .and_then(|f| fs::read_to_string(f).ok())
        .and_then(|t| AiStats::from_json(&t));
    // A version 1 file has no tasks: the logs are read again from the
    // start and the file only adds what they lost.
    let legacy = loaded.as_ref().filter(|s| s.version != AI_VERSION).cloned();
    let mut stats = match loaded {
        Some(s) if s.version == AI_VERSION => s,
        _ => AiStats::default(),
    };
    let Some(home) = home else {
        return stats;
    };
    let now = std::time::SystemTime::now();
    let now_secs = now
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    let before = stats.clone();
    stats.scan(&home, now_secs, localtime::local_offset_secs(now));
    if let Some(old) = &legacy {
        stats.merge_missing(old);
    }
    if stats != before
        && let Some(file) = file
    {
        if let Some(dir) = file.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Err(err) = crate::config::init::write_atomic(&file, stats.to_json().as_bytes()) {
            log::warn!("ai usage: cannot save {}: {err}", file.display());
        }
    }
    stats
}

/// Files with `ext` under `dir`, recursively (none if it does not exist).
fn files_with(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(t) if t.is_dir() => stack.push(path),
                Ok(t) if t.is_file() && path.extension().is_some_and(|e| e == ext) => {
                    out.push(path);
                }
                _ => {}
            }
        }
    }
    out.sort();
    out
}

/// The complete lines of `path` after `offset`; moves `offset` past them.
/// A file shorter than `offset` was replaced: it is read again.
fn read_from(path: &Path, offset: &mut u64) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len < *offset {
        *offset = 0;
    }
    if len == *offset {
        return None;
    }
    file.seek(SeekFrom::Start(*offset)).ok()?;
    let mut bytes = Vec::with_capacity(usize::try_from(len - *offset).unwrap_or(0));
    file.read_to_end(&mut bytes).ok()?;
    // Only up to the last newline: a line being written waits.
    let end = bytes.iter().rposition(|&b| b == b'\n')? + 1;
    bytes.truncate(end);
    *offset += end as u64;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Unix seconds of an RFC 3339 time (`2026-08-15T22:55:27.062Z`,
/// `…+02:00`).
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    // Days from civil (Howard Hinnant).
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let mut t = days * 86_400 + h * 3_600 + mi * 60 + sec;
    // Zone: `Z` or `±HH:MM` after optional fractions.
    let rest = s
        .get(19..)?
        .trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    if let Some(sign) = rest.chars().next()
        && (sign == '+' || sign == '-')
    {
        let oh = rest.get(1..3)?.parse::<i64>().ok()?;
        let om = rest
            .get(4..6)
            .and_then(|m| m.parse::<i64>().ok())
            .unwrap_or(0);
        let off = oh * 3_600 + om * 60;
        t -= if sign == '+' { off } else { -off };
    }
    Some(t)
}

fn u(v: &Value, ptr: &str) -> u64 {
    v.pointer(ptr).and_then(Value::as_u64).unwrap_or(0)
}

/// An assistant message of Claude Code (one per message id), or a prompt
/// a person typed (a task): a `user` line whose content is text, not a
/// tool result, a command's output or a sub-agent's.
fn claude_event(line: &str, mark: &mut FileMark) -> Option<Event> {
    if line.contains("\"type\":\"user\"") && !line.contains("\"tool_result\"") {
        let v: Value = serde_json::from_str(line).ok()?;
        if v.get("type").and_then(Value::as_str) != Some("user")
            || v.get("isMeta").and_then(Value::as_bool) == Some(true)
            || v.get("isSidechain").and_then(Value::as_bool) == Some(true)
        {
            return None;
        }
        let content = v.pointer("/message/content")?;
        let text = match content {
            Value::String(s) => s.as_str(),
            Value::Array(parts) => parts
                .iter()
                .find(|p| p.get("type").and_then(Value::as_str) == Some("text"))
                .and_then(|p| p.get("text"))
                .and_then(Value::as_str)?,
            _ => return None,
        };
        let text = text.trim_start();
        if text.is_empty()
            || text.starts_with("<local-command")
            || text.starts_with("<command-message>")
            || text.starts_with("Caveat:")
        {
            return None;
        }
        let ts = parse_rfc3339(v.get("timestamp")?.as_str()?)?;
        return Some(Event::task(ts));
    }
    if !line.contains("\"usage\"") || !line.contains("\"assistant\"") {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    let msg = v.get("message")?;
    let usage = msg.get("usage")?;
    let id = msg.get("id").and_then(Value::as_str).unwrap_or_default();
    if !id.is_empty() && id == mark.last_id {
        return None;
    }
    mark.last_id = id.to_owned();
    let model = msg
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("claude")
        .to_owned();
    if model == "<synthetic>" {
        return None;
    }
    let ts = parse_rfc3339(v.get("timestamp")?.as_str()?)?;
    let write_1h = u(usage, "/cache_creation/ephemeral_1h_input_tokens");
    let mut out = Usage {
        input: u(usage, "/input_tokens"),
        output: u(usage, "/output_tokens"),
        cache_read: u(usage, "/cache_read_input_tokens"),
        cache_write: u(usage, "/cache_creation_input_tokens"),
        messages: 1,
        ..Usage::default()
    };
    out.cost_micros = match v.get("costUSD").and_then(Value::as_f64) {
        Some(usd) => (usd * 1_000_000.0).round() as u64,
        None => cost_micros(&model, &out, write_1h),
    };
    Some(Event {
        ts,
        model,
        usage: out,
    })
}

/// A `token_count` event of Codex (the last turn's usage), or a
/// `user_message` event (a task).
fn codex_event(line: &str, model: &str, mark: &mut FileMark) -> Option<Event> {
    if line.contains("\"user_message\"") {
        let v: Value = serde_json::from_str(line).ok()?;
        if v.pointer("/payload/type").and_then(Value::as_str) != Some("user_message") {
            return None;
        }
        let ts = parse_rfc3339(v.get("timestamp")?.as_str()?)?;
        return Some(Event::task(ts));
    }
    if !line.contains("\"token_count\"") {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    let info = v.pointer("/payload/info")?;
    let total = u(info, "/total_token_usage/total_tokens");
    if total == 0 || total == mark.last_total {
        return None;
    }
    mark.last_total = total;
    let last = info.get("last_token_usage")?;
    let cached = u(last, "/cached_input_tokens");
    let mut out = Usage {
        input: u(last, "/input_tokens").saturating_sub(cached),
        output: u(last, "/output_tokens"),
        cache_read: cached,
        messages: 1,
        ..Usage::default()
    };
    out.cost_micros = cost_micros(model, &out, 0);
    let ts = parse_rfc3339(v.get("timestamp")?.as_str()?)?;
    Some(Event {
        ts,
        model: model.to_owned(),
        usage: out,
    })
}

/// The `gemini` messages of a Gemini CLI chat file.
fn gemini_events(v: &Value) -> Vec<Event> {
    let Some(messages) = v.get("messages").and_then(Value::as_array) else {
        return Vec::new();
    };
    messages
        .iter()
        .filter_map(|m| {
            let kind = m.get("type").and_then(Value::as_str);
            if kind == Some("user") {
                let ts = parse_rfc3339(m.get("timestamp")?.as_str()?)?;
                return Some(Event::task(ts));
            }
            if kind != Some("gemini") {
                return None;
            }
            let tokens = m.get("tokens")?;
            let cached = u(tokens, "/cached");
            let model = m
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or("gemini")
                .to_owned();
            let mut out = Usage {
                input: u(tokens, "/input").saturating_sub(cached),
                output: u(tokens, "/output") + u(tokens, "/thoughts"),
                cache_read: cached,
                messages: 1,
                ..Usage::default()
            };
            out.cost_micros = cost_micros(&model, &out, 0);
            let ts = parse_rfc3339(m.get("timestamp")?.as_str()?)?;
            Some(Event {
                ts,
                model,
                usage: out,
            })
        })
        .collect()
}

/// An OpenCode assistant message file (its own cost).
fn opencode_events(v: &Value) -> Vec<Event> {
    if v.get("role").and_then(Value::as_str) == Some("user") {
        let ms = v
            .pointer("/time/created")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        return if ms > 0 {
            vec![Event::task(ms / 1_000)]
        } else {
            Vec::new()
        };
    }
    if v.get("role").and_then(Value::as_str) != Some("assistant") {
        return Vec::new();
    }
    let Some(tokens) = v.get("tokens") else {
        return Vec::new();
    };
    let provider = v.get("providerID").and_then(Value::as_str).unwrap_or("");
    let model = v
        .get("modelID")
        .and_then(Value::as_str)
        .unwrap_or("opencode");
    let model = if is_local_provider(provider) {
        format!("local:{model}")
    } else {
        model.to_owned()
    };
    let ms = v
        .pointer("/time/completed")
        .or_else(|| v.pointer("/time/created"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if ms == 0 {
        return Vec::new();
    }
    let usage = Usage {
        input: u(tokens, "/input"),
        output: u(tokens, "/output") + u(tokens, "/reasoning"),
        cache_read: u(tokens, "/cache/read"),
        cache_write: u(tokens, "/cache/write"),
        cost_micros: v
            .get("cost")
            .and_then(Value::as_f64)
            .map_or(0, |c| (c * 1_000_000.0).round() as u64),
        messages: 1,
        active_secs: 0,
        tasks: 0,
    };
    vec![Event {
        ts: ms / 1_000,
        model,
        usage,
    }]
}

fn is_local_provider(provider: &str) -> bool {
    matches!(
        provider,
        "ollama" | "lmstudio" | "llama.cpp" | "llamacpp" | "local" | "vllm"
    )
}

/// Who serves a model: `Anthropic`, `OpenAI`, `Google`, `Local` or `Other`.
pub fn provider_of(model: &str) -> &'static str {
    let m = model.to_ascii_lowercase();
    if m.starts_with("local:") {
        "Local"
    } else if m.contains("claude") {
        "Anthropic"
    } else if m.contains("gpt")
        || m.contains("codex")
        || m.starts_with('o') && m[1..].starts_with(char::is_numeric)
    {
        "OpenAI"
    } else if m.contains("gemini") {
        "Google"
    } else {
        "Other"
    }
}

/// List prices in USD per million tokens: input, output, cache read.
/// Cache writes cost 1.25× input (5 minutes) or 2× (1 hour).
fn price(model: &str) -> Option<(f64, f64, f64)> {
    let m = model.to_ascii_lowercase();
    let claude = |name: &str| m.contains(name);
    Some(if m.starts_with("local:") {
        (0.0, 0.0, 0.0)
    } else if claude("fable-5-2") || claude("mythos-5-2") {
        (8.0, 40.0, 0.2)
    } else if claude("fable-5-1") || claude("mythos-5-1") {
        (10.0, 50.0, 0.25)
    } else if claude("fable-5") || claude("mythos-5") {
        (10.0, 50.0, 1.0)
    } else if claude("opus-5-5") {
        (4.0, 20.0, 0.2)
    } else if claude("opus-5")
        || claude("opus-4-5")
        || claude("opus-4-6")
        || claude("opus-4-7")
        || claude("opus-4-8")
    {
        (5.0, 25.0, 0.5)
    } else if claude("opus-4") || claude("opus-3") {
        (15.0, 75.0, 1.5)
    } else if claude("sonnet-5-5") {
        (2.0, 10.0, 0.1)
    } else if claude("sonnet-5") {
        (2.0, 10.0, 0.2)
    } else if claude("sonnet") {
        (3.0, 15.0, 0.3)
    } else if claude("haiku-5-5") {
        (0.1, 0.5, 0.01)
    } else if claude("haiku-4") {
        (1.0, 5.0, 0.1)
    } else if claude("haiku") {
        (0.8, 4.0, 0.08)
    } else if m.contains("gpt-5") && m.contains("nano") {
        (0.05, 0.4, 0.005)
    } else if m.contains("gpt-5") && m.contains("mini") {
        (0.25, 2.0, 0.025)
    } else if m.contains("gpt-5") || m.contains("codex") {
        (1.25, 10.0, 0.125)
    } else if m.contains("gpt-4.1") {
        (2.0, 8.0, 0.5)
    } else if m.contains("o4-mini") {
        (1.1, 4.4, 0.275)
    } else if m.contains("gemini-2.5-pro") {
        (1.25, 10.0, 0.31)
    } else if m.contains("gemini-2.5-flash-lite") {
        (0.1, 0.4, 0.025)
    } else if m.contains("gemini-2.5-flash") {
        (0.3, 2.5, 0.075)
    } else {
        return None;
    })
}

/// Estimated cost of `usage` with `model` (`write_1h`: cache writes that
/// were for one hour).
fn cost_micros(model: &str, usage: &Usage, write_1h: u64) -> u64 {
    let Some((input, output, read)) = price(model) else {
        return 0;
    };
    let write_1h = write_1h.min(usage.cache_write);
    let write_5m = usage.cache_write - write_1h;
    // 1 USD per million tokens = 1 micro-USD per token.
    let micros = usage.input as f64 * input
        + usage.output as f64 * output
        + usage.cache_read as f64 * read
        + write_5m as f64 * input * 1.25
        + write_1h as f64 * input * 2.0;
    micros.round() as u64
}

/// Formats a token count: `950`, `12.3K`, `4.5M`, `1.2B`.
pub fn format_tokens(n: u64) -> String {
    let f = n as f64;
    if n < 1_000 {
        n.to_string()
    } else if n < 1_000_000 {
        format!("{:.1}K", f / 1e3)
    } else if n < 1_000_000_000 {
        format!("{:.1}M", f / 1e6)
    } else {
        format!("{:.1}B", f / 1e9)
    }
}

/// Formats a cost: `$0.42`, `$1,234`.
pub fn format_cost(usd: f64) -> String {
    if usd < 100.0 {
        format!("${usd:.2}")
    } else {
        let whole = usd.round() as u64;
        let s = whole.to_string();
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        format!("${out}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn rfc3339() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_rfc3339("2026-08-15T22:55:27.062Z"),
            Some(1_786_834_527)
        );
        assert_eq!(parse_rfc3339("1970-01-01T02:00:00+02:00"), Some(0));
        assert_eq!(parse_rfc3339("nope"), None);
    }

    #[test]
    fn prices_and_costs() {
        let usage = Usage {
            input: 1_000_000,
            output: 1_000_000,
            ..Usage::default()
        };
        assert_eq!(cost_micros("claude-opus-5-5", &usage, 0), 24_000_000);
        assert_eq!(cost_micros("claude-sonnet-4-6", &usage, 0), 18_000_000);
        assert_eq!(cost_micros("claude-opus-4-20250514", &usage, 0), 90_000_000);
        assert_eq!(cost_micros("local:llama3", &usage, 0), 0);
        assert_eq!(cost_micros("mystery-model", &usage, 0), 0);
        let writes = Usage {
            cache_write: 1_000_000,
            ..Usage::default()
        };
        // Half 1 h (2×), half 5 min (1.25×) at $4.
        assert_eq!(cost_micros("claude-opus-5-5", &writes, 500_000), 6_500_000);
        assert_eq!(provider_of("gpt-5-codex"), "OpenAI");
        assert_eq!(provider_of("o3"), "OpenAI");
        assert_eq!(provider_of("claude-haiku-5-5"), "Anthropic");
        assert_eq!(provider_of("local:qwen"), "Local");
        assert_eq!(format_tokens(12_345), "12.3K");
        assert_eq!(format_cost(1234.4), "$1,234");
        assert_eq!(format_cost(0.4), "$0.40");
    }

    #[test]
    fn scans_claude_and_codex_logs_incrementally() {
        let home = std::env::temp_dir().join(format!("xlr8-ai-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let claude = home.join(".claude").join("projects").join("p");
        fs::create_dir_all(&claude).unwrap();
        let line = |id: &str, ts: &str| {
            format!(
                r#"{{"type":"assistant","timestamp":"{ts}","message":{{"id":"{id}","model":"claude-sonnet-4-6","role":"assistant","usage":{{"input_tokens":100,"output_tokens":10,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}"#
            )
        };
        let file = claude.join("s.jsonl");
        let mut f = fs::File::create(&file).unwrap();
        // Two prompts are tasks; a tool result and a meta line are not.
        writeln!(f, r#"{{"type":"user","timestamp":"2026-01-01T09:59:00Z","message":{{"role":"user","content":"fix the bug"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","timestamp":"2026-01-01T09:59:30Z","isMeta":true,"message":{{"role":"user","content":"Caveat"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","timestamp":"2026-01-01T10:00:30Z","message":{{"role":"user","content":[{{"type":"tool_result","content":"ok"}}]}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","timestamp":"2026-01-01T10:00:40Z","message":{{"role":"user","content":[{{"type":"text","text":"and the tests"}}]}}}}"#).unwrap();
        // The same message twice (two content blocks) counts once.
        writeln!(f, "{}", line("a", "2026-01-01T10:00:00Z")).unwrap();
        writeln!(f, "{}", line("a", "2026-01-01T10:00:00Z")).unwrap();
        writeln!(f, "{}", line("b", "2026-01-01T10:01:00Z")).unwrap();
        drop(f);
        let codex = home.join(".codex").join("sessions");
        fs::create_dir_all(&codex).unwrap();
        fs::write(
            codex.join("r.jsonl"),
            concat!(
                r#"{"timestamp":"2026-01-01T11:00:00Z","type":"turn_context","payload":{"model":"gpt-5-codex"}}"#,
                "\n",
                r#"{"timestamp":"2026-01-01T11:00:05Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":300},"last_token_usage":{"input_tokens":250,"cached_input_tokens":50,"output_tokens":50}}}}"#,
                "\n",
                r#"{"timestamp":"2026-01-01T11:00:06Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":300},"last_token_usage":{"input_tokens":250,"cached_input_tokens":50,"output_tokens":50}}}}"#,
                "\n"
            ),
        )
        .unwrap();

        let mut stats = AiStats::default();
        let now = parse_rfc3339("2026-01-02T00:00:00Z").unwrap();
        stats.scan(&home, now, 0);
        let day = stats.days.get("2026-01-01").unwrap();
        let c = day.get("Claude Code").unwrap();
        assert_eq!(
            (c.messages, c.input, c.output, c.active_secs, c.tasks),
            (2, 200, 20, 60, 2)
        );
        assert_eq!(stats.day_tasks("2026-01-01"), 2);
        assert_eq!(c.tokens_per_task(), Some(110));
        let x = day.get("Codex CLI").unwrap();
        assert_eq!(
            (x.messages, x.input, x.cache_read, x.output),
            (1, 200, 50, 50)
        );
        assert!(stats.models.contains_key("gpt-5-codex"));
        assert_eq!(stats.hours[10], 220);

        // A second scan reads only what is new.
        let mut f = fs::OpenOptions::new().append(true).open(&file).unwrap();
        writeln!(f, "{}", line("c", "2026-01-01T10:02:00Z")).unwrap();
        drop(f);
        stats.scan(&home, now, 0);
        let c = stats.days["2026-01-01"]["Claude Code"];
        assert_eq!((c.messages, c.active_secs), (3, 120));
        let json = stats.to_json();
        assert_eq!(AiStats::from_json(&json), Some(stats.clone()));
        // A version 1 file keeps the days its logs lost.
        let mut old = AiStats {
            version: 1,
            ..AiStats::default()
        };
        old.days
            .entry("2025-06-01".to_owned())
            .or_default()
            .insert("Claude Code".to_owned(), Usage::default());
        old.days.insert("2026-01-01".to_owned(), BTreeMap::new());
        stats.merge_missing(&old);
        assert!(stats.days.contains_key("2025-06-01"));
        assert_eq!(stats.day_tasks("2026-01-01"), 2);
        let _ = fs::remove_dir_all(&home);
    }
}
