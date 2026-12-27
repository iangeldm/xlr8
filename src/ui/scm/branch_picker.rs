//! The branch picker of the Source Control panel (SPEC 17): opened from the
//! branch chip (and «Git: Checkout to…»). Fuzzy search (the palette's
//! [`FuzzyQuery`]) over «Create new branch…», «Create new branch from…»,
//! the local branches (with `↓N ↑M` and the age of their last commit), the
//! remote ones and the tags.

use crate::config::theme::Theme;
use crate::git::RepoInfo;
use crate::input::reach::Reach;
use crate::renderer::Renderer;
use crate::ui::design::*;
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::palette::FuzzyQuery;
use crate::ui::primitives::UiDrawList;
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::text::TextCache;
use crate::ui::widgets::{self, Painter};

/// Rows shown before the list scrolls.
pub const MAX_VISIBLE_ROWS: usize = 10;

/// What a row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickKind {
    CreateBranch,
    CreateBranchFrom,
    Local,
    Remote,
    Tag,
    /// A remote (`origin`), with its URL as detail.
    RemoteName,
    /// A plain choice (Private, Public).
    Choice,
}

/// One row of the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickItem {
    pub kind: PickKind,
    /// The ref (`main`, `origin/main`, `v1.0`), or the fixed entry's text.
    pub name: String,
    /// `↓1 ↑2 · 3 days ago`, `remote branch`, `tag`.
    pub detail: String,
    /// The checked-out branch.
    pub current: bool,
}

/// What the picker is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickPurpose {
    /// Checkout (with the «Create…» entries).
    Checkout,
    /// «Branch: Rename…»: a local branch, then its new name.
    Rename,
    /// «Branch: Delete…»: a local branch other than the current one.
    Delete,
    /// A remote for Push, Pull or Publish without an upstream.
    ChooseRemote,
    /// «Remote: Remove…».
    RemoveRemote,
    /// «Remote: Rename…»: a remote, then its new name.
    RenameRemote,
    /// «Remote: Add…»: a name, then the URL.
    AddRemote,
    /// «Branch: Merge into current…».
    Merge,
    /// «Branch: Rebase current onto…».
    Rebase,
    /// «Stash…»: an optional message.
    Stash { include_untracked: bool },
    /// «Tags: Create…»: a name, then an optional message.
    CreateTag,
    /// «Tags: Delete…»: a tag.
    DeleteTag,
    /// «Clone Repository»: the URL (the folder comes next, natively).
    Clone,
    /// «Publish Repository»: name, description, visibility.
    Publish,
}

/// Where the picker is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickStep {
    /// Choosing where to go (or to create a branch).
    Pick,
    /// «Create new branch from…»: choosing the base.
    PickFrom,
    /// Typing the new branch's name (`from`: its base, HEAD when `None`).
    NewName { from: Option<String> },
    /// Typing the new name of branch `from`.
    RenameTo { from: String },
    /// Typing the new name of remote `from`.
    RemoteRenameTo { from: String },
    /// Typing a new remote's name.
    RemoteName,
    /// Typing the optional message of a stash.
    StashMessage,
    /// Typing a clone's URL.
    CloneUrl,
    /// Typing the GitHub repository's name (`org/name` accepted).
    PublishName,
    /// Typing its optional description.
    PublishDescription { name: String },
    /// Choosing Private or Public.
    PublishVisibility {
        name: String,
        description: Option<String>,
    },
    /// Typing a new tag's name.
    TagName,
    /// Typing the optional message of new tag `name` (annotated with one).
    TagMessage { name: String },
    /// Typing the URL of new remote `name`.
    RemoteUrl { name: String },
}

/// What accepting a row asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickOutcome {
    /// Nothing more (the picker moved to another step).
    Stay,
    Checkout(String),
    Create {
        name: String,
        from: Option<String>,
    },
    Rename {
        from: String,
        to: String,
    },
    Delete(String),
    Merge(String),
    Rebase(String),
    Stash {
        message: Option<String>,
        include_untracked: bool,
    },
    CreateTag {
        name: String,
        message: Option<String>,
    },
    DeleteTag(String),
    Clone(String),
    Publish {
        name: String,
        description: Option<String>,
        private: bool,
    },
    Remote(String),
    RemoveRemote(String),
    RenameRemote {
        from: String,
        to: String,
    },
    AddRemote {
        name: String,
        url: String,
    },
}

#[derive(Debug, Clone)]
pub struct BranchPicker {
    pub purpose: PickPurpose,
    pub step: PickStep,
    pub query: String,
    /// Every ref (no fixed entries).
    refs: Vec<PickItem>,
    /// What is listed now (fixed entries included in [`PickStep::Pick`]).
    pub items: Vec<PickItem>,
    pub selected: usize,
    pub scroll: usize,
    pub modal_rect: Rect,
    pub list_rect: Rect,
}

