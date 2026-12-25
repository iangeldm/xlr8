//! The Extensions view (SPEC 42): like Stats, it takes the terminal's place
//! between the side panels. The list with its search and switches on the
//! left; on the right, what the selected one is and does.

mod tools;

use winit::window::CursorIcon;

pub use tools::{Tools, tools_of};

use super::design::*;
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::settings::controls::LineEdit;
use super::settings::fields::SettingsPage;
use super::state::{HitRegion, UiState, WidgetId};
use super::widgets::{self, ButtonKind, Painter, Tone};
use crate::extensions::usage::Usage;
use crate::extensions::{ExtensionId, ExtensionSet, ExtensionSpec, ExtensionState};

/// What has the keyboard. `Tab` goes around them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Focus {
    #[default]
    Search,
    Switch,
    OffNow,
    Settings,
    /// Checks again which tools are installed.
    Refresh,
    /// The button of a tool, by its index.
    Tool(u8),
}

/// Interactive state of the open view.
#[derive(Debug, Clone)]
pub struct ExtensionsPanelState {
    pub search: LineEdit,
    pub selected: ExtensionId,
    pub focus: Focus,
    /// The focus came from the keyboard: it shows its ring.
    pub focus_visible: bool,
    /// The whole view.
    pub rect: Rect,
    pub list_rect: Rect,
    pub list_scroll: f32,
    pub list_max_scroll: f32,
    pub detail_rect: Rect,
    pub detail_scroll: f32,
    pub detail_max_scroll: f32,
    /// The selected row goes on screen in the next frame.
    reveal: bool,
    /// Where the buttons of the tools were in the last frame.
    stops: Vec<(Focus, Rect)>,
}

/// Which ones are on, and which of them are waiting to turn off.
#[derive(Debug, Clone, Copy, Default)]
pub struct States {
    pub on: ExtensionSet,
    pub turning_off: ExtensionSet,
    /// Their tools are being installed or removed: they cannot change.
    pub installing: ExtensionSet,
    /// Closing what they had open: they cannot change either.
    pub stopping: ExtensionSet,
}

impl States {
    pub fn of(self, id: ExtensionId) -> ExtensionState {
        match (self.on.contains(id), self.turning_off.contains(id)) {
            (false, _) => ExtensionState::Off,
            (true, false) => ExtensionState::On,
            (true, true) => ExtensionState::TurningOff,
        }
    }
}

/// Where the settings of `id` are.
pub fn settings_page(id: ExtensionId) -> Option<SettingsPage> {
    Some(match id {
        ExtensionId::Api => SettingsPage::Api,
        #[cfg(feature = "sql")]
        ExtensionId::Sql => SettingsPage::Sql,
        #[cfg(not(feature = "sql"))]
        ExtensionId::Sql => return None,
        ExtensionId::Browser => SettingsPage::Session,
        ExtensionId::Remote => SettingsPage::Remote,
        ExtensionId::Ssh => SettingsPage::Ssh,
        ExtensionId::LanguageServers | ExtensionId::Linters => SettingsPage::Files,
        ExtensionId::AiCommit => SettingsPage::SourceControl,
        ExtensionId::Utilities => return None,
    })
}

impl Default for ExtensionsPanelState {
    fn default() -> Self {
        Self {
            search: LineEdit::default(),
            selected: ExtensionId::Api,
            focus: Focus::default(),
            focus_visible: false,
            rect: Rect::default(),
            list_rect: Rect::default(),
            list_scroll: 0.0,
            list_max_scroll: 0.0,
            detail_rect: Rect::default(),
            detail_scroll: 0.0,
            detail_max_scroll: 0.0,
            reveal: false,
            stops: Vec::new(),
        }
    }
}

impl ExtensionsPanelState {
    /// The view on `id`.
    pub fn on(id: ExtensionId) -> Self {
        Self {
            selected: id,
            reveal: true,
            ..Self::default()
        }
    }

