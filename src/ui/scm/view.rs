//! Drawing of the Source Control panel (SPEC 17): the repo header, the
//! collapsible sections and the virtualized file rows.

use std::time::Instant;

use winit::window::CursorIcon;

use crate::files::tree::GitBadge;
use crate::ui::design::{
    CAPTION, ICON_MD, ICON_SM, LABEL, LABEL_STRONG, SPACE, StateAlpha, TITLE, metric_control_h,
    metric_row_compact_h, radius_md,
};
use crate::ui::files::file_icons::file_icon;
use crate::ui::files::panel::badge_color;
use crate::ui::icons::Icon;
use crate::ui::layout::{Rect, rgba};
use crate::ui::state::{HitRegion, UiState, WidgetId};
use crate::ui::widgets::{self, Painter};

use super::message;
use super::{
    RowKey, ScmPanel, ScmRow, ScmRowAction, ScmSection, ScmSectionAction, ScmTarget, ScmView,
    StashAction, row_id, rows, stash_rows, stat_label,
};
use crate::git::{HeadState, RepoInfo};

/// A stash entry: chevron, its message, `stash@{n} · age`, and Apply / Pop
/// / Drop while hovered.
#[allow(clippy::too_many_arguments)]
fn stash_row(
    p: &mut Painter,
    ui_state: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    list: Rect,
    s: &crate::git::StashInfo,
    expanded: bool,
    busy: &[ScmTarget],
    now: Instant,
) {
    let t = *p.tokens();
    let clip = rect.intersect(list);
    let id = WidgetId::ScmStash(s.index);
    hits.push(HitRegion {
        id,
        rect: clip,
        cursor: CursorIcon::Pointer,
        tooltip: Some(s.message.clone()),
        enabled: true,
    });
    let hover = ui_state.hover_t(id, now);
    if hover > 0.001 {
        let tint = p.hover_fill(hover);
        p.rect(rect, tint, None, p.s(radius_md()), list);
    }
    let icon_px = p.s(ICON_SM);
    let x = rect.x + p.s(SPACE[1]);
    let chevron = if expanded {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    p.icon(
        chevron,
        Rect::new(x, rect.y, icon_px, rect.h),
        icon_px,
        rgba(t.text_muted, 1.0),
        clip,
    );
    let mut right = rect.right() - p.s(SPACE[2]);
    let hovered = matches!(
        ui_state.hovered,
        Some(WidgetId::ScmStash(i) | WidgetId::ScmStashAction(i, _)) if i == s.index
    );
    let spinning: Vec<StashAction> = busy
        .iter()
        .filter_map(|b| match b {
            ScmTarget::Stash(i, a) if *i == s.index => Some(*a),
            _ => None,
        })
        .collect();
    if hovered || !spinning.is_empty() {
        let size = rect.h - p.s(SPACE[1]);
        let y = rect.y + ((rect.h - size) * 0.5).floor();
        for (action, icon, tip) in [
            (StashAction::Drop, Icon::Trash, "Drop Stash"),
            (StashAction::Pop, Icon::ArrowDown, "Pop Stash"),
            (StashAction::Apply, Icon::Download, "Apply Stash"),
        ] {
            right -= size;
            row_button(
                p,
                ui_state,
                hits,
                Rect::new(right, y, size, size),
                icon,
                WidgetId::ScmStashAction(s.index, action),
                tip,
                spinning.contains(&action),
                clip,
                now,
            );
            right -= p.s(SPACE[1]);
        }
    } else {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let age = super::branch_picker::relative_time(s.time, now_secs);
        let meta = format!("stash@{{{}}} \u{b7} {age}", s.index);
        let shaped = p.styled(&meta, CAPTION, None);
        right -= shaped.width.ceil();
        p.emit_centered_y(
            &shaped,
            right,
            rect.y,
            rect.h,
            rgba(t.text_muted, 1.0),
            clip,
        );
        right -= p.s(SPACE[2]);
    }
    let text_x = x + icon_px + p.s(SPACE[2]);
    let w = (right - text_x).max(0.0);
    if w > 4.0 {
        let message = p.styled(&s.message, LABEL, Some(w));
        let fg = p.fg(0.9);
        p.emit_centered_y(&message, text_x, rect.y, rect.h, fg, clip);
    }
}

/// «Merging x» / «Rebasing (3/7)» with Continue (disabled while conflicts
/// remain) and Abort.
#[allow(clippy::too_many_arguments)]
fn render_banner(
    p: &mut Painter,
    ui_state: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    op: &crate::git::RepoOperation,
    conflicts: bool,
    busy: &[ScmTarget],
    clip: Rect,
    now: Instant,
) {
    let t = *p.tokens();
    let radius = p.s(radius_md());
    p.rect(
        rect,
        rgba(t.warning, 0.12),
        Some(rgba(t.warning, 0.6)),
        radius,
        clip,
    );
    let text = match op {
        crate::git::RepoOperation::Merging { branch } => format!("Merging {branch}"),
        crate::git::RepoOperation::Rebasing { step, total } => {
            format!("Rebasing ({step}/{total})")
        }
    };
    let pad = p.s(SPACE[2]);
    let mut right = rect.right() - pad;
    let spinning = busy.contains(&ScmTarget::Operation);
    for (label, id, enabled) in [
        ("Abort", WidgetId::ScmAbort, !spinning),
        ("Continue", WidgetId::ScmContinue, !conflicts && !spinning),
    ] {
        let shaped = p.styled(label, CAPTION, None);
        let w = (shaped.width + pad * 2.0).ceil();
        right -= w;
        let b = Rect::new(
            right,
            rect.y + p.s(SPACE[1]),
            w,
            rect.h - p.s(SPACE[1]) * 2.0,
        );
        right -= p.s(SPACE[1]);
        let hovered = enabled && ui_state.hovered == Some(id);
        let fill = if hovered {
            rgba(t.accent, 1.0)
        } else {
            rgba(t.surface_elevated, 1.0)
        };
        p.rect(
            b,
            fill,
            Some(rgba(t.border, 1.0)),
            p.s(crate::ui::design::radius_sm()),
            clip,
        );
        let color = if hovered {
            rgba(t.on_accent, 1.0)
        } else if enabled {
            p.fg(0.9)
        } else {
            rgba(t.text_muted, 0.6)
        };
        p.emit_centered_y(&shaped, b.x + pad, b.y, b.h, color, clip);
        hits.push(HitRegion {
            id,
            rect: b,
            cursor: if enabled {
                CursorIcon::Pointer
            } else {
                CursorIcon::NotAllowed
            },
            tooltip: (id == WidgetId::ScmContinue && conflicts)
                .then(|| "Resolve the conflicts in Merge Changes first".to_owned()),
            enabled,
        });
    }
    let icon_px = p.s(ICON_SM);
    let slot = Rect::new(rect.x + pad, rect.y, icon_px, rect.h);
    if spinning {
        widgets::spinner(p, slot, icon_px * 0.8, rgba(t.warning, 1.0), clip, now);
    } else {
        p.icon(Icon::Warning, slot, icon_px, rgba(t.warning, 1.0), clip);
    }
    let text_x = slot.right() + pad;
    let shaped = p.styled(&text, LABEL_STRONG, Some((right - text_x).max(0.0)));
    let fg = p.fg(1.0);
    p.emit_centered_y(&shaped, text_x, rect.y, rect.h, fg, clip);
}

/// What the AI button can do now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiButton {
    /// No key or no model: disabled, the tooltip says what to set.
    Unavailable,
    /// Ready with this model.
    Ready(String),
    /// Generating: a spinner that cancels.
    Generating,
}

