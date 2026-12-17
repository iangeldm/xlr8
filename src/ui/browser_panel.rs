//! The built-in browser panel (SPEC 14): docked on the right of the
//! terminal or floating over it. xlr8 draws its frame, toolbar (back,
//! forward, reload, address field, device, console, DevTools, system
//! browser, float/dock, close), the strip of local servers and the start
//! page; the page itself is a native webview placed over the returned
//! rectangle.

use winit::window::CursorIcon;

use crate::browser::{BrowserPanel, Device, device_viewport};
use crate::ui::float::{self, PanelKind, PanelMode};

use super::design::{
    BODY, CAPTION, ICON_MD, ICON_SM, INDICATOR, LABEL, SPACE, TITLE, metric_control_h, radius_md,
    radius_sm,
};
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::state::{HitRegion, UiState, WidgetId};
use super::text::UiFont;
use super::widgets::{self, EditView, Painter};

/// A control of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrowserPart {
    Back,
    Forward,
    /// Reload, or stop while loading.
    Reload,
    Url,
    Device,
    Console,
    DevTools,
    /// Open the page in the system browser.
    External,
    /// Float when docked, dock when floating.
    Detach,
    Close,
    /// The docked panel's left edge.
    Resize,
    /// A local server chip (strip or start page).
    Server(u16),
    /// The start page's empty area.
    Body,
}

/// A local server offered by the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub port: u16,
    pub url: String,
}

pub struct BrowserParams<'a> {
    pub state: &'a BrowserPanel,
    /// Listening servers of every tab, the active tab's first.
    pub servers: &'a [Server],
    /// The docked area or the floating rectangle (physical).
    pub area: Rect,
    pub resizing: bool,
    /// In the tools panel (v0.17.0): no edge, no close or float buttons
    /// (the panel has its own).
    pub embedded: bool,
}

/// Where things were drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BrowserLayout {
    /// The whole panel.
    pub panel: Rect,
    /// Where the webview goes (`None`: the start page shows).
    pub page: Option<Rect>,
}

fn id(part: BrowserPart) -> WidgetId {
    WidgetId::Browser(part)
}

fn push(
    hits: &mut Vec<HitRegion>,
    part: BrowserPart,
    rect: Rect,
    cursor: CursorIcon,
    tip: Option<String>,
) {
    hits.push(HitRegion {
        id: id(part),
        rect,
        cursor,
        tooltip: tip,
        enabled: true,
    });
}

/// A square ghost icon button with a tooltip; `active` raises it.
#[allow(clippy::too_many_arguments)]
fn tool(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    rect: Rect,
    icon: Icon,
    part: BrowserPart,
    tip: &str,
    enabled: bool,
    active: bool,
    clip: Rect,
) {
    let t = *p.tokens();
    let wid = id(part);
    let radius = p.s(radius_md());
    if active {
        p.rect(rect, rgba(t.accent, 0.16), None, radius, clip);
    }
    if enabled && ui.hovered == Some(wid) {
        let tint = p.fg(0.08);
        p.rect(rect, tint, None, radius, clip);
    }
    let color = if !enabled {
        p.fg(0.3)
    } else if active {
        rgba(t.accent, 1.0)
    } else if ui.hovered == Some(wid) {
        p.fg(1.0)
    } else {
        rgba(t.text_muted, 1.0)
    };
    let px = p.s(ICON_SM);
    p.icon(icon, rect, px, color, clip);
    hits.push(HitRegion {
        id: wid,
        rect,
        cursor: CursorIcon::Pointer,
        tooltip: Some(tip.to_owned()),
        enabled,
    });
}

