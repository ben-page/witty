//! Tab details are laid out only while the pointer rests on the tab.
//!
//! The text is measured and painted here instead of by egui's layout: a
//! tooltip's area keeps the width it opened with, which squeezed details that
//! arrived later (a new tab's folder and branch) into a narrow column.
use std::sync::Arc;

use super::{MARK_GAP, MARK_W, TabInput, tab_terms};
use crate::chrome::medium;
use crate::home_path::shorten;
use crate::status::{listed_status, marker};
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Galley, Rect, Sense, Stroke, TextStyle, Ui, pos2, vec2};
use witty_protocol::{
    BranchView, GitOperationView, GitSnapshot, StatusView, TabContentView, TerminalView,
};

/// Room between a line's text and the status at its right end.
const STATUS_GAP: f32 = 24.0;
/// Room above and below the rule under the heading.
const RULE_GAP: f32 = 6.0;
/// Room above each pane after the first.
const PANE_GAP: f32 = 10.0;
/// Width of the field names of a Git tab's details.
const FIELD_W: f32 = 86.0;

/// A small snapshot for Git tabs whose full working copy and graph have been released.
#[derive(Clone, Debug)]
pub struct GitDetails {
    pub(crate) branch: String,
    pub(crate) slot: usize,
    root: String,
    repo: String,
    head: Option<String>,
    upstream: Option<String>,
    status: String,
    bare: bool,
}

impl From<&GitSnapshot> for GitDetails {
    fn from(data: &GitSnapshot) -> Self {
        let mut status = match (data.bare, data.files.len(), data.incomplete) {
            (true, _, _) => "Bare repository".into(),
            (_, 0, true) => "Incomplete snapshot".into(),
            (_, 0, _) => "Working tree clean".into(),
            (_, 1, false) => "1 changed file".into(),
            (_, n, true) => format!("{n}+ changed files"),
            (_, n, _) => format!("{n} changed files"),
        };
        if let Some(name) = &data.gone {
            use std::fmt::Write as _;
            let _ = write!(status, " · Upstream gone ({name})");
        }
        if let Some(operation) = data.operation {
            status.push_str(match operation {
                GitOperationView::Merge => " · Merge in progress",
                GitOperationView::Rebase => " · Rebase in progress",
                GitOperationView::CherryPick => " · Cherry-pick in progress",
                GitOperationView::Revert => " · Revert in progress",
            });
        }
        Self {
            branch: data.branch.to_string(),
            slot: crate::context::tint_slot(&data.repo),
            root: data.root.to_string(),
            repo: data.repo.to_string(),
            head: data.head.as_deref().map(str::to_owned),
            upstream: data
                .upstream
                .as_ref()
                .map(|(name, ahead, behind)| format!("{name} · {ahead} ahead · {behind} behind")),
            status,
            bare: data.bare,
        }
    }
}

/// One line of the tooltip.
struct Line {
    /// Room above it.
    above: f32,
    /// Its texts, each at its distance from the tooltip's left edge.
    texts: Vec<(f32, Arc<Galley>)>,
    /// The text at the tooltip's right edge.
    right: Option<Arc<Galley>>,
    /// The status drawn at the left edge: a pane's title has one.
    mark: Option<StatusView>,
    /// Whether a rule is drawn in the room above it.
    rule: bool,
}

impl Line {
    fn height(&self) -> f32 {
        let texts = self.texts.iter().map(|(_, g)| g.size().y);
        let right = self.right.iter().map(|g| g.size().y);
        self.above + texts.chain(right).fold(0.0, f32::max)
    }

    fn width(&self) -> f32 {
        let texts = self.texts.iter().map(|(x, g)| x + g.size().x);
        let right = self.right.as_ref().map_or(0.0, |g| STATUS_GAP + g.size().x);
        texts.fold(0.0, f32::max) + right
    }
}

/// The lines so far and what they are laid out with.
struct Sheet<'u> {
    ui: &'u Ui,
    /// The widest a line may be.
    width: f32,
    font: FontId,
    lines: Vec<Line>,
}