/// `3 days ago`, `just now`, `2 years ago` for `time` (Unix seconds).
pub fn relative_time(time: i64, now: i64) -> String {
    let secs = (now - time).max(0);
    let (n, unit) = match secs {
        0..60 => return "just now".to_owned(),
        60..3_600 => (secs / 60, "minute"),
        3_600..86_400 => (secs / 3_600, "hour"),
        86_400..604_800 => (secs / 86_400, "day"),
        604_800..2_629_746 => (secs / 604_800, "week"),
        2_629_746..31_556_952 => (secs / 2_629_746, "month"),
        _ => (secs / 31_556_952, "year"),
    };
    if n == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{n} {unit}s ago")
    }
}

/// A typed name as a valid-looking branch name: spaces become `-`.
pub fn branch_name(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join("-")
}

impl BranchPicker {
    /// The picker over `info`'s refs; `now` dates the branches.
    pub fn new(info: &RepoInfo, now: i64) -> Self {
        let current = info.head.branch();
        let mut refs = Vec::new();
        let mut locals: Vec<_> = info.branches.iter().filter(|b| !b.remote).collect();
        // The checked-out branch first, then the most recent.
        locals.sort_by_key(|b| (Some(b.name.as_str()) != current, -b.last_commit_time));
        for b in locals {
            let mut detail = String::new();
            if b.upstream.is_some() && b.ahead + b.behind > 0 {
                detail.push_str(&format!("\u{2193}{} \u{2191}{} \u{b7} ", b.behind, b.ahead));
            }
            detail.push_str(&relative_time(b.last_commit_time, now));
            refs.push(PickItem {
                kind: PickKind::Local,
                name: b.name.clone(),
                detail,
                current: Some(b.name.as_str()) == current,
            });
        }
        let mut remotes: Vec<_> = info.branches.iter().filter(|b| b.remote).collect();
        remotes.sort_by_key(|b| -b.last_commit_time);
        for b in remotes {
            refs.push(PickItem {
                kind: PickKind::Remote,
                name: b.name.clone(),
                detail: format!(
                    "remote branch \u{b7} {}",
                    relative_time(b.last_commit_time, now)
                ),
                current: false,
            });
        }
        for tag in &info.tags {
            refs.push(PickItem {
                kind: PickKind::Tag,
                name: tag.clone(),
                detail: "tag".to_owned(),
                current: false,
            });
        }
        let mut picker = Self {
            purpose: PickPurpose::Checkout,
            step: PickStep::Pick,
            query: String::new(),
            refs,
            items: Vec::new(),
            selected: 0,
            scroll: 0,
            modal_rect: Rect::default(),
            list_rect: Rect::default(),
        };
        picker.refilter();
        picker
    }

    /// «Branch: Create…» (`from_ref: false`: straight to the name) or
    /// «Branch: Create from…» (the base first).
    pub fn create(info: &RepoInfo, now: i64, from_ref: bool) -> Self {
        let mut picker = Self::new(info, now);
        picker.step = if from_ref {
            PickStep::PickFrom
        } else {
            PickStep::NewName { from: None }
        };
        picker.refilter();
        picker
    }

    /// The local branches only, for [`PickPurpose::Rename`] or
    /// [`PickPurpose::Delete`] (which leaves the current one out).
    pub fn for_branches(info: &RepoInfo, now: i64, purpose: PickPurpose) -> Self {
        let mut picker = Self::new(info, now);
        picker.purpose = purpose;
        picker.refs.retain(|r| {
            r.kind == PickKind::Local && !(purpose == PickPurpose::Delete && r.current)
        });
        picker.refilter();
        picker
    }

    /// Branches (local but the current, remote) and tags to merge into or
    /// rebase the current branch onto.
    pub fn for_merge(info: &RepoInfo, now: i64, purpose: PickPurpose) -> Self {
        let mut picker = Self::new(info, now);
        picker.purpose = purpose;
        picker.refs.retain(|r| !r.current);
        picker.refilter();
        picker
    }

    /// «Tags: Create…» (name, then message) or «Tags: Delete…» (the tags).
    pub fn for_tags(info: &RepoInfo, purpose: PickPurpose) -> Self {
        let mut picker = Self::new(info, 0);
        picker.purpose = purpose;
        picker.refs.retain(|r| r.kind == PickKind::Tag);
        if purpose == PickPurpose::CreateTag {
            picker.step = PickStep::TagName;
        }
        picker.refilter();
        picker
    }