/// Draws the panel and returns its layout.
#[allow(clippy::too_many_arguments)]
pub fn render_browser(
    p: &mut Painter,
    params: &BrowserParams<'_>,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    clip: Rect,
) -> BrowserLayout {
    let st = params.state;
    let t = *p.tokens();
    let floating = st.mode == PanelMode::Floating;
    let area = params.area;
    if area.w < 1.0 || area.h < 1.0 {
        return BrowserLayout::default();
    }
    let content = if floating {
        let title = if st.page.title.trim().is_empty() {
            "Browser"
        } else {
            st.page.title.trim()
        };
        float::render_frame(
            p,
            ui,
            hits,
            PanelKind::Browser,
            area,
            Icon::Globe,
            title,
            "Dock to the right",
            clip,
        )
    } else if params.embedded {
        p.rect(area, rgba(t.chrome, 1.0), None, 0.0, clip);
        push(hits, BrowserPart::Body, area, CursorIcon::Default, None);
        area
    } else {
        p.rect(area, rgba(t.chrome, 1.0), None, 0.0, clip);
        push(hits, BrowserPart::Body, area, CursorIcon::Default, None);
        let hover = ui.hovered == Some(id(BrowserPart::Resize)) || params.resizing;
        let (w, color) = if hover {
            (p.s(INDICATOR).max(2.0), rgba(t.accent, 1.0))
        } else {
            (p.hairline(), rgba(t.border, 1.0))
        };
        p.rect(Rect::new(area.x, area.y, w, area.h), color, None, 0.0, clip);
        let line = p.hairline();
        Rect::new(area.x + line, area.y, (area.w - line).max(0.0), area.h)
    };
    let clip_c = content.intersect(clip);

    // Toolbar.
    let pad = p.s(SPACE[2]);
    let bar_h = p.s(metric_control_h() + SPACE[3]);
    let bar = Rect::new(content.x, content.y, content.w, bar_h.min(content.h));
    let btn = p.s(metric_control_h()).min(bar.h);
    let by = bar.y + ((bar.h - btn) * 0.5).floor();
    let gap = p.s(SPACE[1]);
    let mut x = bar.x + pad;
    let has_page = !st.page.url.is_empty();
    for (icon, part, tip, enabled) in [
        (Icon::ArrowLeft, BrowserPart::Back, "Back", st.page.can_back),
        (
            Icon::ArrowRight,
            BrowserPart::Forward,
            "Forward",
            st.page.can_forward,
        ),
    ] {
        tool(
            p,
            ui,
            hits,
            Rect::new(x, by, btn, btn),
            icon,
            part,
            tip,
            enabled && has_page,
            false,
            clip_c,
        );
        x += btn + gap;
    }
    let (reload_icon, reload_tip) = if st.page.loading {
        (Icon::Close, "Stop")
    } else {
        (Icon::RotateCw, "Reload (F5)")
    };
    tool(
        p,
        ui,
        hits,
        Rect::new(x, by, btn, btn),
        reload_icon,
        BrowserPart::Reload,
        reload_tip,
        has_page,
        false,
        clip_c,
    );
    x += btn + pad;

    // Right side, from the right edge.
    let mut rx = bar.right() - pad;
    let mut right = |w: f32| {
        rx -= w;
        let r = Rect::new(rx, by, w, btn);
        rx -= gap;
        r
    };
    if !floating && !params.embedded {
        let r = right(btn);
        tool(
            p,
            ui,
            hits,
            r,
            Icon::Close,
            BrowserPart::Close,
            "Close browser",
            true,
            false,
            clip_c,
        );
    }
    let (detach_icon, detach_tip) = if floating {
        (Icon::PanelRight, "Dock to the right")
    } else {
        (Icon::PictureInPicture, "Float")
    };
    if !params.embedded {
        let r = right(btn);
        tool(
            p,
            ui,
            hits,
            r,
            detach_icon,
            BrowserPart::Detach,
            detach_tip,
            true,
            false,
            clip_c,
        );
    }
    let r = right(btn);
    tool(
        p,
        ui,
        hits,
        r,
        Icon::ExternalLink,
        BrowserPart::External,
        "Open in system browser",
        has_page,
        false,
        clip_c,
    );
    let r = right(btn);
    tool(
        p,
        ui,
        hits,
        r,
        Icon::Bug,
        BrowserPart::DevTools,
        "DevTools (F12)",
        has_page && st.unavailable.is_none(),
        false,
        clip_c,
    );
    let (device_icon, device_on) = match st.device {
        Device::Responsive => (Icon::Monitor, false),
        Device::Mobile => (Icon::Smartphone, true),
        Device::Tablet => (Icon::Tablet, true),
    };
    let r = right(btn);
    tool(
        p,
        ui,
        hits,
        r,
        device_icon,
        BrowserPart::Device,
        &format!("Viewport: {}", st.device.label()),
        true,
        device_on,
        clip_c,
    );
    // Console errors and warnings.
    if !st.console.is_empty() {
        let (label, tone) = if st.console.errors > 0 {
            (st.console.errors.to_string(), widgets::Tone::Error)
        } else {
            (st.console.warnings.to_string(), widgets::Tone::Warning)
        };
        let icon = if st.console.errors > 0 {
            Icon::Error
        } else {
            Icon::Warning
        };
        let w = widgets::badge_width(p, Some(icon), &label);
        let r = right(w.max(btn));
        let badge_h = p.s(CAPTION.line() + SPACE[1] * 2.0);
        widgets::badge(
            p,
            r.x + ((r.w - w) * 0.5).floor(),
            r.y + ((r.h - badge_h) * 0.5).floor(),
            Some(icon),
            &label,
            tone,
            clip_c,
        );
        let tip = format!(
            "{} errors, {} warnings — open DevTools{}",
            st.console.errors,
            st.console.warnings,
            st.console
                .last
                .as_deref()
                .map(|m| format!("\n{m}"))
                .unwrap_or_default()
        );
        let hit = Rect::new(r.x, r.y, r.w, r.h).intersect(clip_c);
        push(
            hits,
            BrowserPart::Console,
            hit,
            CursorIcon::Pointer,
            Some(tip),
        );
    }

    // Address field.
    let field = Rect::new(x, by, (rx - x).max(0.0), btn);
    if field.w > p.s(SPACE[7]) {
        let editing = st.field.is_some();
        widgets::field_box(p, field, editing, false, clip_c);
        let icon_px = p.s(ICON_SM);
        let icon_slot = Rect::new(field.x + p.s(SPACE[3]), field.y, icon_px, field.h);
        let secure = st.page.url.starts_with("https://");
        let local = crate::browser::local_port(&st.page.url).is_some();
        let (icon, color) = if local {
            (Icon::Terminal, rgba(t.success, 1.0))
        } else if secure {
            (Icon::FileLock, rgba(t.text_muted, 1.0))
        } else {
            (Icon::Globe, rgba(t.text_muted, 1.0))
        };
        p.icon(icon, icon_slot, icon_px, color, clip_c);
        let text_rect = Rect::new(
            icon_slot.right(),
            field.y,
            (field.right() - icon_slot.right()).max(0.0),
            field.h,
        );
        let edit = st.field.as_ref().map(|f| EditView {
            text: &f.text,
            cursor: f.cursor,
            all_selected: f.all_selected,
        });
        widgets::field_text(
            p,
            text_rect,
            &st.page.url,
            edit,
            "Port, URL or search",
            UiFont::Sans,
            field.intersect(clip_c),
        );
        push(
            hits,
            BrowserPart::Url,
            field.intersect(clip_c),
            CursorIcon::Text,
            None,
        );
    }
    // Loading line under the toolbar.
    let line = p.hairline();
    p.rect(
        Rect::new(bar.x, bar.bottom() - line, bar.w, line),
        rgba(t.border, 1.0),
        None,
        0.0,
        clip_c,
    );
    if st.page.loading {
        let h = p.s(INDICATOR).max(2.0);
        p.rect(
            Rect::new(bar.x, bar.bottom() - h, bar.w, h),
            rgba(t.accent, 0.9),
            None,
            0.0,
            clip_c,
        );
    }

    // Local servers strip.
    let mut top = bar.bottom();
    if !params.servers.is_empty() && has_page {
        let strip_h = p.s(metric_control_h());
        let strip = Rect::new(content.x, top, content.w, strip_h);
        let mut cx = strip.x + pad;
        let chip_h = p.s(CAPTION.line() + SPACE[1] * 2.0);
        let cy = strip.y + ((strip_h - chip_h) * 0.5).floor();
        let current = st.local_port();
        for s in params.servers {
            let label = format!(":{}", s.port);
            let shaped = p.styled(&label, CAPTION, None);
            let w = (shaped.width + p.s(SPACE[3]) * 2.0 + p.s(ICON_SM) + p.s(SPACE[1])).ceil();
            if cx + w > strip.right() - pad {
                break;
            }
            let r = Rect::new(cx, cy, w, chip_h);
            let wid = id(BrowserPart::Server(s.port));
            let on = current == Some(s.port);
            let fill = if on {
                rgba(t.accent, 0.18)
            } else {
                rgba(t.chip_background, 1.0)
            };
            p.rect(r, fill, Some(rgba(t.border, 1.0)), p.s(radius_sm()), clip_c);
            if ui.hovered == Some(wid) {
                let tint = p.fg(0.08);
                p.rect(r, tint, None, p.s(radius_sm()), clip_c);
            }
            let dot = p.s(ICON_SM);
            let color = if on {
                rgba(t.accent, 1.0)
            } else {
                rgba(t.success, 1.0)
            };
            p.icon(
                Icon::Terminal,
                Rect::new(r.x + p.s(SPACE[2]), r.y, dot, r.h),
                dot,
                color,
                clip_c,
            );
            let fg = p.fg(0.9);
            p.emit_centered_y(
                &shaped,
                r.x + p.s(SPACE[2]) + dot + p.s(SPACE[1]),
                r.y,
                r.h,
                fg,
                clip_c,
            );
            push(
                hits,
                BrowserPart::Server(s.port),
                r.intersect(clip_c),
                CursorIcon::Pointer,
                Some(s.url.clone()),
            );
            cx += w + p.s(SPACE[2]);
        }
        p.rect(
            Rect::new(strip.x, strip.bottom() - line, strip.w, line),
            rgba(t.border, 1.0),
            None,
            0.0,
            clip_c,
        );
        top = strip.bottom();
    }

    let body = Rect::new(content.x, top, content.w, (content.bottom() - top).max(0.0));
    if !has_page || st.unavailable.is_some() {
        render_start(p, params, ui, hits, body, clip_c);
        let panel = area;
        if floating {
            float::push_edges(p, hits, PanelKind::Browser, area);
        } else if !params.embedded {
            push_resize(p, hits, area);
        }
        return BrowserLayout { panel, page: None };
    }
    // The page: the device viewport over a background.
    p.rect(body, rgba(p.theme.background, 1.0), None, 0.0, clip_c);
    let page = device_viewport(body, st.device, p.scale);
    if floating {
        float::push_edges(p, hits, PanelKind::Browser, area);
    } else if !params.embedded {
        push_resize(p, hits, area);
    }
    BrowserLayout {
        panel: area,
        page: (page.w >= 1.0 && page.h >= 1.0).then_some(page),
    }
}