impl<'u> Sheet<'u> {
    fn new(ui: &'u Ui) -> Self {
        let screen = ui.ctx().content_rect().width();
        let margin = egui::Frame::popup(ui.style()).total_margin().sum().x;
        Self {
            ui,
            width: (ui.spacing().tooltip_width.min(screen) - margin).max(1.0),
            font: TextStyle::Body.resolve(ui.style()),
            lines: Vec::new(),
        }
    }

    /// `parts` as one text wrapped at `width`.
    fn text(&self, parts: &[(&str, FontId, Color32)], width: f32) -> Arc<Galley> {
        let mut job = LayoutJob::default();
        job.wrap.max_width = width.max(1.0);
        for (text, font, color) in parts {
            job.append(text, 0.0, TextFormat::simple(font.clone(), *color));
        }
        self.ui.painter().layout_job(job)
    }

    /// Adds `text` in `color`, `indent` from the left edge.
    fn line(&mut self, indent: f32, text: &str, color: Color32) {
        let galley = self.text(&[(text, self.font.clone(), color)], self.width - indent);
        self.push(vec![(indent, galley)], None);
    }

    /// Adds a title, `note` after it, and `status` at the right edge.
    fn title(&mut self, indent: f32, title: &str, note: &str, status: Option<&str>) {
        let visuals = self.ui.visuals();
        let (strong, weak) = (visuals.strong_text_color(), visuals.weak_text_color());
        let right =
            status.map(|s| self.text(&[(s, self.font.clone(), visuals.text_color())], self.width));
        let taken = right.as_ref().map_or(0.0, |g| STATUS_GAP + g.size().x);
        let parts = [
            (title, medium(self.font.size), strong),
            (note, self.font.clone(), weak),
        ];
        // An empty part would still add a section, so it is left out.
        let parts = &parts[..if note.is_empty() { 1 } else { 2 }];
        let galley = self.text(parts, self.width - indent - taken);
        self.push(vec![(indent, galley)], right);
    }

    /// Adds a named detail of a Git tab; nothing when it has no `value`.
    fn field(&mut self, name: &str, value: &str) {
        if value.is_empty() {
            return;
        }
        let visuals = self.ui.visuals();
        let font = || self.font.clone();
        let name = self.text(&[(name, font(), visuals.weak_text_color())], FIELD_W);
        let value = self.text(
            &[(value, font(), visuals.text_color())],
            self.width - FIELD_W,
        );
        self.push(vec![(0.0, name), (FIELD_W, value)], None);
    }

    fn push(&mut self, texts: Vec<(f32, Arc<Galley>)>, right: Option<Arc<Galley>>) {
        self.lines.push(Line {
            above: if self.lines.is_empty() { 0.0 } else { 2.0 },
            texts,
            right,
            mark: None,
            rule: false,
        });
    }

    /// Draws a rule above line `i`, if there is one.
    fn rule_above(&mut self, i: usize) {
        if let Some(line) = self.lines.get_mut(i) {
            line.above = 2.0 * RULE_GAP;
            line.rule = true;
        }
    }

    fn height(&self) -> f32 {
        self.lines.iter().map(Line::height).sum()
    }

    /// The lines and the size they take.
    fn finish(self) -> (Vec<Line>, egui::Vec2) {
        let width = self.lines.iter().map(Line::width).fold(0.0, f32::max);
        let size = vec2(width, self.height()).ceil();
        (self.lines, size)
    }
}