    /// «Clone Repository» (the URL) or «Publish Repository» (its name
    /// starts as `default_name`).
    pub fn for_repo(purpose: PickPurpose, default_name: &str) -> Self {
        let mut picker = Self::stash_message(false);
        picker.purpose = purpose;
        picker.step = if purpose == PickPurpose::Clone {
            PickStep::CloneUrl
        } else {
            picker.query = default_name.to_owned();
            PickStep::PublishName
        };
        picker
    }

    /// «Stash…»: just the optional message.
    pub fn stash_message(include_untracked: bool) -> Self {
        let info = RepoInfo {
            head: crate::git::HeadState::Detached(String::new()),
            commit: String::new(),
            upstream: None,
            ahead: 0,
            behind: 0,
            operation: None,
            branches: Vec::new(),
            tags: Vec::new(),
            remotes: Vec::new(),
            stashes: Vec::new(),
        };
        let mut picker = Self::new(&info, 0);
        picker.purpose = PickPurpose::Stash { include_untracked };
        picker.step = PickStep::StashMessage;
        picker.refilter();
        picker
    }

    /// The remotes of `info`, for the remote purposes; [`PickPurpose::AddRemote`]
    /// starts on the name.
    pub fn for_remotes(info: &RepoInfo, purpose: PickPurpose) -> Self {
        let mut picker = Self::new(info, 0);
        picker.purpose = purpose;
        picker.refs = info
            .remotes
            .iter()
            .map(|r| PickItem {
                kind: PickKind::RemoteName,
                name: r.name.clone(),
                detail: r.fetch_url.clone(),
                current: false,
            })
            .collect();
        if purpose == PickPurpose::AddRemote {
            picker.step = PickStep::RemoteName;
        }
        picker.refilter();
        picker
    }

    /// The rows for the query: fixed entries first (in [`PickStep::Pick`]),
    /// then the matching refs, best first (ties keep their order).
    pub fn refilter(&mut self) {
        self.selected = 0;
        self.scroll = 0;
        if matches!(
            self.step,
            PickStep::NewName { .. }
                | PickStep::RenameTo { .. }
                | PickStep::RemoteRenameTo { .. }
                | PickStep::RemoteName
                | PickStep::RemoteUrl { .. }
                | PickStep::StashMessage
                | PickStep::TagName
                | PickStep::TagMessage { .. }
                | PickStep::CloneUrl
                | PickStep::PublishName
                | PickStep::PublishDescription { .. }
        ) {
            self.items.clear();
            return;
        }
        let mut items = Vec::new();
        if let PickStep::PublishVisibility { .. } = self.step {
            for (name, detail) in [
                ("Private", "Only you and the people you add can see it"),
                ("Public", "Anyone on the internet can see it"),
            ] {
                items.push(PickItem {
                    kind: PickKind::Choice,
                    name: name.to_owned(),
                    detail: detail.to_owned(),
                    current: false,
                });
            }
            self.items = items;
            return;
        }
        let fixed = self.step == PickStep::Pick && self.purpose == PickPurpose::Checkout;
        if fixed {
            items.push(PickItem {
                kind: PickKind::CreateBranch,
                name: "Create new branch\u{2026}".to_owned(),
                detail: String::new(),
                current: false,
            });
            items.push(PickItem {
                kind: PickKind::CreateBranchFrom,
                name: "Create new branch from\u{2026}".to_owned(),
                detail: String::new(),
                current: false,
            });
        }
        let query = FuzzyQuery::new(&self.query);
        let mut buf = Vec::new();
        let mut scored: Vec<(i32, usize)> = self
            .refs
            .iter()
            .enumerate()
            .filter_map(|(i, r)| query.score(&r.name, &mut buf).map(|s| (s, i)))
            .collect();
        scored.sort_by_key(|&(s, i)| (-s, i));
        items.extend(scored.into_iter().map(|(_, i)| self.refs[i].clone()));
        // With a query, the first ref is selected (not «Create…»).
        if !self.query.trim().is_empty() && items.len() > 2 && fixed {
            self.selected = 2;
        }
        self.items = items;
    }

    pub fn move_by(&mut self, delta: isize) {
        if self.items.is_empty() {
            return;
        }
        let n = self.items.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(n) as usize;
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + MAX_VISIBLE_ROWS {
            self.scroll = self.selected + 1 - MAX_VISIBLE_ROWS;
        }
    }

    pub fn type_text(&mut self, text: &str) {
        self.query.push_str(text);
        self.refilter();
    }

    pub fn backspace(&mut self, reach: Reach) {
        reach.pop(&mut self.query);
        self.refilter();
    }