    /// The extensions that match the search, in their order.
    pub fn listed(&self) -> Vec<ExtensionId> {
        let query = self.search.text.trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&query);
        ExtensionId::ALL
            .iter()
            .copied()
            .filter(|id| {
                let s = id.spec();
                query.is_empty() || has(s.name) || has(s.summary) || has(s.description)
            })
            .collect()
    }

    /// The one in the detail: the selected one while the search lists it,
    /// else the first.
    pub fn shown(&self) -> Option<ExtensionId> {
        let listed = self.listed();
        if listed.contains(&self.selected) {
            return Some(self.selected);
        }
        listed.first().copied()
    }

    pub fn select(&mut self, id: ExtensionId) {
        if self.selected != id {
            self.selected = id;
            self.detail_scroll = 0.0;
        }
        self.reveal = true;
    }

    /// The extension `delta` places away in the list; the ends stop it.
    pub fn step(&mut self, delta: isize) {
        let listed = self.listed();
        let Some(at) = self.shown() else {
            return;
        };
        let at = listed.iter().position(|&id| id == at).unwrap_or(0);
        let next = at.saturating_add_signed(delta).min(listed.len() - 1);
        self.select(listed[next]);
    }

    /// `Tab`: the next control, around the ends.
    pub fn step_focus(&mut self, delta: isize, states: States, tools: &Tools) {
        let mut stops = vec![Focus::Search];
        if let Some(id) = self.shown() {
            stops.push(Focus::Switch);
            if states.of(id) == ExtensionState::TurningOff && !states.stopping.contains(id) {
                stops.push(Focus::OffNow);
            }
            if states.on.contains(id) && settings_page(id).is_some() {
                stops.push(Focus::Settings);
            }
            if states.on.contains(id) && tools_of(id).next().is_some() {
                stops.push(Focus::Refresh);
                let tools = tools_of(id).filter(|(at, _)| tools.button(*at).is_some());
                stops.extend(tools.map(|(at, _)| Focus::Tool(at as u8)));
            }
        }
        let at = stops.iter().position(|&f| f == self.focus).unwrap_or(0);
        let next = (at as isize + delta).rem_euclid(stops.len() as isize);
        self.focus = stops[next as usize];
        self.focus_visible = true;
        // Its button goes on screen.
        if let Some((_, button)) = self.stops.iter().find(|(at, _)| *at == self.focus) {
            let view = self.detail_rect;
            let below = (button.bottom() + button.h - view.bottom()).max(0.0);
            let above = (view.y + button.h - button.y).max(0.0);
            let scroll = self.detail_scroll + below - above;
            self.detail_scroll = scroll.clamp(0.0, self.detail_max_scroll);
        } else {
            self.detail_scroll = 0.0;
        }
    }

    /// The search changed: what it lists starts from its top.
    pub fn search_changed(&mut self) {
        self.list_scroll = 0.0;
        self.detail_scroll = 0.0;
    }

    /// `Esc` with text in the search clears it; without, the view closes
    /// (`false`).
    pub fn clear_search(&mut self) -> bool {
        if self.search.text.is_empty() {
            return false;
        }
        self.search = LineEdit::default();
        self.focus = Focus::Search;
        self.search_changed();
        true
    }

    /// The wheel over `x`, `y`; returns whether something moved.
    pub fn wheel(&mut self, x: f32, y: f32, delta: f32) -> bool {
        let (scroll, max) = if self.list_rect.contains(x, y) {
            (&mut self.list_scroll, self.list_max_scroll)
        } else {
            (&mut self.detail_scroll, self.detail_max_scroll)
        };
        let next = (*scroll + delta).clamp(0.0, max);
        let moved = (next - *scroll).abs() >= 0.5;
        *scroll = next;
        moved
    }
}

/// Draws the view in `area` (the terminal's place between the side panels).
#[allow(clippy::too_many_arguments)]
pub fn render(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &mut ExtensionsPanelState,
    states: States,
    usage: Option<&Usage>,
    tools: &Tools,
    area: Rect,
) {
    if area.w <= 0.0 || area.h <= 0.0 {
        state.rect = Rect::default();
        return;
    }
    p.out.finish_layer();
    let background = rgba(p.theme.background, 1.0);
    p.rect(area, background, None, 0.0, area);
    let area = p.view_frame(area);
    state.rect = area;
    hits.push(HitRegion {
        id: WidgetId::ExtensionsPanel,
        rect: area,
        cursor: CursorIcon::Default,
        tooltip: None,
        enabled: true,
    });
    let column_w = p.s(EXTENSIONS_LIST_W).min(area.w * 0.45);
    let column = Rect::new(area.x, area.y, column_w, area.h);
    render_list(p, ui, hits, state, states, column);
    let line = p.hairline();
    let border = rgba(p.tokens().border, 1.0);
    let edge = Rect::new(column.right() - line, column.y, line, column.h);
    p.rect(edge, border, None, 0.0, area);
    let detail = Rect::new(column.right(), area.y, (area.w - column_w).max(0.0), area.h);
    render_detail(p, ui, hits, state, states, usage, tools, detail);

    let size = p.s(metric_control_h());
    let close = Rect::new(
        area.right() - p.s(SPACE[4]) - size,
        area.y + p.s(SPACE[4]),
        size,
        size,
    );
    widgets::bar_button(
        p,
        ui,
        hits,
        close,
        Icon::Close,
        p.s(ICON_MD),
        WidgetId::ExtensionsClose,
        true,
        Some("Close (Esc)".to_owned()),
        area,
    );
    p.out.finish_layer();
}