fn push_resize(p: &Painter, hits: &mut Vec<HitRegion>, area: Rect) {
    let w = p.s(SPACE[3]).max(4.0);
    push(
        hits,
        BrowserPart::Resize,
        Rect::new(area.x - (w * 0.5).floor(), area.y, w, area.h),
        CursorIcon::ColResize,
        None,
    );
}

/// The start page: what to type, the local servers as buttons, and why
/// pages go to the system browser when the webview is not available.
fn render_start(
    p: &mut Painter,
    params: &BrowserParams<'_>,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    body: Rect,
    clip: Rect,
) {
    let t = *p.tokens();
    let st = params.state;
    let max_w = (body.w - p.s(SPACE[6]) * 2.0).max(0.0);
    let (title, hint) = match &st.unavailable {
        Some(reason) => (
            "Pages open in the system browser".to_owned(),
            format!("The built-in browser is not available: {reason}."),
        ),
        None => (
            "Preview your app".to_owned(),
            "Type a port (3000), a URL or a search in the address bar, or pick a local server."
                .to_owned(),
        ),
    };
    let icon_px = p.s(super::design::ICON_LG);
    let title_t = p.styled(&title, TITLE, Some(max_w));
    let hint_t = p.styled(&hint, BODY, Some(max_w));
    let row_h = p.s(metric_control_h() + SPACE[2]);
    let rows = params.servers.len().min(6) as f32;
    let list_h = if rows > 0.0 {
        p.s(SPACE[5]) + rows * (row_h + p.s(SPACE[2]))
    } else {
        0.0
    };
    let total = icon_px + p.s(SPACE[4]) + title_t.height + p.s(SPACE[2]) + hint_t.height + list_h;
    let mut y = body.y + ((body.h - total) * 0.5).floor().max(p.s(SPACE[6]));
    let muted = rgba(t.text_muted, 1.0);
    p.icon(
        Icon::Globe,
        Rect::new(body.x, y, body.w, icon_px),
        icon_px,
        muted,
        clip,
    );
    y += icon_px + p.s(SPACE[4]);
    let fg = p.fg(1.0);
    p.emit(
        &title_t,
        body.x + ((body.w - title_t.width) * 0.5).floor(),
        y,
        fg,
        clip,
    );
    y += title_t.height + p.s(SPACE[2]);
    p.emit(
        &hint_t,
        body.x + ((body.w - hint_t.width) * 0.5).floor(),
        y,
        muted,
        clip,
    );
    y += hint_t.height + p.s(SPACE[5]);
    let w = p.s(320.0).min(max_w);
    let x = body.x + ((body.w - w) * 0.5).floor();
    for s in params.servers.iter().take(6) {
        let r = Rect::new(x, y, w, row_h);
        let wid = id(BrowserPart::Server(s.port));
        p.rect(
            r,
            rgba(t.surface_elevated, 1.0),
            Some(rgba(t.border, 1.0)),
            p.s(radius_md()),
            clip,
        );
        if ui.hovered == Some(wid) {
            let tint = p.fg(0.06);
            p.rect(r, tint, None, p.s(radius_md()), clip);
        }
        let icon_px = p.s(ICON_MD);
        p.icon(
            Icon::Terminal,
            Rect::new(r.x + p.s(SPACE[3]), r.y, icon_px, r.h),
            icon_px,
            rgba(t.success, 1.0),
            clip,
        );
        let tx = r.x + p.s(SPACE[3]) * 2.0 + icon_px;
        let label = p.styled(
            &s.url,
            LABEL,
            Some((r.right() - tx - p.s(SPACE[3])).max(8.0)),
        );
        p.emit_centered_y(&label, tx, r.y, r.h, fg, clip);
        push(
            hits,
            BrowserPart::Server(s.port),
            r.intersect(clip),
            CursorIcon::Pointer,
            None,
        );
        y += row_h + p.s(SPACE[2]);
    }
}