/// The sparkle button of the message box (`✦`: the icon font has no
/// sparkles).
#[allow(clippy::too_many_arguments)]
fn ai_button(
    p: &mut Painter,
    ui_state: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    state: &AiButton,
    clip: Rect,
    now: Instant,
) {
    let t = *p.tokens();
    let id = WidgetId::ScmAiGenerate;
    let hovered = ui_state.hovered == Some(id);
    let (enabled, tip) = match state {
        AiButton::Unavailable => (
            false,
            "Set an OpenRouter API key and model in Settings \u{203a} Source Control".to_owned(),
        ),
        AiButton::Ready(model) => (
            true,
            format!("Generate a commit message with {model}. The diff is sent to OpenRouter."),
        ),
        AiButton::Generating => (true, "Generating\u{2026} Click to cancel".to_owned()),
    };
    if hovered && enabled {
        let tint = p.hover_fill(1.0);
        p.rect(rect, tint, None, p.s(radius_md()), clip);
    }
    let color = if !enabled {
        rgba(t.text_muted, 0.45)
    } else if hovered {
        rgba(t.accent, 1.0)
    } else {
        rgba(t.accent, 0.85)
    };
    if *state == AiButton::Generating {
        widgets::spinner(p, rect, p.s(ICON_MD) * 0.8, color, clip, now);
    } else {
        let shaped = p.styled("\u{2726}", TITLE, None);
        p.emit_centered_y(
            &shaped,
            rect.x + ((rect.w - shaped.width) * 0.5).floor(),
            rect.y,
            rect.h,
            color,
            clip,
        );
    }
    hits.push(HitRegion {
        id,
        rect,
        cursor: if enabled {
            CursorIcon::Pointer
        } else {
            CursorIcon::NotAllowed
        },
        tooltip: Some(tip),
        enabled,
    });
}

/// A square button showing `text` (a glyph the icon font lacks, like `…`).
#[allow(clippy::too_many_arguments)]
fn text_button(
    p: &mut Painter,
    ui_state: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    text: &str,
    id: WidgetId,
    tip: &str,
    clip: Rect,
) {
    let t = *p.tokens();
    let hovered = ui_state.hovered == Some(id);
    if hovered {
        let tint = p.hover_fill(1.0);
        p.rect(rect, tint, None, p.s(radius_md()), clip);
    }
    let color = if hovered {
        rgba(t.accent, 1.0)
    } else {
        rgba(t.text_muted, 1.0)
    };
    let shaped = p.styled(text, LABEL_STRONG, None);
    p.emit_centered_y(
        &shaped,
        rect.x + ((rect.w - shaped.width) * 0.5).floor(),
        rect.y,
        rect.h,
        color,
        clip,
    );
    hits.push(HitRegion {
        id,
        rect: rect.intersect(clip),
        cursor: CursorIcon::Pointer,
        tooltip: Some(tip.to_owned()),
        enabled: true,
    });
}

/// What the main part of the split button does (v0.18.0): with nothing to
/// commit and an empty message, it offers to send the commits instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MainButton {
    /// `Commit`, enabled with a message.
    Commit { enabled: bool },
    /// `Sync Changes ↓N ↑M`: the branch is behind or ahead of its upstream.
    Sync { behind: u32, ahead: u32 },
    /// The branch has no upstream yet: push it and track it.
    PublishBranch,
    /// No remote at all: create the GitHub repository (gh).
    PublishRepository,
}

impl MainButton {
    /// The button for an empty `message` and a clean working tree
    /// (`clean`): Sync or Publish when there are commits to send,
    /// otherwise Commit.
    pub fn choose(message: &str, clean: bool, info: Option<&RepoInfo>) -> Self {
        let commit = MainButton::Commit {
            enabled: !message.trim().is_empty(),
        };
        if !message.trim().is_empty() || !clean {
            return commit;
        }
        let Some(info) =
            info.filter(|i| matches!(i.head, HeadState::Branch(_)) && i.operation.is_none())
        else {
            return commit;
        };
        match &info.upstream {
            Some(_) if info.ahead + info.behind > 0 => MainButton::Sync {
                behind: info.behind,
                ahead: info.ahead,
            },
            Some(_) => commit,
            None if info.remotes.is_empty() => MainButton::PublishRepository,
            None => MainButton::PublishBranch,
        }
    }

