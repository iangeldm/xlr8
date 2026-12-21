//! Status line under the terminal (v0.16.0): the shell with its logo, the
//! abbreviated cwd (with the full path as tooltip) and, right-aligned, the
//! git block (hidden outside repos). It sits on the `chrome` surface between
//! the side panels, under a hairline (SPEC 27).

#[allow(unused_imports)]
use crate::ui::design::*;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use winit::window::CursorIcon;

use crate::config::StatusItem;
use crate::config::theme::Theme;
use crate::git::GitStatus;
use crate::renderer::Renderer;
use crate::shell::profiles::{Profile, ShellKind};
use crate::usage::AppUsage;

use super::design::{
    ACTIVITY_DOT, CAPTION, ICON_SM, SPACE, TypeStyle, WEIGHT_MEDIUM, metric_statusbar_h,
};
use super::icons::Icon;
use super::layout::{Padding, Rect, rgba};
use super::primitives::UiDrawList;
use super::state::{HitRegion, WidgetId};
use super::text::{TextCache, UiFont};
use super::widgets::Painter;

/// Physical pixel height of the status bar for effective scale `scale`
/// (`ui_scale * window_scale`).
pub fn height_px(scale: f32) -> f32 {
    if HIDDEN.load(Ordering::Relaxed) {
        return 0.0;
    }
    (metric_statusbar_h() * scale).round().max(1.0)
}

/// `layout.status_bar.visible: false`: the bar takes no height.
static HIDDEN: AtomicBool = AtomicBool::new(false);

pub fn set_visible(visible: bool) {
    HIDDEN.store(!visible, Ordering::Relaxed);
}

/// Resolves the icon for the active shell profile.
pub fn profile_icon(profile: Option<&Profile>) -> Icon {
    if let Some(p) = profile {
        if let Some(name) = p.icon.as_deref()
            && let Some(icon) = Icon::from_name(name)
        {
            return icon;
        }
        if p.ssh.is_some() {
            return Icon::Server;
        }
        return match p.kind() {
            ShellKind::Pwsh | ShellKind::PowerShell => Icon::SquareTerminal,
            ShellKind::Bash | ShellKind::Zsh | ShellKind::Fish | ShellKind::Other => Icon::Terminal,
        };
    }
    Icon::Terminal
}

/// Abbreviates `path` for display:
/// 1. Replaces a leading `home` directory with `~`.
/// 2. When longer than `max_chars`, shortens intermediate segments to their
///    first character (e.g. `~/Desktop/dev/xlr8` → `~/D/d/xlr8`), preserving
///    the root/`~` prefix and the final segment.
pub fn abbreviate_cwd(path: &Path, home: Option<&Path>, max_chars: usize) -> String {
    let raw = path.to_string_lossy();
    if raw.is_empty() {
        return String::new();
    }

    // Detect leading home match (case-insensitive on Windows).
    let (prefix, rest) = match home.and_then(|h| strip_home(&raw, &h.to_string_lossy())) {
        Some(tail) => ("~", tail),
        None => ("", raw.as_ref()),
    };

    let sep = if prefix == "~" || !raw.contains('\\') {
        '/'
    } else {
        '\\'
    };

    let mut display = if prefix == "~" {
        if rest.is_empty() {
            "~".to_owned()
        } else {
            let norm = rest.replace('\\', "/");
            format!("~/{}", norm.trim_start_matches('/'))
        }
    } else {
        raw.into_owned()
    };

    if display.chars().count() <= max_chars {
        return display;
    }

    // Split into segments, keeping the first (root / drive / `~`) and last
    // segment intact while collapsing middle segments to their first char.
    let parts: Vec<&str> = display.split(['/', '\\']).collect();
    if parts.len() <= 2 {
        return display;
    }
    let last_idx = parts.len() - 1;
    let mut out = Vec::with_capacity(parts.len());
    for (i, part) in parts.iter().enumerate() {
        if i == 0 || i == last_idx || part.is_empty() {
            out.push((*part).to_owned());
        } else if let Some(first) = part.chars().next() {
            out.push(first.to_string());
        }
    }
    display = out.join(&sep.to_string());
    display
}