    /// `Esc`: back to the first step, `false` when already there (close).
    pub fn back(&mut self) -> bool {
        if self.step == PickStep::Pick {
            return false;
        }
        if self.purpose != PickPurpose::Checkout
            && !matches!(
                self.step,
                PickStep::RenameTo { .. } | PickStep::RemoteRenameTo { .. }
            )
        {
            return false;
        }
        self.step = PickStep::Pick;
        self.query.clear();
        self.refilter();
        true
    }

    /// `Enter` (or a click) on the selected row.
    pub fn accept(&mut self) -> PickOutcome {
        match &self.step {
            PickStep::RemoteRenameTo { from } => {
                let to = branch_name(&self.query);
                if to.is_empty() || &to == from {
                    return PickOutcome::Stay;
                }
                return PickOutcome::RenameRemote {
                    from: from.clone(),
                    to,
                };
            }
            PickStep::CloneUrl => {
                let url = self.query.trim();
                if url.is_empty() {
                    return PickOutcome::Stay;
                }
                return PickOutcome::Clone(url.to_owned());
            }
            PickStep::PublishName => {
                // `org/name` keeps its slash; spaces become dashes.
                let name = branch_name(&self.query);
                if name.is_empty() {
                    return PickOutcome::Stay;
                }
                self.step = PickStep::PublishDescription { name };
                self.query.clear();
                self.refilter();
                return PickOutcome::Stay;
            }
            PickStep::PublishDescription { name } => {
                let description = self.query.trim();
                self.step = PickStep::PublishVisibility {
                    name: name.clone(),
                    description: (!description.is_empty()).then(|| description.to_owned()),
                };
                self.query.clear();
                self.refilter();
                return PickOutcome::Stay;
            }
            PickStep::PublishVisibility { name, description } => {
                return PickOutcome::Publish {
                    name: name.clone(),
                    description: description.clone(),
                    private: self.selected == 0,
                };
            }
            PickStep::TagName => {
                let name = branch_name(&self.query);
                if name.is_empty() {
                    return PickOutcome::Stay;
                }
                self.step = PickStep::TagMessage { name };
                self.query.clear();
                self.refilter();
                return PickOutcome::Stay;
            }
            PickStep::TagMessage { name } => {
                let message = self.query.trim();
                return PickOutcome::CreateTag {
                    name: name.clone(),
                    message: (!message.is_empty()).then(|| message.to_owned()),
                };
            }
            PickStep::StashMessage => {
                let include_untracked = matches!(
                    self.purpose,
                    PickPurpose::Stash {
                        include_untracked: true
                    }
                );
                let message = self.query.trim();
                return PickOutcome::Stash {
                    message: (!message.is_empty()).then(|| message.to_owned()),
                    include_untracked,
                };
            }
            PickStep::RemoteName => {
                let name = branch_name(&self.query);
                if name.is_empty() {
                    return PickOutcome::Stay;
                }
                self.step = PickStep::RemoteUrl { name };
                self.query.clear();
                self.refilter();
                return PickOutcome::Stay;
            }
            PickStep::RemoteUrl { name } => {
                let url = self.query.trim().to_owned();
                if url.is_empty() {
                    return PickOutcome::Stay;
                }
                return PickOutcome::AddRemote {
                    name: name.clone(),
                    url,
                };
            }
            _ => {}
        }
        if let PickStep::RenameTo { from } = &self.step {
            let to = branch_name(&self.query);
            if to.is_empty() || &to == from {
                return PickOutcome::Stay;
            }
            return PickOutcome::Rename {
                from: from.clone(),
                to,
            };
        }
        if let PickStep::NewName { from } = &self.step {
            let name = branch_name(&self.query);
            if name.is_empty() {
                return PickOutcome::Stay;
            }
            return PickOutcome::Create {
                name,
                from: from.clone(),
            };
        }
        let Some(item) = self.items.get(self.selected).cloned() else {
            return PickOutcome::Stay;
        };
        match (item.kind, &self.step) {
            (PickKind::CreateBranch, _) => {
                self.step = PickStep::NewName { from: None };
                self.query.clear();
                self.refilter();
                PickOutcome::Stay
            }
            (PickKind::CreateBranchFrom, _) => {
                self.step = PickStep::PickFrom;
                self.query.clear();
                self.refilter();
                PickOutcome::Stay
            }
            (_, PickStep::PickFrom) => {
                self.step = PickStep::NewName {
                    from: Some(item.name),
                };
                self.query.clear();
                self.refilter();
                PickOutcome::Stay
            }
            _ => match self.purpose {
                PickPurpose::Checkout => PickOutcome::Checkout(item.name),
                PickPurpose::Delete => PickOutcome::Delete(item.name),
                PickPurpose::ChooseRemote => PickOutcome::Remote(item.name),
                PickPurpose::Merge => PickOutcome::Merge(item.name),
                PickPurpose::Stash { .. }
                | PickPurpose::CreateTag
                | PickPurpose::Clone
                | PickPurpose::Publish => PickOutcome::Stay,
                PickPurpose::DeleteTag => PickOutcome::DeleteTag(item.name),
                PickPurpose::Rebase => PickOutcome::Rebase(item.name),
                PickPurpose::RemoveRemote => PickOutcome::RemoveRemote(item.name),
                PickPurpose::RenameRemote => {
                    self.query = item.name.clone();
                    self.step = PickStep::RemoteRenameTo { from: item.name };
                    self.refilter();
                    PickOutcome::Stay
                }
                PickPurpose::AddRemote => PickOutcome::Stay,
                PickPurpose::Rename => {
                    // The new name starts as the old one.
                    self.query = item.name.clone();
                    self.step = PickStep::RenameTo { from: item.name };
                    self.refilter();
                    PickOutcome::Stay
                }
            },
        }
    }