    fn id(&self) -> WidgetId {
        match self {
            MainButton::Commit { .. } => WidgetId::ScmCommit,
            MainButton::Sync { .. } | MainButton::PublishBranch => WidgetId::ScmSyncChanges,
            MainButton::PublishRepository => WidgetId::ScmPublishRepo,
        }
    }

    fn enabled(&self) -> bool {
        !matches!(self, MainButton::Commit { enabled: false })
    }

    fn label(&self) -> String {
        match self {
            MainButton::Commit { .. } => "Commit".to_owned(),
            MainButton::Sync { behind, ahead } => {
                let mut label = "Sync Changes".to_owned();
                if *behind > 0 {
                    label.push_str(&format!(" {behind}\u{2193}"));
                }
                if *ahead > 0 {
                    label.push_str(&format!(" {ahead}\u{2191}"));
                }
                label
            }
            MainButton::PublishBranch => "Publish Branch".to_owned(),
            MainButton::PublishRepository => "Publish Repository".to_owned(),
        }
    }

    fn tooltip(&self) -> Option<String> {
        match self {
            MainButton::Commit { enabled: false } => Some("Message required".to_owned()),
            MainButton::Commit { enabled: true } => None,
            MainButton::Sync { behind, ahead } => Some(format!(
                "Pull {behind} and push {ahead} commit{}",
                if *ahead == 1 { "" } else { "s" }
            )),
            MainButton::PublishBranch => {
                Some("Publish this branch to the remote and track it".to_owned())
            }
            MainButton::PublishRepository => {
                Some("Create a GitHub repository for this one and push it".to_owned())
            }
        }
    }

    fn icon(&self) -> Icon {
        match self {
            MainButton::Commit { .. } => Icon::Check,
            MainButton::Sync { .. } => Icon::RotateCw,
            MainButton::PublishBranch | MainButton::PublishRepository => Icon::Upload,
        }
    }
}

/// The split button: its main part ([`MainButton`]: `Commit`, disabled
/// without a message, or Sync / Publish when there is nothing to commit)
/// and `▾` with the other commit kinds. A spinner while it runs.
#[allow(clippy::too_many_arguments)]
fn commit_button(
    p: &mut Painter,
    ui_state: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    main_button: &MainButton,
    busy: bool,
    busy_label: Option<&str>,
    clip: Rect,
    now: Instant,
) {
    let enabled = main_button.enabled();
    let main_id = main_button.id();
    let t = *p.tokens();
    let radius = p.s(radius_md());
    let arrow_w = rect.h;
    let main = Rect::new(rect.x, rect.y, (rect.w - arrow_w - 1.0).max(0.0), rect.h);
    let arrow = Rect::new(main.right() + 1.0, rect.y, arrow_w, rect.h);
    let fill = if enabled || busy {
        rgba(t.accent, 1.0)
    } else {
        rgba(t.accent, 0.4)
    };
    p.rect(rect, fill, None, radius, clip);
    let on = rgba(t.on_accent, if enabled || busy { 1.0 } else { 0.6 });
    for (part, id) in [(main, main_id), (arrow, WidgetId::ScmCommitMenu)] {
        let active = id == WidgetId::ScmCommitMenu || enabled;
        if active && ui_state.hovered == Some(id) {
            p.rect(
                part,
                rgba(t.on_accent, StateAlpha::HOVER * 2.0),
                None,
                radius,
                clip,
            );
        }
    }
    // The divider between the two parts.
    p.rect(
        Rect::new(
            main.right(),
            rect.y + p.s(SPACE[1]),
            1.0,
            rect.h - p.s(SPACE[1]) * 2.0,
        ),
        rgba(t.on_accent, 0.35),
        None,
        0.0,
        clip,
    );
    let icon_px = p.s(ICON_SM);
    let text = if busy {
        busy_label
            .map(str::to_owned)
            .unwrap_or_else(|| main_button.label())
    } else {
        main_button.label()
    };
    let label = p.styled(&text, LABEL_STRONG, None);
    let content_w = icon_px + p.s(SPACE[2]) + label.width;
    let x = main.x + ((main.w - content_w) * 0.5).floor().max(p.s(SPACE[2]));
    let icon_slot = Rect::new(x, main.y, icon_px, main.h);
    if busy {
        widgets::spinner(p, icon_slot, icon_px * 0.8, on, clip, now);
    } else {
        p.icon(main_button.icon(), icon_slot, icon_px, on, clip);
    }
    p.emit_centered_y(
        &label,
        icon_slot.right() + p.s(SPACE[2]),
        main.y,
        main.h,
        on,
        clip,
    );
    p.icon(
        Icon::ChevronDown,
        arrow,
        icon_px,
        rgba(t.on_accent, 1.0),
        clip,
    );
    hits.push(HitRegion {
        id: main_id,
        rect: main.intersect(clip),
        cursor: if enabled {
            CursorIcon::Pointer
        } else {
            CursorIcon::NotAllowed
        },
        tooltip: main_button.tooltip(),
        enabled: enabled && !busy,
    });
    hits.push(HitRegion {
        id: WidgetId::ScmCommitMenu,
        rect: arrow.intersect(clip),
        cursor: CursorIcon::Pointer,
        tooltip: Some("More commit actions".to_owned()),
        enabled: !busy,
    });
}