fn strip_home<'a>(path: &'a str, home: &str) -> Option<&'a str> {
    let home = home.trim_end_matches(['/', '\\']);
    if home.is_empty() {
        return None;
    }
    let matches = if cfg!(windows) || home.contains('\\') || path.contains('\\') {
        path.len() >= home.len()
            && path.is_char_boundary(home.len())
            && path[..home.len()].eq_ignore_ascii_case(home)
    } else {
        path.starts_with(home)
    };
    if !matches {
        return None;
    }
    let tail = &path[home.len()..];
    if tail.is_empty() {
        Some("")
    } else if tail.starts_with('/') || tail.starts_with('\\') {
        Some(&tail[1..])
    } else {
        None
    }
}

fn git_tooltip(git: &GitStatus) -> String {
    let mut parts = vec![format!("Branch: {}", git.branch)];
    if git.ahead > 0 || git.behind > 0 {
        parts.push(format!("↑{} ↓{}", git.ahead, git.behind));
    }
    if git.dirty {
        parts.push("Uncommitted changes".into());
    }
    if git.added > 0 || git.deleted > 0 {
        parts.push(format!("+{} −{}", git.added, git.deleted));
    }
    parts.join(" · ")
}

/// Renders the status bar (v0.16.0) in `bar`, the strip under the terminal
/// between the side panels: no surface and no border, only the terminal's
/// background. Left: the shell's logo (or the profile's icon) and name, a
/// folder icon and the abbreviated cwd; right: the git block (branch icon
/// and name, ahead / behind, dirty dot, `+N −M`). All in `CAPTION`.
#[allow(clippy::too_many_arguments)]
pub fn render_statusbar(
    profile: Option<&Profile>,
    profile_name: &str,
    cwd: Option<&Path>,
    home: Option<&Path>,
    git: Option<&GitStatus>,
    activity: Option<(&str, bool)>,
    usage: Option<AppUsage>,
    forwards: usize,
    items: &[StatusItem],
    theme: &Theme,
    bar: Rect,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
    hovered: Option<WidgetId>,
) {
    if bar.h <= 0.0 || bar.w <= 0.0 {
        return;
    }
    let mut p = Painter::new(renderer, text_cache, out, theme, scale);
    let t = *p.tokens();
    p.base(bar, rgba(t.chrome, 1.0), bar);
    let line = p.hairline();
    p.rect(
        Rect::new(bar.x, bar.y, bar.w, line),
        rgba(t.border, 1.0),
        None,
        0.0,
        bar,
    );
    let pad_x = p.s(SPACE[4]);
    let inner = bar.inset(Padding {
        top: 0.0,
        right: pad_x,
        bottom: 0.0,
        left: pad_x,
    });
    let gap = p.s(SPACE[2]);
    let group_gap = p.s(SPACE[5]);
    let icon_px = p.s(ICON_SM);
    let fg = p.fg(1.0);
    let muted = rgba(t.text_muted, 1.0);
    let mono = TypeStyle {
        font: UiFont::Mono,
        ..CAPTION
    };
    let medium = TypeStyle {
        weight: WEIGHT_MEDIUM,
        ..CAPTION
    };

    // Right: the listed git and activity pieces, right to left.
    let mut x = inner.x;
    let mut right = inner.right();
    for item in items {
        match item {
            StatusItem::Branch => {
                let Some(git) = git else {
                    continue;
                };
                let git_right = right;
                let text_right = |p: &mut Painter, right: &mut f32, text: &str, color: [f32; 4]| {
                    let shaped = p.styled(text, mono, None);
                    *right -= shaped.width.ceil();
                    p.emit_centered_y(&shaped, *right, inner.y, inner.h, color, bar);
                    *right -= gap;
                };
                if git.deleted > 0 {
                    let color = rgba(t.git_deleted, 1.0);
                    text_right(&mut p, &mut right, &format!("−{}", git.deleted), color);
                }
                if git.added > 0 {
                    let color = rgba(t.git_added, 1.0);
                    text_right(&mut p, &mut right, &format!("+{}", git.added), color);
                }
                if git.dirty {
                    let dot = p.s(ACTIVITY_DOT).max(4.0);
                    right -= dot;
                    p.rect(
                        Rect::new(right, inner.y + ((inner.h - dot) * 0.5).floor(), dot, dot),
                        rgba(t.warning, 1.0),
                        None,
                        dot * 0.5,
                        bar,
                    );
                    right -= gap;
                }
                if git.behind > 0 {
                    text_right(&mut p, &mut right, &format!("↓{}", git.behind), muted);
                }
                if git.ahead > 0 {
                    text_right(&mut p, &mut right, &format!("↑{}", git.ahead), muted);
                }
                let branch = p.styled(&git.branch, medium, Some(p.s(STATUS_BRANCH_MAX_W)));
                right -= branch.width.ceil();
                p.emit_centered_y(&branch, right, inner.y, inner.h, fg, bar);
                right -= gap + icon_px;
                p.icon(
                    Icon::GitBranch,
                    Rect::new(right, inner.y, icon_px, inner.h),
                    icon_px,
                    muted,
                    bar,
                );
                hits.push(HitRegion {
                    id: WidgetId::StatusGit,
                    rect: Rect::new(
                        right - gap,
                        bar.y,
                        (git_right - right + gap * 2.0).max(0.0),
                        bar.h,
                    ),
                    cursor: CursorIcon::Default,
                    tooltip: Some(git_tooltip(git)),
                    enabled: false,
                });
                right -= group_gap;
            }
            // A running source control operation (SPEC 17): «Pushing…».
            StatusItem::Activity => {
                let Some((activity, cancellable)) = activity else {
                    continue;
                };
                if cancellable {
                    // `✕` cancels the network operation.
                    right -= icon_px;
                    let slot = Rect::new(right, inner.y, icon_px, inner.h);
                    let hovered = ui_state_hovered(hovered, WidgetId::StatusScmCancel);
                    let color = if hovered { rgba(t.accent, 1.0) } else { muted };
                    p.icon(Icon::Close, slot, icon_px, color, bar);
                    hits.push(HitRegion {
                        id: WidgetId::StatusScmCancel,
                        rect: Rect::new(right - gap * 0.5, bar.y, icon_px + gap, bar.h),
                        cursor: CursorIcon::Pointer,
                        tooltip: Some("Cancel".to_owned()),
                        enabled: true,
                    });
                    right -= gap;
                }
                let shaped = p.styled(activity, medium, Some(p.s(STATUS_BRANCH_MAX_W)));
                right -= shaped.width.ceil();
                p.emit_centered_y(&shaped, right, inner.y, inner.h, muted, bar);
                right -= gap + icon_px;
                super::widgets::spinner(
                    &mut p,
                    Rect::new(right, inner.y, icon_px, inner.h),
                    icon_px * 0.8,
                    muted,
                    bar,
                    std::time::Instant::now(),
                );
                right -= group_gap;
            }
            StatusItem::Profile | StatusItem::Cwd => {}
        }
    }

    // The port forwardings of an SSH tab (SPEC 36): opens their popover.
    if forwards > 0 {
        let shaped = p.styled(&format!("⇄ {forwards}"), medium, None);
        right -= shaped.width.ceil();
        let color = if ui_state_hovered(hovered, WidgetId::StatusForwards) {
            rgba(t.accent, 1.0)
        } else {
            fg
        };
        p.emit_centered_y(&shaped, right, inner.y, inner.h, color, bar);
        hits.push(HitRegion {
            id: WidgetId::StatusForwards,
            rect: Rect::new(right - gap, bar.y, shaped.width.ceil() + gap * 2.0, bar.h),
            cursor: CursorIcon::Pointer,
            tooltip: Some("Port forwardings".to_owned()),
            enabled: true,
        });
        right -= group_gap;
    }

    // Live app resource usage (CPU, GPU, RAM) when enabled in settings.
    if let Some(usage) = usage {
        let item_gap = p.s(SPACE[3]);
        let icon_gap = p.s(SPACE[1]);
        let cpu_str = usage.cpu_text();
        let gpu_str = usage.gpu_text();
        let ram_str = usage.ram_text();
        let cpu_t = p.styled(&cpu_str, mono, None);
        let gpu_t = p.styled(&gpu_str, mono, None);
        let ram_t = p.styled(&ram_str, mono, None);
        let total_w = icon_px * 3.0
            + icon_gap * 3.0
            + cpu_t.width.ceil()
            + gpu_t.width.ceil()
            + ram_t.width.ceil()
            + item_gap * 2.0;
        if right - total_w > x {
            let usage_right = right;
            let value_color = p.fg(0.85);
            for (i, (icon, shaped)) in [
                (Icon::MemoryStick, &ram_t),
                (Icon::Gpu, &gpu_t),
                (Icon::Cpu, &cpu_t),
            ]
            .into_iter()
            .enumerate()
            {
                if i > 0 {
                    right -= item_gap;
                }
                right -= shaped.width.ceil();
                p.emit_centered_y(shaped, right, inner.y, inner.h, value_color, bar);
                right -= icon_gap + icon_px;
                p.icon(
                    icon,
                    Rect::new(right, inner.y, icon_px, inner.h),
                    icon_px,
                    muted,
                    bar,
                );
            }
            hits.push(HitRegion {
                id: WidgetId::StatusUsage,
                rect: Rect::new(
                    right - gap * 0.5,
                    bar.y,
                    (usage_right - right + gap).max(0.0),
                    bar.h,
                ),
                cursor: CursorIcon::Default,
                tooltip: Some(usage.tooltip()),
                enabled: false,
            });
            right -= group_gap;
        }
    }

    // Left: the listed profile and folder, in order.
    for (i, item) in items.iter().enumerate() {
        match item {
            // The shell's logo and the profile name.
            StatusItem::Profile => {
                let slot = Rect::new(x, inner.y, icon_px, inner.h);
                match profile.and_then(super::brands::shell_brand) {
                    Some(brand) => p.brand(brand, slot, icon_px, 1.0, bar),
                    None => p.icon(profile_icon(profile), slot, icon_px, muted, bar),
                }
                x += icon_px + gap;
                let name = p.styled(profile_name, medium, Some(p.s(STATUS_NAME_MAX_W)));
                p.emit_centered_y(&name, x, inner.y, inner.h, fg, bar);
                x += name.width.ceil() + group_gap;
            }
            // A folder icon and the abbreviated cwd.
            StatusItem::Cwd => {
                let Some(cwd_path) = cwd else {
                    continue;
                };
                // Room kept for a profile name listed after the path.
                let reserved = if items.iter().skip(i + 1).any(|&x| x == StatusItem::Profile) {
                    p.s(STATUS_NAME_MAX_W) + icon_px + gap + group_gap
                } else {
                    0.0
                };
                let rem_w = (right - x - reserved - icon_px - gap).max(0.0);
                if rem_w > p.s(SPACE[5]) {
                    let hover_path = ui_state_hovered(hovered, WidgetId::StatusCwd);
                    let path_color = if hover_path {
                        rgba(t.accent, 1.0)
                    } else {
                        muted
                    };
                    p.icon(
                        Icon::Folder,
                        Rect::new(x, inner.y, icon_px, inner.h),
                        icon_px,
                        path_color,
                        bar,
                    );
                    x += icon_px + gap;
                    let char_w =
                        (CAPTION.size * crate::ui::design::shape().text_scale() * scale * 0.62)
                            .max(1.0);
                    let approx_chars = ((rem_w / char_w).floor() as usize).max(12);
                    // Room for the «Open with» chevron after the path.
                    let chevron_w = icon_px + gap * 2.0;
                    let text_w = (rem_w - chevron_w).max(0.0);
                    let abbrev = abbreviate_cwd(cwd_path, home, approx_chars);
                    let shaped = p.styled(&abbrev, mono, Some(text_w));
                    let path_w = shaped.width.min(text_w).ceil();
                    // The folder and the path open the folder in the file manager.
                    let path_hit =
                        Rect::new(x - icon_px - gap, bar.y, path_w + icon_px + gap, bar.h);
                    let clip = Rect::new(x, bar.y, text_w, bar.h);
                    p.emit_centered_y(&shaped, x, inner.y, inner.h, path_color, clip);
                    hits.push(HitRegion {
                        id: WidgetId::StatusCwd,
                        rect: path_hit,
                        cursor: CursorIcon::Pointer,
                        tooltip: Some(format!(
                            "Open in file manager — {}",
                            cwd_path.to_string_lossy()
                        )),
                        enabled: true,
                    });
                    // «Open with»: the installed editors.
                    let chevron =
                        Rect::new(x + path_w + gap * 0.5, inner.y, icon_px + gap, inner.h);
                    let hover_menu = ui_state_hovered(hovered, WidgetId::StatusOpenWith);
                    let color = if hover_menu {
                        rgba(t.accent, 1.0)
                    } else {
                        muted
                    };
                    if hover_menu {
                        let h = (icon_px + gap).min(inner.h);
                        let tint = p.hover_fill(1.0);
                        let r = p.s(super::design::radius_sm());
                        p.rect(
                            Rect::new(
                                chevron.x,
                                inner.y + ((inner.h - h) * 0.5).floor(),
                                chevron.w,
                                h,
                            ),
                            tint,
                            None,
                            r,
                            bar,
                        );
                    }
                    p.icon(Icon::ChevronDown, chevron, icon_px, color, bar);
                    hits.push(HitRegion {
                        id: WidgetId::StatusOpenWith,
                        rect: Rect::new(chevron.x, bar.y, chevron.w, bar.h),
                        cursor: CursorIcon::Pointer,
                        tooltip: Some("Open with…".to_owned()),
                        enabled: true,
                    });
                }
            }
            StatusItem::Branch | StatusItem::Activity => {}
        }
    }
}