/// Takes the lines' room in `ui` and paints them.
fn paint(ui: &mut Ui, lines: Vec<Line>, size: egui::Vec2) {
    // The area is placed by the size it had: a frame later it fits this one.
    let had = ui.available_size();
    if !ui.is_sizing_pass() && (had - size).abs().max_elem() > 1.0 {
        ui.ctx().request_repaint();
    }
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    let quiet = ui.visuals().widgets.noninteractive.bg_stroke.color;
    let (text, weak) = (ui.visuals().text_color(), ui.visuals().weak_text_color());
    let mut top = rect.top();
    for line in lines {
        if line.rule {
            let y = top + line.above / 2.0;
            painter.hline(rect.x_range(), y, Stroke::new(1.0, quiet));
        }
        let next = top + line.height();
        top += line.above;
        if let Some(status) = line.mark {
            // Beside the title's first row, should it wrap.
            let row = line.texts.first().and_then(|(_, g)| g.rows.first());
            let y = top + row.map_or(0.0, |r| r.height()) / 2.0;
            let slot =
                Rect::from_center_size(pos2(rect.left() + MARK_W / 2.0, y), vec2(MARK_W, MARK_W));
            match marker(status) {
                Some(m) => super::draw_marker(painter, slot, &m),
                None => {
                    painter.circle_stroke(slot.center(), 3.0, Stroke::new(1.2, weak));
                }
            }
        }
        if let Some(right) = line.right {
            painter.galley(pos2(rect.right() - right.size().x, top), right, text);
        }
        for (x, galley) in line.texts {
            painter.galley(pos2(rect.left() + x, top), galley, text);
        }
        top = next;
    }
}

/// Shows the details of `tab`, drawn at `rect`: every pane of a terminal tab,
/// or a Git tab's checkout.
pub(super) fn show(ui: &mut Ui, tab: &TabInput<'_>, rect: Rect) {
    let mut sheet = Sheet::new(ui);
    match &tab.view.content {
        TabContentView::Terminals { focused, .. } => {
            let screen = ui.ctx().content_rect();
            let margin = egui::Frame::popup(ui.style()).total_margin().sum().y;
            // egui puts the tooltip on the side of the tab with room, 4 points away.
            let side = (screen.bottom() - rect.bottom()).max(rect.top() - screen.top());
            terminals(&mut sheet, tab, *focused, side - margin - 8.0);
        }
        TabContentView::Git { folder, .. } => git(&mut sheet, tab, folder.as_deref()),
    }
    let (lines, size) = sheet.finish();
    paint(ui, lines, size);
}

fn heading<'a>(tab: &TabInput<'a>) -> &'a str {
    let title = tab.view.title.as_str();
    if title.is_empty() {
        tab.face.title
    } else {
        title
    }
}

/// The label of `status` in words.
fn words(status: StatusView) -> &'static str {
    marker(status).map_or("Idle", |m| m.label)
}

/// The panes of a terminal tab in reading order, in at most `room` points of
/// height: those that do not fit are counted.
fn terminals(
    sheet: &mut Sheet<'_>,
    tab: &TabInput<'_>,
    focused: witty_protocol::TerminalId,
    room: f32,
) {
    let (text, weak) = {
        let visuals = sheet.ui.visuals();
        (visuals.text_color(), visuals.weak_text_color())
    };
    let title = heading(tab);
    let panes = tab_terms(tab.view).count();
    if panes < 2 {
        sheet.title(0.0, title, "", Some(words(tab.view.status)));
        sheet.line(0.0, tab.workspace, weak);
        let details = sheet.lines.len();
        if let Some(term) = tab_terms(tab.view)
            .next()
            .and_then(|t| tab.terminals.get(&t))
        {
            // Only a renamed tab hides its pane's own title.
            if tab.view.custom_title && !term.title.is_empty() && term.title != tab.view.title {
                sheet.line(0.0, &term.title, text);
            }
            for detail in pane_details(term, tab.home) {
                sheet.line(0.0, &detail, text);
            }
        }
        sheet.rule_above(details);
        return;
    }
    sheet.title(0.0, title, "", None);
    sheet.line(0.0, &format!("{} · {panes} panes", tab.workspace), weak);
    let indent = MARK_W + MARK_GAP;
    for (i, id) in tab_terms(tab.view).enumerate() {
        let start = sheet.lines.len();
        let term = tab.terminals.get(&id);
        let status = term.map_or(StatusView::Idle, listed_status);
        let name = term.map_or("", |t| t.title.as_str());
        sheet.title(
            indent,
            if name.is_empty() { "Terminal" } else { name },
            if id == focused { " · focused" } else { "" },
            Some(words(status)),
        );
        for detail in term.iter().flat_map(|t| pane_details(t, tab.home)) {
            sheet.line(indent, &detail, text);
        }
        sheet.lines[start].mark = Some(status);
        if i == 0 {
            sheet.rule_above(start);
            continue;
        }
        sheet.lines[start].above = PANE_GAP;
        let rest = panes - i - 1;
        // The line that counts the panes left out needs its room too.
        let count = if rest > 0 {
            PANE_GAP + sheet.font.size * 1.5
        } else {
            0.0
        };
        if sheet.height() + count > room {
            sheet.lines.truncate(start);
            let left = rest + 1;
            let noun = if left == 1 { "pane" } else { "panes" };
            sheet.line(indent, &format!("+{left} more {noun}"), weak);
            sheet.lines[start].above = PANE_GAP;
            return;
        }
    }
}