    /// Placeholder of the search field.
    fn placeholder(&self) -> String {
        match &self.step {
            PickStep::Pick => match self.purpose {
                PickPurpose::Checkout => "Select a branch or tag to checkout".to_owned(),
                PickPurpose::Rename => "Select a branch to rename".to_owned(),
                PickPurpose::Delete => "Select a branch to delete".to_owned(),
                PickPurpose::ChooseRemote => "Select a remote".to_owned(),
                PickPurpose::Merge => "Select a branch to merge into the current one".to_owned(),
                PickPurpose::Stash { .. }
                | PickPurpose::CreateTag
                | PickPurpose::Clone
                | PickPurpose::Publish => String::new(),
                PickPurpose::DeleteTag => "Select a tag to delete".to_owned(),
                PickPurpose::Rebase => "Select a branch to rebase the current one onto".to_owned(),
                PickPurpose::RemoveRemote => "Select a remote to remove".to_owned(),
                PickPurpose::RenameRemote => "Select a remote to rename".to_owned(),
                PickPurpose::AddRemote => String::new(),
            },
            PickStep::RemoteRenameTo { from } => format!("New name for remote {from}"),
            PickStep::RemoteName => "Remote name (for example origin)".to_owned(),
            PickStep::CloneUrl => {
                "Repository URL to clone (Enter, then choose the folder)".to_owned()
            }
            PickStep::PublishName => "GitHub repository name (name or org/name)".to_owned(),
            PickStep::PublishDescription { name } => {
                format!("Description of {name}, optional")
            }
            PickStep::PublishVisibility { name, .. } => format!("Visibility of {name}"),
            PickStep::TagName => "Tag name (on HEAD)".to_owned(),
            PickStep::TagMessage { name } => {
                format!("Message for {name}, optional (with one: an annotated tag)")
            }
            PickStep::StashMessage => match self.purpose {
                PickPurpose::Stash {
                    include_untracked: true,
                } => {
                    "Stash message, optional (untracked files included; Enter to stash)".to_owned()
                }
                _ => "Stash message, optional (Enter to stash)".to_owned(),
            },
            PickStep::RemoteUrl { name } => format!("URL of {name} (https:// or git@\u{2026})"),
            PickStep::RenameTo { from } => format!("New name for {from}"),
            PickStep::PickFrom => "Select a ref to create the branch from".to_owned(),
            PickStep::NewName { from: None } => {
                "Branch name (Enter to create and checkout)".to_owned()
            }
            PickStep::NewName { from: Some(from) } => {
                format!("Branch name, from {from} (Enter to create and checkout)")
            }
        }
    }
}