/// A small icon button of a hovered row: the icon, or a spinner while
/// `busy`. Registers its hit region (on top of the row's).
#[allow(clippy::too_many_arguments)]
fn row_button(
    p: &mut Painter,
    ui_state: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    icon: Icon,
    id: WidgetId,
    tip: &str,
    busy: bool,
    clip: Rect,
    now: Instant,
) {
    let t = *p.tokens();
    let icon_px = p.s(ICON_SM);
    if busy {
        widgets::spinner(p, rect, icon_px * 0.8, rgba(t.text_muted, 1.0), clip, now);
        return;
    }
    let hover = ui_state.hover_t(id, now);
    if hover > 0.001 {
        let tint = p.pressed_fill(hover);
        p.rect(rect, tint, None, p.s(radius_md()), clip);
    }
    let color = if hover > 0.5 {
        p.fg(1.0)
    } else {
        rgba(t.text_muted, 1.0)
    };
    p.icon(icon, rect, icon_px, color, clip);
    hits.push(HitRegion {
        id,
        rect: rect.intersect(clip),
        cursor: CursorIcon::Pointer,
        tooltip: Some(tip.to_owned()),
        enabled: true,
    });
}

/// Paints the panel into `area` (below the tools panel's search field).
/// `focused`: the list has the keyboard.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_scm(
    p: &mut Painter,
    state: &mut ScmPanel,
    view: ScmView<'_>,
    filter: &str,
    ui_state: &UiState,
    area: Rect,
    focused: bool,
    message_focused: bool,
    info: Option<&RepoInfo>,
    ai: &AiButton,
    busy: &[ScmTarget],
    busy_label: Option<&str>,
    now: Instant,
    hits: &mut Vec<HitRegion>,
) {
    let t = *p.tokens();
    state.list_rect = Rect::default();
    state.row_h = p.s(metric_row_compact_h());
    if area.h <= 0.0 || area.w <= 0.0 {
        return;
    }
    let changes = match view {
        ScmView::Unknown => return,
        ScmView::NotRepo => {
            let bottom = widgets::empty_state(
                p,
                Rect::new(area.x, area.y, area.w, (area.h * 0.7).max(0.0)),
                Icon::GitBranch,
                "Not a git repository",
                "Start one in this folder, or clone one",
            );
            // «Initialize Repository» and «Clone Repository», side by side and
            // adaptive to the panel width.
            let pad_x = p.s(SPACE[3]);
            let avail = (area.w - pad_x * 2.0).max(0.0);
            let gap = p.s(SPACE[2]).min((avail * 0.08).floor().max(0.0));
            let btn_pad = p.s(SPACE[4]);
            let label_w =
                |p: &mut Painter, s: &str| (p.styled(s, LABEL, None).width + btn_pad * 2.0).ceil();
            let full_w1 = label_w(p, "Initialize Repository");
            let full_w2 = label_w(p, "Clone Repository");
            let short_w1 = label_w(p, "Initialize");
            let short_w2 = label_w(p, "Clone");
            let (l1, l2, w1, w2) = if full_w1 + gap + full_w2 <= avail {
                (
                    "Initialize Repository",
                    "Clone Repository",
                    full_w1,
                    full_w2,
                )
            } else if short_w1 + gap + short_w2 <= avail {
                ("Initialize", "Clone", short_w1, short_w2)
            } else {
                let total = (avail - gap).max(0.0);
                let ratio = short_w1 / (short_w1 + short_w2).max(1.0);
                let bw1 = (total * ratio).floor();
                let bw2 = (total - bw1).max(0.0);
                ("Initialize", "Clone", bw1, bw2)
            };
            let total_w = w1 + gap + w2;
            let x = area.x + ((area.w - total_w) * 0.5).floor().max(pad_x);
            let y = bottom + p.s(SPACE[5]);
            let h = p.s(metric_control_h());
            let r1 = Rect::new(x, y, w1, h);
            let r2 = Rect::new(r1.right() + gap, y, w2, h);
            widgets::button_in_rect(
                p,
                ui_state,
                hits,
                r1,
                l1,
                widgets::ButtonKind::Primary,
                WidgetId::ScmInit,
                Some("Initialize Repository"),
                area,
            );
            widgets::button_in_rect(
                p,
                ui_state,
                hits,
                r2,
                l2,
                widgets::ButtonKind::Secondary,
                WidgetId::ScmClone,
                Some("Clone Repository"),
                area,
            );
            return;
        }
        ScmView::Repo(changes) => changes,
    };

    // Repo header: the root folder's name and Refresh.
    let pad = p.s(SPACE[2]);
    let header = Rect::new(
        area.x + pad,
        area.y,
        (area.w - pad * 2.0).max(0.0),
        p.s(metric_control_h()),
    );
    let icon_px = p.s(ICON_SM);
    let btn = header.h;
    let refresh = Rect::new(header.right() - btn, header.y, btn, btn);
    widgets::bar_button(
        p,
        ui_state,
        hits,
        refresh,
        Icon::RotateCw,
        icon_px,
        WidgetId::ScmRefresh,
        false,
        Some("Refresh".to_owned()),
        area,
    );
    let name = changes.repo_root.file_name().map_or_else(
        || changes.repo_root.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let icon_slot = Rect::new(header.x + p.s(SPACE[1]), header.y, icon_px, header.h);
    p.icon(
        Icon::Folder,
        icon_slot,
        icon_px,
        rgba(t.text_muted, 1.0),
        area,
    );
    // `…`: the panel's menu (Undo Last Commit, Show Git Output…).
    let more = Rect::new(refresh.x - btn, header.y, btn, btn);
    text_button(
        p,
        ui_state,
        hits,
        more,
        "\u{2026}",
        WidgetId::ScmMore,
        "More Actions\u{2026}",
        area,
    );
    // `↓N ↑M` of the branch against its upstream, left of `…`; without an
    // upstream, «Publish Branch».
    let mut right = more.x - p.s(SPACE[1]);
    // Without an upstream: «Publish Branch» to a remote; without any
    // remote: «Publish Repository» (GitHub, through gh).
    let publish = info
        .filter(|i| i.upstream.is_none() && matches!(i.head, HeadState::Branch(_)))
        .map(|i| {
            if i.remotes.is_empty() {
                (
                    "Publish Repository",
                    WidgetId::ScmPublishRepo,
                    "Create a GitHub repository for this one and push it",
                )
            } else {
                (
                    "Publish Branch",
                    WidgetId::ScmSync,
                    "Publish this branch to the remote and track it",
                )
            }
        });
    if let Some((label, publish_id, publish_tip)) = publish {
        let shaped = p.styled(label, CAPTION, None);
        let w = (shaped.width + icon_px + p.s(SPACE[2]) * 3.0).ceil();
        let rect = Rect::new(
            right - w,
            header.y + p.s(SPACE[1]),
            w,
            header.h - p.s(SPACE[1]) * 2.0,
        );
        let hovered = ui_state.hovered == Some(publish_id);
        let spinning = busy.contains(&ScmTarget::Sync);
        p.rect(
            rect,
            if hovered { p.hover_fill(1.0) } else { [0.0; 4] },
            Some(rgba(t.border, 1.0)),
            p.s(radius_md()),
            area,
        );
        let slot = Rect::new(rect.x + p.s(SPACE[2]), rect.y, icon_px, rect.h);
        let color = if hovered {
            rgba(t.accent, 1.0)
        } else {
            p.fg(0.9)
        };
        if spinning {
            widgets::spinner(p, slot, icon_px * 0.8, color, area, now);
        } else {
            p.icon(Icon::Upload, slot, icon_px, color, area);
        }
        p.emit_centered_y(
            &shaped,
            slot.right() + p.s(SPACE[2]),
            rect.y,
            rect.h,
            color,
            area,
        );
        hits.push(HitRegion {
            id: publish_id,
            rect,
            cursor: CursorIcon::Pointer,
            tooltip: Some(publish_tip.to_owned()),
            enabled: !spinning,
        });
        right = rect.x - p.s(SPACE[2]);
    }
    if let Some(info) = info.filter(|i| i.upstream.is_some()) {
        let text = format!("\u{2193}{} \u{2191}{}", info.behind, info.ahead);
        let shaped = p.styled(&text, CAPTION, None);
        right -= shaped.width.ceil();
        let color = if info.ahead + info.behind > 0 {
            p.fg(0.9)
        } else {
            rgba(t.text_muted, 1.0)
        };
        p.emit_centered_y(&shaped, right, header.y, header.h, color, area);
        hits.push(HitRegion {
            id: WidgetId::ScmSync,
            rect: Rect::new(right, header.y, shaped.width.ceil(), header.h),
            cursor: CursorIcon::Pointer,
            tooltip: info
                .upstream
                .as_ref()
                .map(|u| format!("Sync: {} behind, {} ahead of {u}", info.behind, info.ahead)),
            enabled: !busy.contains(&ScmTarget::Sync),
        });
        right -= p.s(SPACE[2]);
    }
    let name_x = icon_slot.right() + p.s(SPACE[2]);
    let name_w = (right - name_x).max(0.0);
    let mut x = name_x;
    if name_w > 4.0 {
        // The folder's name takes at most half; the branch chip the rest.
        let shaped = p.styled(
            &name,
            LABEL_STRONG,
            Some((name_w * 0.5).max(name_w - p.s(120.0))),
        );
        let fg = p.fg(1.0);
        p.emit_centered_y(&shaped, name_x, header.y, header.h, fg, area);
        x += shaped.width.ceil() + p.s(SPACE[2]);
    }
    if let Some(info) = info {
        let label = match &info.head {
            HeadState::Branch(b) | HeadState::Unborn(b) => b.clone(),
            HeadState::Detached(h) => format!("{h} (detached)"),
        };
        let chip_h = p.s(CAPTION.line()) + p.s(SPACE[1]) * 2.0;
        let avail = right - x - icon_px - p.s(SPACE[1]) * 3.0;
        if avail > p.s(SPACE[5]) {
            let shaped = p.styled(&label, CAPTION, Some(avail));
            let chip = Rect::new(
                x,
                header.y + ((header.h - chip_h) * 0.5).floor(),
                (icon_px + shaped.width + p.s(SPACE[1]) * 3.0).ceil(),
                chip_h,
            );
            p.rect(chip, p.fg(StateAlpha::SELECTED), None, chip_h * 0.5, area);
            let slot = Rect::new(chip.x + p.s(SPACE[1]), chip.y, icon_px, chip.h);
            p.icon(
                Icon::GitBranch,
                slot,
                icon_px * 0.85,
                rgba(t.text_muted, 1.0),
                area,
            );
            let fg = p.fg(0.9);
            p.emit_centered_y(
                &shaped,
                slot.right() + p.s(SPACE[1]),
                chip.y,
                chip.h,
                fg,
                area,
            );
            hits.push(HitRegion {
                id: WidgetId::ScmBranchChip,
                rect: chip,
                cursor: CursorIcon::Pointer,
                tooltip: Some(match &info.head {
                    HeadState::Branch(b) => format!("On branch {b}"),
                    HeadState::Unborn(b) => format!("On branch {b} (no commits yet)"),
                    HeadState::Detached(h) => format!("HEAD detached at {h}"),
                }),
                enabled: true,
            });
        }
    }

    // A merge or rebase in progress: its banner with Continue and Abort.
    let mut top = header.bottom();
    if let Some(op) = info.and_then(|i| i.operation.as_ref()) {
        let conflicts = changes
            .files
            .iter()
            .any(|f| f.unstaged == Some(crate::git::ChangeKind::Conflict));
        let banner = Rect::new(
            header.x,
            top + p.s(SPACE[2]),
            header.w,
            p.s(metric_control_h()) + p.s(SPACE[2]),
        );
        render_banner(p, ui_state, hits, banner, op, conflicts, busy, area, now);
        top = banner.bottom();
    }

    // The message box and the split Commit button.
    let draft = state.drafts.entry(changes.repo_root.clone()).or_default();
    // The AI button inside the box, top right (a spinner while it runs).
    // A full control (v0.19.0): smaller, it was easy to miss.
    let ai_btn = p.s(metric_control_h());
    message::layout(p, draft, header.w, ai_btn + p.s(SPACE[1]));
    let box_h = message::box_height(p, draft);
    let box_rect = Rect::new(header.x, top + p.s(SPACE[2]), header.w, box_h);
    let shortcut = if cfg!(target_os = "macos") {
        "Cmd+Enter"
    } else {
        "Ctrl+Enter"
    };
    let placeholder = match info.and_then(|i| i.head.branch()) {
        Some(branch) => format!("Message ({shortcut} to commit on \u{201c}{branch}\u{201d})"),
        None => format!("Message ({shortcut} to commit)"),
    };
    message::render(
        p,
        draft,
        box_rect,
        &placeholder,
        message_focused,
        ai_btn + p.s(SPACE[1]),
        hits,
    );
    let ai_rect = Rect::new(
        box_rect.right() - p.s(SPACE[1]) - ai_btn,
        box_rect.y + p.s(SPACE[1]),
        ai_btn,
        ai_btn,
    );
    ai_button(p, ui_state, hits, ai_rect, ai, area, now);
    let mut y = box_rect.bottom();
    if draft.required {
        let shaped = p.styled("Message required", CAPTION, Some(header.w));
        y += p.s(SPACE[1]);
        p.emit(&shaped, header.x, y, rgba(t.error, 1.0), area);
        y += shaped.height;
    }
    let main_button = MainButton::choose(draft.text(), changes.files.is_empty(), info);
    let main_busy = busy.contains(&ScmTarget::Commit) || busy.contains(&ScmTarget::Sync);
    let commit_rect = Rect::new(
        header.x,
        y + p.s(SPACE[2]),
        header.w,
        p.s(metric_control_h()),
    );
    commit_button(
        p,
        ui_state,
        hits,
        commit_rect,
        &main_button,
        main_busy,
        busy_label,
        area,
        now,
    );

    let list_top = commit_rect.bottom() + p.s(SPACE[2]);
    // The Graph section at the bottom, resizable by its top edge.
    let graph_header = p.s(metric_control_h()) + p.hairline();
    let graph_h =
        state
            .graph
            .wanted_height((area.bottom() - list_top).max(0.0), graph_header, p.scale);
    let graph_rect = Rect::new(area.x, area.bottom() - graph_h, area.w, graph_h);
    super::graph::render_graph(
        p,
        &mut state.graph,
        ui_state,
        graph_rect,
        busy.contains(&ScmTarget::Sync),
        now,
        hits,
    );
    let list = Rect::new(area.x, list_top, area.w, (graph_rect.y - list_top).max(0.0));
    state.list_rect = list;
    let stashes = info.map_or(&[][..], |i| i.stashes.as_slice());
    if changes.files.is_empty() && stashes.is_empty() {
        widgets::empty_state(
            p,
            list,
            Icon::Success,
            "Working tree clean",
            "Nothing changed since the last commit",
        );
        return;
    }
    let mut rows = rows(&changes.files, filter, &state.collapsed);
    rows.extend(stash_rows(
        stashes,
        &state.collapsed,
        &state.stash_expanded,
        &state.stash_files,
    ));
    if !filter.trim().is_empty() && !rows.iter().any(|r| matches!(r, ScmRow::File { .. })) {
        widgets::empty_state(
            p,
            list,
            Icon::Search,
            "No match",
            "No changed path contains this text",
        );
        return;
    }

    let row_h = state.row_h;
    state.max_scroll = (rows.len() as f32 * row_h - list.h).max(0.0);
    state.scroll_y = state.scroll_y.clamp(0.0, state.max_scroll);
    let first = (state.scroll_y / row_h).floor() as usize;
    let visible = (list.h / row_h).ceil() as usize + 1;
    let row_w = (list.w - pad * 2.0).max(0.0);
    let gap = p.s(SPACE[2]);
    let badge_w = p.s(ICON_SM);
    let radius = p.s(radius_md());
    for (i, row) in rows.iter().enumerate().skip(first).take(visible) {
        let rect = Rect::new(
            list.x + pad,
            list.y + i as f32 * row_h - state.scroll_y,
            row_w,
            row_h,
        );
        let clip = rect.intersect(list);
        if clip.is_empty() {
            continue;
        }
        let inner_x = rect.x + p.s(SPACE[1]);
        let (index, staged) = match *row {
            ScmRow::Header {
                section,
                count,
                collapsed,
            } => {
                let id = WidgetId::ScmSectionHeader(section);
                hits.push(HitRegion {
                    id,
                    rect: clip,
                    cursor: CursorIcon::Pointer,
                    tooltip: None,
                    enabled: true,
                });
                let hover = ui_state.hover_t(id, now);
                if hover > 0.001 {
                    let tint = p.hover_fill(hover);
                    p.rect(rect, tint, None, radius, list);
                }
                let chevron = if collapsed {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronDown
                };
                let slot = Rect::new(inner_x, rect.y, icon_px, rect.h);
                p.icon(chevron, slot, icon_px, rgba(t.text_muted, 1.0), clip);
                let title_x = slot.right() + p.s(SPACE[1]);
                // Count pill on the right.
                let count_text = count.to_string();
                let shaped = p.styled(&count_text, CAPTION, None);
                let pill_h = p.s(CAPTION.line());
                let pill_w = (shaped.width + p.s(SPACE[3])).max(pill_h);
                let pill = Rect::new(
                    rect.right() - p.s(SPACE[1]) - pill_w,
                    rect.y + ((rect.h - pill_h) * 0.5).floor(),
                    pill_w,
                    pill_h,
                );
                p.rect(pill, p.fg(StateAlpha::SELECTED), None, pill_h * 0.5, clip);
                let c = p.fg(0.8);
                p.emit_centered_y(
                    &shaped,
                    pill.x + ((pill.w - shaped.width) * 0.5).floor(),
                    pill.y,
                    pill.h,
                    c,
                    clip,
                );
                // Its actions left of the count, while hovered (or running),
                // right to left.
                let actions: &[(ScmSectionAction, Icon, &str)] = match section {
                    ScmSection::Merge | ScmSection::Stashes => &[],
                    ScmSection::Staged => {
                        &[(ScmSectionAction::Unstage, Icon::Minus, "Unstage All")]
                    }
                    ScmSection::Changes => &[
                        (ScmSectionAction::Stage, Icon::Plus, "Stage All"),
                        (ScmSectionAction::Discard, Icon::RotateCcw, "Discard All"),
                    ],
                };
                let section_busy = busy
                    .iter()
                    .any(|b| matches!(b, ScmTarget::Section(s, _) if *s == section));
                let header_hovered = matches!(
                    ui_state.hovered,
                    Some(h) if h == id
                        || matches!(h, WidgetId::ScmSectionAction(s, _) if s == section)
                );
                let mut title_right = pill.x - gap;
                if count > 0 && (header_hovered || section_busy) {
                    let size = rect.h - p.s(SPACE[1]);
                    let mut x = pill.x - p.s(SPACE[1]);
                    for &(action, icon, tip) in actions {
                        x -= size;
                        let slot =
                            Rect::new(x, rect.y + ((rect.h - size) * 0.5).floor(), size, size);
                        let spin = busy.contains(&ScmTarget::Section(section, action));
                        row_button(
                            p,
                            ui_state,
                            hits,
                            slot,
                            icon,
                            WidgetId::ScmSectionAction(section, action),
                            tip,
                            spin,
                            clip,
                            now,
                        );
                        x -= p.s(SPACE[1]);
                    }
                    title_right = x - gap;
                }
                let title_w = (title_right - title_x).max(0.0);
                if title_w > 4.0 {
                    let title = section.title().to_uppercase();
                    let shaped = p.styled(&title, LABEL_STRONG, Some(title_w));
                    let fg = rgba(t.text_muted, 1.0);
                    p.emit_centered_y(&shaped, title_x, rect.y, rect.h, fg, clip);
                }
                continue;
            }
            ScmRow::File { index, staged } => (index, staged),
            ScmRow::Stash { index } => {
                let Some(s) = stashes.iter().find(|s| s.index == index) else {
                    continue;
                };
                let expanded = state.stash_expanded.contains(&index);
                stash_row(p, ui_state, hits, rect, list, s, expanded, busy, now);
                continue;
            }
            ScmRow::StashFile { stash, file } => {
                let Some(path) = state
                    .stash_files
                    .get(&stash)
                    .and_then(|f| f.get(file as usize))
                else {
                    continue;
                };
                let id = WidgetId::ScmStashFile(stash, file);
                hits.push(HitRegion {
                    id,
                    rect: clip,
                    cursor: CursorIcon::Pointer,
                    tooltip: Some(path.clone()),
                    enabled: true,
                });
                let hover = ui_state.hover_t(id, now);
                if hover > 0.001 {
                    let tint = p.hover_fill(hover);
                    p.rect(rect, tint, None, radius, list);
                }
                let (dir, name) = path.rsplit_once('/').unwrap_or(("", path.as_str()));
                let x = inner_x + icon_px * 2.0;
                p.file_icon(
                    file_icon(name),
                    Rect::new(x, rect.y, icon_px, rect.h),
                    icon_px,
                    1.0,
                    clip,
                );
                let name_x = x + icon_px + gap;
                let shaped = p.styled(name, LABEL, Some((rect.right() - name_x).max(0.0)));
                let fg = p.fg(0.9);
                p.emit_centered_y(&shaped, name_x, rect.y, rect.h, fg, clip);
                let dir_x = name_x + shaped.width + gap;
                if !dir.is_empty() && rect.right() - dir_x > p.s(SPACE[5]) {
                    let d = p.styled(dir, CAPTION, Some(rect.right() - dir_x));
                    p.emit_centered_y(&d, dir_x, rect.y, rect.h, rgba(t.text_muted, 1.0), clip);
                }
                continue;
            }
        };
        let Some(file) = changes.files.get(index) else {
            continue;
        };
        let key = RowKey {
            path: file.path.clone(),
            staged,
        };
        let rid = row_id(index, staged);
        let id = WidgetId::ScmFile(rid);
        hits.push(HitRegion {
            id,
            rect: clip,
            cursor: CursorIcon::Pointer,
            tooltip: Some(file.path.clone()),
            enabled: true,
        });
        let row_busy = busy
            .iter()
            .any(|b| matches!(b, ScmTarget::Row(k, _) if *k == key));
        let row_hovered = matches!(
            ui_state.hovered,
            Some(WidgetId::ScmFile(h) | WidgetId::ScmRowAction(h, _)) if h == rid
        );
        if state.is_selected(&key) {
            let fill = if focused {
                rgba(t.accent_soft, 1.0)
            } else {
                p.fg(StateAlpha::SELECTED)
            };
            p.rect(rect, fill, None, radius, list);
        } else {
            let hover = ui_state.hover_t(id, now);
            if hover > 0.001 {
                let tint = p.hover_fill(hover);
                p.rect(rect, tint, None, radius, list);
            }
        }
        if focused && state.cursor.as_ref() == Some(&key) {
            p.rect(rect, [0.0; 4], Some(rgba(t.accent, 1.0)), radius, list);
        }

        let (kind, stat) = if staged {
            (file.staged, file.staged_stat)
        } else {
            (file.unstaged, file.unstaged_stat)
        };
        // Status letter at the far right, `+N −M` before it.
        let mut right = rect.right() - p.s(SPACE[2]);
        if let Some(kind) = kind {
            let badge = GitBadge::of(kind);
            let letter = p.styled(badge.letter(), LABEL_STRONG, None);
            let slot_x = right - badge_w;
            let lx = slot_x + ((badge_w - letter.width) * 0.5).floor();
            p.emit_centered_y(
                &letter,
                lx,
                rect.y,
                rect.h,
                rgba(badge_color(&t, badge), 1.0),
                clip,
            );
            right = slot_x - gap;
        }
        if row_hovered || row_busy {
            // Buttons instead of `+N −M`, right to left: stage/unstage,
            // discard (unstaged only), open file.
            let size = rect.h - p.s(SPACE[1]);
            let y = rect.y + ((rect.h - size) * 0.5).floor();
            let conflicted = file.unstaged == Some(crate::git::ChangeKind::Conflict);
            let actions: &[(ScmRowAction, Icon, &str)] = if conflicted {
                &[
                    (ScmRowAction::MarkResolved, Icon::Check, "Mark Resolved"),
                    (
                        ScmRowAction::AcceptTheirs,
                        Icon::ArrowRight,
                        "Accept Theirs",
                    ),
                    (ScmRowAction::AcceptOurs, Icon::ArrowLeft, "Accept Ours"),
                    (ScmRowAction::OpenFile, Icon::FileText, "Open File"),
                ]
            } else if staged {
                &[
                    (ScmRowAction::Unstage, Icon::Minus, "Unstage Changes"),
                    (ScmRowAction::OpenFile, Icon::FileText, "Open File"),
                ]
            } else {
                &[
                    (ScmRowAction::Stage, Icon::Plus, "Stage Changes"),
                    (ScmRowAction::Discard, Icon::RotateCcw, "Discard Changes"),
                    (ScmRowAction::OpenFile, Icon::FileText, "Open File"),
                ]
            };
            for &(action, icon, tip) in actions {
                right -= size;
                let spin = busy.contains(&ScmTarget::Row(key.clone(), action));
                row_button(
                    p,
                    ui_state,
                    hits,
                    Rect::new(right, y, size, size),
                    icon,
                    WidgetId::ScmRowAction(rid, action),
                    tip,
                    spin,
                    clip,
                    now,
                );
                right -= p.s(SPACE[1]);
            }
        } else {
            let (plus, minus) = stat_label(stat);
            for (text, color) in [(minus, t.git_deleted), (plus, t.git_added)] {
                if let Some(text) = text {
                    let shaped = p.styled(&text, CAPTION, None);
                    right -= shaped.width;
                    p.emit_centered_y(&shaped, right, rect.y, rect.h, rgba(color, 1.0), clip);
                    right -= p.s(SPACE[1]);
                }
            }
        }

        // Type icon, name, then its folder dimmed.
        let (dir, name) = file
            .path
            .rsplit_once('/')
            .map_or(("", file.path.as_str()), |(d, n)| (d, n));
        let icon_x = inner_x;
        p.file_icon(
            file_icon(name),
            Rect::new(icon_x, rect.y, icon_px, rect.h),
            icon_px,
            1.0,
            clip,
        );
        let name_x = icon_x + icon_px + gap;
        let avail = (right - gap - name_x).max(0.0);
        if avail > 4.0 {
            let shaped = p.styled(name, LABEL, Some(avail));
            let fg = p.fg(0.9);
            p.emit_centered_y(&shaped, name_x, rect.y, rect.h, fg, clip);
            let dir_x = name_x + shaped.width + gap;
            let dir_w = right - gap - dir_x;
            let dir_text = match &file.old_path {
                Some(old) if staged => format!("{old} \u{2192}"),
                _ => dir.to_owned(),
            };
            if dir_w > p.s(SPACE[5]) && !dir_text.is_empty() {
                let shaped = p.styled(&dir_text, CAPTION, Some(dir_w));
                p.emit_centered_y(
                    &shaped,
                    dir_x,
                    rect.y,
                    rect.h,
                    rgba(t.text_muted, 1.0),
                    clip,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::RemoteInfo;

    fn info(upstream: bool, ahead: u32, behind: u32, remotes: usize) -> RepoInfo {
        RepoInfo {
            head: HeadState::Branch("main".to_owned()),
            upstream: upstream.then(|| "origin/main".to_owned()),
            ahead,
            behind,
            operation: None,
            branches: Vec::new(),
            tags: Vec::new(),
            remotes: (0..remotes)
                .map(|i| RemoteInfo {
                    name: format!("r{i}"),
                    fetch_url: String::new(),
                })
                .collect(),
            stashes: Vec::new(),
        }
    }

    #[test]
    fn nothing_to_commit_offers_to_send_the_commits() {
        let ahead = info(true, 2, 1, 1);
        assert_eq!(
            MainButton::choose("", true, Some(&ahead)),
            MainButton::Sync {
                behind: 1,
                ahead: 2
            }
        );
        assert_eq!(
            MainButton::Sync {
                behind: 0,
                ahead: 2
            }
            .label(),
            "Sync Changes 2\u{2191}"
        );
        // A message or changes keep Commit.
        assert_eq!(
            MainButton::choose("fix: x", true, Some(&ahead)),
            MainButton::Commit { enabled: true }
        );
        assert_eq!(
            MainButton::choose("", false, Some(&ahead)),
            MainButton::Commit { enabled: false }
        );
        // Up to date: Commit, disabled.
        assert_eq!(
            MainButton::choose("", true, Some(&info(true, 0, 0, 1))),
            MainButton::Commit { enabled: false }
        );
        // No upstream: publish the branch, or the repository without remotes.
        assert_eq!(
            MainButton::choose("", true, Some(&info(false, 0, 0, 1))),
            MainButton::PublishBranch
        );
        assert_eq!(
            MainButton::choose("", true, Some(&info(false, 0, 0, 0))),
            MainButton::PublishRepository
        );
        // No commits yet (unborn branch): Commit.
        let mut unborn = info(false, 0, 0, 1);
        unborn.head = HeadState::Unborn("main".to_owned());
        assert_eq!(
            MainButton::choose("", true, Some(&unborn)),
            MainButton::Commit { enabled: false }
        );
    }
}