/// What a pane's lines say under its title: its agent and message, its folder,
/// its worktree when that is another folder, its branch and its profile. For a pane on an ssh host or a database, the
/// place stands for its folder, worktree and branch, which are on this machine.
fn pane_details(term: &TerminalView, home: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    let agent = term.agent.as_ref().map(|a| a.name.as_str());
    let message = term.status_msg.as_deref();
    let doing: Vec<&str> = [agent, message]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
    if !doing.is_empty() {
        out.push(doing.join(" · "));
    }
    if let Some(place) = &term.place {
        out.push(format!("Connected to {}", place.heading));
    }
    let context = term.local_context();
    let worktree = context.and_then(|c| c.worktree.as_deref());
    let cwd = term.local_cwd();
    if let Some(folder) = cwd.or(worktree) {
        out.push(shorten(folder, home).into_owned());
    }
    if let Some(root) = worktree.filter(|root| cwd.is_some_and(|cwd| cwd != *root)) {
        out.push(format!("Worktree {}", shorten(root, home)));
    }
    match context.map(|c| &c.branch) {
        Some(BranchView::Named(branch)) => out.push(branch.to_string()),
        Some(BranchView::Detached(id)) => out.push(format!("Detached at {id}")),
        Some(BranchView::Unknown) | None => {}
    }
    if let Some(profile) = term.profile.as_deref() {
        out.push(format!("Profile {profile}"));
    }
    out
}

fn git(sheet: &mut Sheet<'_>, tab: &TabInput<'_>, path: Option<&str>) {
    let weak = sheet.ui.visuals().weak_text_color();
    sheet.title(0.0, heading(tab), "", None);
    sheet.line(0.0, tab.workspace, weak);
    let details = sheet.lines.len();
    if let Some(git) = tab.git.get(&tab.view.id) {
        sheet.field("Last status", &git.status);
        if let Some(dir) = path.filter(|p| *p != git.root) {
            sheet.field("Directory", &shorten(dir, tab.home));
        }
        let root = if git.bare { "Repository" } else { "Worktree" };
        sheet.field(root, &shorten(&git.root, tab.home));
        if !git.bare && git.repo != git.root {
            sheet.field("Git directory", &shorten(&git.repo, tab.home));
        }
        sheet.field("Branch", &git.branch);
        sheet.field("Upstream", git.upstream.as_deref().unwrap_or_default());
        sheet.field("HEAD", git.head.as_deref().unwrap_or_default());
    } else if let Some(ctx) = tab
        .terminals
        .values()
        .filter_map(|term| term.context.as_ref())
        .find(|ctx| Some(ctx.worktree.as_deref().unwrap_or(&ctx.repo)) == path)
    {
        sheet.field("Repository", &ctx.repo_name);
        if let Some(root) = &ctx.worktree {
            sheet.field("Worktree", &shorten(root, tab.home));
        }
        sheet.field("Git directory", &shorten(&ctx.repo, tab.home));
        match &ctx.branch {
            BranchView::Named(branch) => sheet.field("Branch", branch),
            BranchView::Detached(id) => sheet.field("Detached", id),
            BranchView::Unknown => {
                sheet.field(
                    "Branch",
                    tab.face.deco.branch.as_deref().unwrap_or_default(),
                );
            }
        }
    } else if let Some(dir) = path {
        sheet.field("Directory", &shorten(dir, tab.home));
        sheet.field(
            "Branch",
            tab.face.deco.branch.as_deref().unwrap_or_default(),
        );
    } else {
        sheet.field("Status", "Choose a repository");
    }
    sheet.rule_above(details);
}