fn ui_state_hovered(hovered: Option<WidgetId>, id: WidgetId) -> bool {
    hovered == Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn abbreviate_replaces_home_on_unix_and_windows() {
        let unix_home = Path::new("/home/alice");
        assert_eq!(
            abbreviate_cwd(Path::new("/home/alice"), Some(unix_home), 40),
            "~"
        );
        assert_eq!(
            abbreviate_cwd(Path::new("/home/alice/dev/xlr8"), Some(unix_home), 40),
            "~/dev/xlr8"
        );

        let win_home = Path::new(r"C:\Users\Alice");
        assert_eq!(
            abbreviate_cwd(
                Path::new(r"c:\users\alice\Desktop\dev\xlr8"),
                Some(win_home),
                40
            ),
            "~/Desktop/dev/xlr8"
        );
    }

    #[test]
    fn abbreviate_shortens_middle_segments_for_long_paths() {
        let home = Path::new("/home/alice");
        let long = PathBuf::from("/home/alice/workspace/projects/rust/xlr8");
        assert_eq!(abbreviate_cwd(&long, Some(home), 20), "~/w/p/r/xlr8");

        let outside = Path::new(r"D:\Work\Repositories\Terminal\xlr8");
        assert_eq!(abbreviate_cwd(outside, Some(home), 20), r"D:\W\R\T\xlr8");
    }

    #[test]
    fn abbreviate_does_not_match_partial_home_prefix() {
        let home = Path::new("/home/al");
        assert_eq!(
            abbreviate_cwd(Path::new("/home/alice/dev"), Some(home), 40),
            "/home/alice/dev"
        );
    }
}