/// Draws the picker (a palette-like modal) and its hit regions.
#[allow(clippy::too_many_arguments)]
pub fn render_picker(
    picker: &mut BranchPicker,
    ui_state: &UiState,
    theme: &Theme,
    viewport: Rect,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) {
    if viewport.w <= 0.0 || viewport.h <= 0.0 {
        return;
    }
    out.finish_layer();
    let mut p = Painter::new(renderer, text_cache, out, theme, scale);
    let t = *p.tokens();
    let style = p.design.elevation(Elevation::Overlay);
    if let Some(scrim) = style.scrim {
        p.rect(viewport, scrim, None, 0.0, viewport);
    }
    let margin = p.s(SPACE[7]);
    let modal_w = p
        .s(PALETTE_W)
        .min((viewport.w - margin).max(p.s(MIN_DIALOG_W)));
    let input_h = p.s(metric_input_h() + SPACE[3]);
    let row_h = p.s(metric_row_h());
    let list_pad = p.s(SPACE[2]);
    let line = p.hairline();
    let rows = picker.items.len().min(MAX_VISIBLE_ROWS);
    let list_h = if rows == 0 {
        0.0
    } else {
        rows as f32 * row_h + list_pad * 2.0
    };
    let modal_h = (input_h + if rows > 0 { line } else { 0.0 } + list_h)
        .min((viewport.h - margin).max(p.s(MIN_POPUP_W)));
    let modal = Rect::new(
        (viewport.x + (viewport.w - modal_w) * 0.5).round(),
        (viewport.y + (viewport.h * 0.14).max(p.s(SPACE[7] + SPACE[4]))).round(),
        modal_w,
        modal_h,
    );
    picker.modal_rect = modal;
    hits.push(HitRegion {
        id: WidgetId::BranchPickerSurface,
        rect: modal,
        cursor: winit::window::CursorIcon::Default,
        tooltip: None,
        enabled: true,
    });
    p.surface(modal, &style, p.s(radius_lg()), viewport);

    // The field.
    let input = Rect::new(modal.x, modal.y, modal.w, input_h);
    let pad_x = p.s(SPACE[5]);
    let icon_px = p.s(ICON_MD);
    let field_icon = match picker.step {
        PickStep::NewName { .. } => Icon::Plus,
        PickStep::RenameTo { .. } | PickStep::RemoteRenameTo { .. } => Icon::Pencil,
        PickStep::RemoteName | PickStep::RemoteUrl { .. } => Icon::Globe,
        PickStep::StashMessage => Icon::Download,
        PickStep::TagName | PickStep::TagMessage { .. } => Icon::History,
        PickStep::CloneUrl => Icon::Download,
        PickStep::PublishName
        | PickStep::PublishDescription { .. }
        | PickStep::PublishVisibility { .. } => Icon::Upload,
        _ => Icon::GitBranch,
    };
    p.icon(
        field_icon,
        Rect::new(input.x + pad_x, input.y, icon_px, input.h),
        icon_px,
        rgba(t.accent, 1.0),
        input,
    );
    let text_x = input.x + pad_x + icon_px + p.s(SPACE[3]);
    let text_w = (input.right() - pad_x - text_x).max(8.0);
    let query_style = TypeStyle {
        size: TITLE.size,
        ..BODY
    };
    let (display, color) = if picker.query.is_empty() {
        (picker.placeholder(), rgba(t.text_muted, 1.0))
    } else {
        (format!("{}|", picker.query), p.fg(1.0))
    };
    let shaped = p.styled(&display, query_style, Some(text_w));
    p.emit_centered_y(&shaped, text_x, input.y, input.h, color, input);
    picker.list_rect = Rect::default();
    if rows == 0 {
        return;
    }
    p.rect(
        Rect::new(
            modal.x + line,
            input.bottom(),
            (modal.w - line * 2.0).max(0.0),
            line,
        ),
        rgba(t.border, 1.0),
        None,
        0.0,
        modal,
    );

    let list = Rect::new(
        modal.x,
        input.bottom() + line,
        modal.w,
        (modal.bottom() - input.bottom() - line).max(0.0),
    );
    picker.list_rect = list;
    let item_pad = p.s(SPACE[2]);
    let max_scroll = picker.items.len().saturating_sub(MAX_VISIBLE_ROWS);
    picker.scroll = picker.scroll.min(max_scroll);
    for (vis, item) in picker
        .items
        .iter()
        .enumerate()
        .skip(picker.scroll)
        .take(MAX_VISIBLE_ROWS)
    {
        let y = list.y + list_pad + (vis - picker.scroll) as f32 * row_h;
        let row = Rect::new(
            list.x + item_pad,
            y,
            (list.w - item_pad * 2.0).max(0.0),
            row_h,
        );
        let selected = vis == picker.selected;
        let id = WidgetId::BranchPickerItem(u32::try_from(vis).unwrap_or(u32::MAX));
        widgets::list_row(&mut p, ui_state, hits, row, selected, Some(id), list);
        let icon = match item.kind {
            PickKind::CreateBranch | PickKind::CreateBranchFrom => Icon::Plus,
            PickKind::Local | PickKind::Remote => Icon::GitBranch,
            PickKind::RemoteName => Icon::Globe,
            PickKind::Choice => Icon::Check,
            PickKind::Tag => Icon::History,
        };
        let icon_color = if selected {
            rgba(t.accent, 1.0)
        } else {
            rgba(t.text_muted, 1.0)
        };
        let x = row.x + p.s(SPACE[3]);
        p.icon(
            icon,
            Rect::new(x, row.y, icon_px, row.h),
            icon_px,
            icon_color,
            row,
        );
        let mut right = row.right() - p.s(SPACE[3]);
        if !item.detail.is_empty() {
            let d = p.styled(&item.detail, CAPTION, Some(row.w * 0.45));
            right -= d.width.ceil();
            p.emit_centered_y(&d, right, row.y, row.h, rgba(t.text_muted, 1.0), row);
            right -= p.s(SPACE[3]);
        }
        let name_x = x + icon_px + p.s(SPACE[3]);
        let name_w = (right - name_x).max(0.0);
        if name_w > 4.0 {
            let style = if item.current { LABEL_STRONG } else { BODY };
            let name = p.styled(&item.name, style, Some(name_w));
            let fg = p.fg(1.0);
            p.emit_centered_y(&name, name_x, row.y, row.h, fg, row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{BranchInfo, HeadState};

    fn info() -> RepoInfo {
        let branch = |name: &str, remote: bool, time: i64| BranchInfo {
            name: name.to_owned(),
            remote,
            upstream: (!remote && name == "main").then(|| "origin/main".to_owned()),
            ahead: u32::from(name == "main"),
            behind: 0,
            commit: String::new(),
            last_commit_time: time,
        };
        RepoInfo {
            head: HeadState::Branch("main".to_owned()),
            commit: String::new(),
            upstream: Some("origin/main".to_owned()),
            ahead: 1,
            behind: 0,
            operation: None,
            branches: vec![
                branch("feature/login", false, 900),
                branch("main", false, 100),
                branch("origin/main", true, 50),
                branch("origin/release", true, 60),
            ],
            tags: vec!["v1.0".to_owned()],
            remotes: Vec::new(),
            stashes: Vec::new(),
        }
    }

    #[test]
    fn lists_fixed_entries_then_locals_remotes_and_tags() {
        let picker = BranchPicker::new(&info(), 1_000);
        let names: Vec<&str> = picker.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Create new branch\u{2026}",
                "Create new branch from\u{2026}",
                "main",
                "feature/login",
                "origin/release",
                "origin/main",
                "v1.0"
            ]
        );
        assert!(picker.items[2].current);
        assert!(picker.items[2].detail.starts_with("\u{2193}0 \u{2191}1"));
        assert_eq!(picker.items[6].kind, PickKind::Tag);
    }

    #[test]
    fn typing_filters_and_selects_the_best_ref() {
        let mut picker = BranchPicker::new(&info(), 1_000);
        picker.type_text("rel");
        assert_eq!(picker.items[picker.selected].name, "origin/release");
        assert!(picker.items.iter().all(|i| i.kind != PickKind::Tag));
        assert_eq!(
            picker.accept(),
            PickOutcome::Checkout("origin/release".to_owned())
        );
    }

    #[test]
    fn create_and_create_from_ask_for_a_name() {
        let mut picker = BranchPicker::new(&info(), 1_000);
        assert_eq!(picker.accept(), PickOutcome::Stay);
        assert_eq!(picker.step, PickStep::NewName { from: None });
        picker.type_text("my new branch");
        assert_eq!(
            picker.accept(),
            PickOutcome::Create {
                name: "my-new-branch".to_owned(),
                from: None
            }
        );

        let mut picker = BranchPicker::new(&info(), 1_000);
        picker.move_by(1);
        picker.accept();
        assert_eq!(picker.step, PickStep::PickFrom);
        assert!(
            picker
                .items
                .iter()
                .all(|i| !matches!(i.kind, PickKind::CreateBranch | PickKind::CreateBranchFrom))
        );
        picker.type_text("v1");
        picker.accept();
        assert_eq!(
            picker.step,
            PickStep::NewName {
                from: Some("v1.0".to_owned())
            }
        );
        picker.type_text("hotfix");
        assert_eq!(
            picker.accept(),
            PickOutcome::Create {
                name: "hotfix".to_owned(),
                from: Some("v1.0".to_owned())
            }
        );
        assert!(picker.back());
        assert!(!picker.back());
    }

    #[test]
    fn rename_and_delete_pick_local_branches() {
        let mut picker = BranchPicker::for_branches(&info(), 1_000, PickPurpose::Delete);
        let names: Vec<&str> = picker.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(
            names,
            ["feature/login"],
            "not the current one, no remotes or tags"
        );
        assert_eq!(
            picker.accept(),
            PickOutcome::Delete("feature/login".to_owned())
        );

        let mut picker = BranchPicker::for_branches(&info(), 1_000, PickPurpose::Rename);
        assert_eq!(picker.items.len(), 2);
        picker.type_text("feat");
        assert_eq!(picker.accept(), PickOutcome::Stay);
        assert_eq!(picker.query, "feature/login");
        assert_eq!(picker.accept(), PickOutcome::Stay, "same name: nothing");
        picker.backspace(Reach::Char);
        picker.type_text("n page");
        assert_eq!(
            picker.accept(),
            PickOutcome::Rename {
                from: "feature/login".to_owned(),
                to: "feature/login-page".to_owned()
            }
        );
        let mut picker = BranchPicker::create(&info(), 1_000, false);
        assert_eq!(picker.step, PickStep::NewName { from: None });
        picker.type_text("x");
        assert!(matches!(picker.accept(), PickOutcome::Create { .. }));
    }

    #[test]
    fn remote_purposes() {
        let mut info = info();
        info.remotes = vec![
            crate::git::RemoteInfo {
                name: "origin".to_owned(),
                fetch_url: "https://example.com/a.git".to_owned(),
            },
            crate::git::RemoteInfo {
                name: "fork".to_owned(),
                fetch_url: "git@example.com:me/a.git".to_owned(),
            },
        ];
        let mut picker = BranchPicker::for_remotes(&info, PickPurpose::ChooseRemote);
        picker.type_text("fo");
        assert_eq!(picker.accept(), PickOutcome::Remote("fork".to_owned()));

        let mut picker = BranchPicker::for_remotes(&info, PickPurpose::RemoveRemote);
        assert_eq!(
            picker.accept(),
            PickOutcome::RemoveRemote("origin".to_owned())
        );

        let mut picker = BranchPicker::for_remotes(&info, PickPurpose::RenameRemote);
        picker.accept();
        picker.query.clear();
        picker.type_text("upstream");
        assert_eq!(
            picker.accept(),
            PickOutcome::RenameRemote {
                from: "origin".to_owned(),
                to: "upstream".to_owned()
            }
        );

        let mut picker = BranchPicker::for_remotes(&info, PickPurpose::AddRemote);
        assert_eq!(picker.step, PickStep::RemoteName);
        picker.type_text("mirror");
        assert_eq!(picker.accept(), PickOutcome::Stay);
        picker.type_text(" https://example.com/m.git ");
        assert_eq!(
            picker.accept(),
            PickOutcome::AddRemote {
                name: "mirror".to_owned(),
                url: "https://example.com/m.git".to_owned()
            }
        );
    }

    #[test]
    fn tag_purposes() {
        let mut picker = BranchPicker::for_tags(&info(), PickPurpose::CreateTag);
        picker.type_text("v2.0");
        assert_eq!(picker.accept(), PickOutcome::Stay);
        assert_eq!(
            picker.accept(),
            PickOutcome::CreateTag {
                name: "v2.0".to_owned(),
                message: None
            }
        );
        let mut picker = BranchPicker::for_tags(&info(), PickPurpose::DeleteTag);
        assert_eq!(picker.items.len(), 1);
        assert_eq!(picker.accept(), PickOutcome::DeleteTag("v1.0".to_owned()));
    }

    #[test]
    fn clone_and_publish_steps() {
        let mut picker = BranchPicker::for_repo(PickPurpose::Clone, "");
        assert_eq!(picker.accept(), PickOutcome::Stay, "a URL is needed");
        picker.type_text("https://example.com/r.git");
        assert_eq!(
            picker.accept(),
            PickOutcome::Clone("https://example.com/r.git".to_owned())
        );

        let mut picker = BranchPicker::for_repo(PickPurpose::Publish, "my-app");
        assert_eq!(picker.query, "my-app");
        picker.backspace(Reach::Char);
        picker.backspace(Reach::Char);
        picker.backspace(Reach::Char);
        picker.backspace(Reach::Char);
        picker.backspace(Reach::Char);
        picker.backspace(Reach::Char);
        picker.type_text("org/tool");
        picker.accept();
        picker.type_text("A tool");
        picker.accept();
        assert_eq!(picker.items.len(), 2);
        assert_eq!(
            picker.items[0].name, "Private",
            "private first (the default)"
        );
        assert_eq!(
            picker.accept(),
            PickOutcome::Publish {
                name: "org/tool".to_owned(),
                description: Some("A tool".to_owned()),
                private: true
            }
        );
    }

    #[test]
    fn relative_times() {
        assert_eq!(relative_time(100, 110), "just now");
        assert_eq!(relative_time(0, 3 * 86_400), "3 days ago");
        assert_eq!(relative_time(0, 3_600), "1 hour ago");
        assert_eq!(relative_time(0, 2 * 31_556_952), "2 years ago");
    }
}