fn render_list(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &mut ExtensionsPanelState,
    states: States,
    column: Rect,
) {
    let muted = rgba(p.tokens().text_muted, 1.0);
    let pad = p.s(SPACE[5]);
    let inset = p.s(SPACE[3]);
    let heading = p.styled("Extensions", TITLE, None);
    let fg = p.fg(1.0);
    p.emit(&heading, column.x + pad, column.y + pad, fg, column);

    let search = Rect::new(
        column.x + inset,
        column.y + pad + heading.height + p.s(SPACE[4]),
        (column.w - inset * 2.0).max(0.0),
        p.s(metric_input_h()),
    );
    let focused = state.focus == Focus::Search;
    widgets::text_field(
        p,
        hits,
        search,
        &state.search.text,
        focused.then(|| state.search.view()),
        "Search extensions",
        false,
        WidgetId::ExtensionsSearch,
        column,
    );
    if focused && state.focus_visible {
        let radius = p.s(radius_md());
        widgets::focus_ring(p, search, radius, column);
    }

    let hint = p.styled("Esc to close", CAPTION, None);
    let hint_y = column.bottom() - pad - hint.height;
    p.emit(&hint, column.x + pad, hint_y, muted, column);

    let top = search.bottom() + p.s(SPACE[4]);
    let list = Rect::new(
        column.x,
        top,
        column.w,
        (hint_y - p.s(SPACE[4]) - top).max(0.0),
    );
    state.list_rect = list;
    let listed = state.listed();
    if listed.is_empty() {
        state.list_max_scroll = 0.0;
        let text = format!(
            "No extensions match \u{201c}{}\u{201d}",
            state.search.text.trim()
        );
        let mut y = list.y;
        for shaped in widgets::wrapped(p, &text, BODY, (column.w - pad * 2.0).max(0.0)) {
            p.emit(&shaped, column.x + pad, y, muted, list);
            y += shaped.height;
        }
        return;
    }
    let row_h = p.s(EXTENSIONS_ROW_H);
    let step = row_h + p.s(SPACE[1]);
    state.list_max_scroll = (listed.len() as f32 * step - list.h).max(0.0);
    let shown = state.shown();
    if std::mem::take(&mut state.reveal)
        && let Some(at) = listed.iter().position(|&id| Some(id) == shown)
    {
        let y = at as f32 * step;
        state.list_scroll = state.list_scroll.clamp((y + row_h - list.h).max(0.0), y);
    }
    state.list_scroll = state.list_scroll.clamp(0.0, state.list_max_scroll);
    let mut y = list.y - state.list_scroll;
    for id in listed {
        let row = Rect::new(
            column.x + inset,
            y,
            (column.w - inset * 2.0).max(0.0),
            row_h,
        );
        y += step;
        if row.bottom() <= list.y || row.y >= list.bottom() {
            continue;
        }
        render_row(p, ui, hits, id.spec(), states, shown == Some(id), row, list);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_row(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    spec: &ExtensionSpec,
    states: States,
    selected: bool,
    row: Rect,
    clip: Rect,
) {
    let muted = rgba(p.tokens().text_muted, 1.0);
    let id = WidgetId::ExtensionRow(spec.id);
    widgets::list_row(p, ui, hits, row, selected, Some(id), clip);
    let state = states.of(spec.id);
    let pad = p.s(SPACE[3]);
    let icon_px = p.s(ICON_MD);
    let icon = Rect::new(row.x + pad, row.y, icon_px, row.h);
    let color = if state == ExtensionState::Off {
        muted
    } else {
        rgba(p.tokens().accent, 1.0)
    };
    p.icon(spec.icon, icon, icon_px, color, clip);
    let switch_w = p.s(SWITCH_W);
    let x = icon.right() + pad;
    let text_w = (row.right() - pad * 2.0 - switch_w - x).max(0.0);
    let name = p.styled(spec.name, BODY_MEDIUM, Some(text_w));
    let mut summary = widgets::wrapped(p, spec.summary, CAPTION, text_w);
    summary.truncate(2);
    let gap = p.s(SPACE[1]);
    let height = name.height + gap + summary.iter().map(|l| l.height).sum::<f32>();
    let mut y = row.y + ((row.h - height) * 0.5).floor();
    let fg = p.fg(1.0);
    p.emit(&name, x, y, fg, clip);
    y += name.height + gap;
    for line in summary {
        p.emit(&line, x, y, muted, clip);
        y += line.height;
    }
    let slot = Rect::new(row.right() - pad - switch_w, row.y, switch_w, row.h);
    let on = state == ExtensionState::On;
    let id = WidgetId::ExtensionSwitch(spec.id);
    render_switch(p, ui, hits, spec.id, states, slot, on, id, clip);
}

/// The switch of `ext`, that does nothing while its tools change.
#[allow(clippy::too_many_arguments)]
fn render_switch(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    ext: ExtensionId,
    states: States,
    slot: Rect,
    on: bool,
    id: WidgetId,
    clip: Rect,
) {
    if states.installing.with(states.stopping).contains(ext) {
        widgets::switch(p, ui, &mut Vec::new(), slot, on, id, clip);
        let veil = rgba(p.theme.background, 0.55);
        p.rect(slot, veil, None, 0.0, clip);
    } else {
        widgets::switch(p, ui, hits, slot, on, id, clip);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_detail(
    p: &mut Painter,
    ui: &UiState,
    hits: &mut Vec<HitRegion>,
    state: &mut ExtensionsPanelState,
    states: States,
    usage: Option<&Usage>,
    tools: &Tools,
    area: Rect,
) {
    state.detail_rect = area;
    let Some(spec) = state.shown().map(ExtensionId::spec) else {
        state.detail_max_scroll = 0.0;
        let hint = "Try another word: its name or what it does.";
        widgets::empty_state(p, area, Icon::Search, "Nothing to show", hint);
        return;
    };
    let t = *p.tokens();
    let muted = rgba(t.text_muted, 1.0);
    let fg = p.fg(1.0);
    let pad = p.s(SPACE[7]);
    let w = (area.w - pad * 2.0)
        .min(p.s(EXTENSIONS_DETAIL_MAX_W))
        .max(0.0);
    let x = area.x + pad;
    let top = area.y + pad - state.detail_scroll;
    let mut y = top;

    let name = p.styled(spec.name, HEADING, Some((w - p.s(SPACE[7])).max(0.0)));
    p.emit(&name, x, y, fg, area);
    y += name.height + p.s(SPACE[4]);

    // The switch and what it says now.
    let now = states.of(spec.id);
    let (label, tone) = match now {
        _ if states.installing.contains(spec.id) => ("Installing\u{2026}", Tone::Neutral),
        ExtensionState::On => ("On", Tone::Success),
        ExtensionState::Off => ("Off", Tone::Neutral),
        ExtensionState::TurningOff => ("Turning off", Tone::Warning),
    };
    let switch = Rect::new(x, y, p.s(SWITCH_W), p.s(metric_control_h()));
    let on = now == ExtensionState::On;
    let id = WidgetId::ExtensionDetailSwitch;
    render_switch(p, ui, hits, spec.id, states, switch, on, id, area);
    if state.focus == Focus::Switch && state.focus_visible {
        // Apart from the track: both have the accent's color.
        let gap = p.s(SPACE[1]);
        let h = p.s(SWITCH_H) + gap * 2.0;
        let track = Rect::new(
            switch.x - gap,
            switch.y + ((switch.h - h) * 0.5).floor(),
            switch.w + gap * 2.0,
            h,
        );
        widgets::focus_ring(p, track, h * 0.5, area);
    }
    let text = p.styled(label, BODY_MEDIUM, None);
    let color = match tone {
        Tone::Success => rgba(t.success, 1.0),
        Tone::Warning => rgba(t.warning, 1.0),
        _ => muted,
    };
    let label_x = switch.right() + p.s(SPACE[4]);
    p.emit_centered_y(&text, label_x, switch.y, switch.h, color, area);
    let mut button_x = label_x + text.width + p.s(SPACE[5]);
    let buttons = [
        (
            now == ExtensionState::TurningOff && !states.stopping.contains(spec.id),
            "Turn off now",
            Icon::Power,
            WidgetId::ExtensionOffNow,
            Focus::OffNow,
        ),
        (
            now != ExtensionState::Off && settings_page(spec.id).is_some(),
            "Open settings",
            Icon::Settings,
            WidgetId::ExtensionSettings,
            Focus::Settings,
        ),
    ];
    for (shown, label, icon, id, focus) in buttons {
        if !shown {
            continue;
        }
        let kind = ButtonKind::Secondary;
        let y = switch.y;
        let button = widgets::button(p, ui, hits, button_x, y, label, Some(icon), kind, id, area);
        if state.focus == focus && state.focus_visible {
            let radius = p.s(radius_md());
            widgets::focus_ring(p, button, radius, area);
        }
        button_x = button.right() + p.s(SPACE[3]);
    }
    y += switch.h + p.s(SPACE[6]);

    y = paragraph(p, spec.description, fg, x, y, w, area);
    y = section(p, "What it adds", x, y, w, area);
    for line in spec.adds {
        y = bullet(p, line, x, y, w, area);
    }
    if !spec.works_with.is_empty() {
        y = section(p, "Works with", x, y, w, area);
        for (other, how) in spec.works_with {
            // One that this build leaves out cannot be turned on.
            if ExtensionId::ALL.contains(other) {
                let line = format!("{}: {how}", other.spec().name);
                y = bullet(p, &line, x, y, w, area);
            }
        }
    }
    y = section(p, "Right now", x, y, w, area);
    let (text, lines) = right_now(now, usage, spec.id);
    if let Some(text) = text {
        y = paragraph(p, text, muted, x, y, w, area);
    }
    for line in lines {
        y = bullet(p, &line, x, y, w, area);
    }
    state.stops.clear();
    let focus = state.focus_visible.then_some(state.focus);
    let stops = &mut state.stops;
    let on = now != ExtensionState::Off;
    y = tools::render(p, ui, hits, spec.id, tools, on, focus, stops, x, y, w, area);
    let height = y - top + pad * 2.0;
    state.detail_max_scroll = (height - area.h).max(0.0);
    state.detail_scroll = state.detail_scroll.min(state.detail_max_scroll);
}

/// What `id` uses: a sentence, or one line for each thing.
fn right_now(
    state: ExtensionState,
    usage: Option<&Usage>,
    id: ExtensionId,
) -> (Option<&'static str>, Vec<String>) {
    if state == ExtensionState::Off {
        return (Some("Off: uses nothing"), Vec::new());
    }
    let Some(usage) = usage else {
        return (Some("Measuring\u{2026}"), Vec::new());
    };
    let lines = usage.lines(id);
    (lines.is_empty().then_some("Idle"), lines)
}

/// `text` in lines of `w`; returns where the next thing goes.
fn paragraph(
    p: &mut Painter,
    text: &str,
    color: [f32; 4],
    x: f32,
    mut y: f32,
    w: f32,
    clip: Rect,
) -> f32 {
    for line in widgets::wrapped(p, text, BODY, w) {
        p.emit(&line, x, y, color, clip);
        y += line.height;
    }
    y
}

fn section(p: &mut Painter, title: &str, x: f32, y: f32, w: f32, clip: Rect) -> f32 {
    let y = y + p.s(SPACE[6]);
    let shaped = p.styled(title, TITLE, Some(w));
    let fg = p.fg(1.0);
    p.emit(&shaped, x, y, fg, clip);
    y + shaped.height + p.s(SPACE[3])
}

fn bullet(p: &mut Painter, text: &str, x: f32, y: f32, w: f32, clip: Rect) -> f32 {
    let muted = rgba(p.tokens().text_muted, 1.0);
    let mark = p.styled("\u{2022}", BODY, None);
    p.emit(&mark, x, y, muted, clip);
    let indent = mark.width + p.s(SPACE[3]);
    let fg = p.fg(0.9);
    let bottom = paragraph(p, text, fg, x + indent, y, (w - indent).max(0.0), clip);
    bottom + p.s(SPACE[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn searching(text: &str) -> ExtensionsPanelState {
        let mut state = ExtensionsPanelState::default();
        state.search.insert_str(text);
        state
    }

    #[test]
    fn extensions_view_lists_and_searches() {
        assert_eq!(searching("").listed(), ExtensionId::ALL);
        // Name, summary and description, without case.
        assert_eq!(searching("LINTERS &").listed(), [ExtensionId::Linters]);
        for &id in ExtensionId::ALL {
            let spec = id.spec();
            assert!(searching(spec.summary).listed().contains(&id));
            let words = &spec.description[..12];
            assert!(searching(words).listed().contains(&id), "{words}");
        }
        let none = searching("zzz");
        assert!(none.listed().is_empty());
        assert_eq!(none.shown(), None);
    }

    #[test]
    fn extensions_view_moves_with_the_keyboard() {
        let mut state = ExtensionsPanelState::default();
        assert_eq!(state.focus, Focus::Search);
        state.step(-1);
        assert_eq!(state.shown(), ExtensionId::ALL.first().copied());
        state.step(1);
        assert_eq!(state.shown(), ExtensionId::ALL.get(1).copied());
        state.step(100);
        assert_eq!(state.shown(), ExtensionId::ALL.last().copied());

        // Off: there are no settings to open.
        let mut state = ExtensionsPanelState::default();
        let off = States::default();
        let tools = Tools::default();
        state.step_focus(1, off, &tools);
        assert_eq!(state.focus, Focus::Switch);
        state.step_focus(1, off, &tools);
        assert_eq!(state.focus, Focus::Search);
        let on = States {
            on: ExtensionSet::all(),
            ..States::default()
        };
        state.step_focus(-1, on, &tools);
        assert_eq!(state.focus, Focus::Settings);

        // The tools that can be installed or removed.
        use crate::lsp::extensions::{EXTENSIONS, ExtensionStatus};
        let mut installed = vec![ExtensionStatus::InstalledExternal; EXTENSIONS.len()];
        let biome = EXTENSIONS.iter().position(|t| t.id == "biome").unwrap();
        installed[biome] = ExtensionStatus::NotInstalled;
        let tools = Tools {
            statuses: installed,
            ..Tools::default()
        };
        let mut linters = ExtensionsPanelState::on(ExtensionId::Linters);
        linters.step_focus(-1, on, &tools);
        assert_eq!(linters.focus, Focus::Tool(biome as u8));
        linters.step_focus(-1, on, &tools);
        assert_eq!(linters.focus, Focus::Refresh);

        // The search moves the detail to what it lists, and keeps the
        // selection for when it is cleared.
        state.search.insert_str("linters &");
        assert_eq!(state.shown(), Some(ExtensionId::Linters));
        assert!(state.clear_search());
        assert_eq!(state.shown(), Some(ExtensionId::Api));
        assert!(!state.clear_search(), "Esc closes the view now");
    }

    #[test]
    fn extension_usage_in_the_view() {
        let said = |state, usage| right_now(state, usage, ExtensionId::Sql);
        let idle = Usage::default();
        let off = said(ExtensionState::Off, Some(&idle));
        assert_eq!(off, (Some("Off: uses nothing"), Vec::new()));
        let on = said(ExtensionState::On, None);
        assert_eq!(on.0, Some("Measuring\u{2026}"));
        let on = said(ExtensionState::On, Some(&idle));
        assert_eq!(on, (Some("Idle"), Vec::new()));
    }

    #[test]
    fn extensions_view_shows_the_three_states() {
        let mut states = States::default();
        assert_eq!(states.of(ExtensionId::Ssh), ExtensionState::Off);
        states.on.set(ExtensionId::Ssh, true);
        assert_eq!(states.of(ExtensionId::Ssh), ExtensionState::On);
        states.turning_off.set(ExtensionId::Ssh, true);
        assert_eq!(states.of(ExtensionId::Ssh), ExtensionState::TurningOff);
        // Its settings are on a page that shows while it is on.
        for &id in ExtensionId::ALL {
            let on: ExtensionSet = [id].into_iter().collect();
            if let Some(page) = settings_page(id) {
                assert!(SettingsPage::shown(on).any(|p| p == page));
            }
        }
    }
}
