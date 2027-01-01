//! The Overview's Messages page through whole frames, and what its tests share. `list` tests the conversations and the
//! search, `conversation` the chosen one, `question` the question whether two agents may go on, `turning_on` the
//! switches in the footer and the question that one calls up, and `sheet` the page's tab, its toolbar and the keys.

mod conversation;
mod list;
mod question;
mod sheet;
mod turning_on;

use egui::{Key, Modifiers, ViewportCommand, ViewportId};
use witty_platform::conformance::allocations;
use witty_protocol::{
    AttachTo, KindChangeView, KindView, OverviewTab, OverviewTerminal, OverviewView,
    OverviewWorkspace, TabId, WindowId, WorkspaceId,
};

use super::super::super::empty_window::EmptyWindow;
use super::super::super::test_support::window as screen;
use super::super::super::{Dialog, dialog_frame};
use super::*;
use crate::overview::{GroupBy, frame};
use crate::test_events::{commit, preedit, press, press_with, text as typed};
use crate::test_frame::{isolated, settled_costs};

/// A window with room for the list and a conversation beside it.
const WIDE: (f32, f32) = (1200.0, 800.0);

/// One that has room for one column.
const NARROW: (f32, f32) = (380.0, 700.0);

fn translation() -> PartyView {
    party(3, "Translation", Some(13))
}

/// Three conversations, the newest between `Dashboards` and `Price API`.
fn talks() -> Vec<AgentMessageView> {
    let mut messages = vec![
        message(1, translation(), dashboards(), "Two lines, then the logo."),
        message(
            2,
            price_api(),
            translation(),
            "The popup needs a shorter title.",
        ),
        message(
            3,
            dashboards(),
            price_api(),
            "How much space does the banner need?",
        ),
        message(
            4,
            price_api(),
            dashboards(),
            "40 units, and no button near a link.",
        ),
        message(
            5,
            dashboards(),
            price_api(),
            "Which links close when the offer starts?",
        ),
    ];
    messages[1].state = DeliveryView::Waiting;
    messages
}

fn kind(adapter: &str, name: &str, on: bool) -> KindView {
    KindView {
        adapter: WireText::cut(adapter),
        name: WireName::cut(name),
        on,
        change: None,
    }
}

/// The feed with `kinds`; the pairs always come whole.
fn told(
    reset: bool,
    messages: Vec<AgentMessageView>,
    pairs: Vec<PairView>,
    kinds: &[KindView],
) -> ServerMsg {
    ServerMsg::AgentMessages {
        reset,
        messages: WireVec::cut(messages),
        dropped: WireVec::default(),
        pairs: WireVec::cut(pairs),
        kinds: WireVec::cut(kinds.to_vec()),
    }
}

fn kinds() -> Vec<KindView> {
    vec![
        kind("claude-code", "Claude Code", true),
        kind("codex", "Codex", false),
    ]
}

/// A workspace whose tabs each hold one agent: (terminal, title, how it takes part).
fn workspace(
    app: &ClientApp,
    name: &str,
    agents: &[(u64, &str, MessagesStateView)],
) -> OverviewWorkspace {
    let mut ws = OverviewWorkspace::default();
    ws.name = WireName::cut(name);
    match app.mirror.workspace() {
        Some(own) if name == "shop" => {
            ws.id = own.id;
            ws.window = Some(WindowId::from(1));
        }
        _ => ws.id = WorkspaceId::from(99),
    }
    let tabs = agents.iter().map(|(n, title, state)| {
        let mut agent = AgentView::default();
        agent.name = WireName::cut("Claude Code");
        agent.messages.state = state.clone();
        let mut terminal = OverviewTerminal::default();
        terminal.view.id = term(*n);
        terminal.view.agent = Some(agent);
        terminal.view.title = WireName::cut(*title);
        let mut tab = OverviewTab::default();
        tab.id = TabId::from(100 + n);
        tab.title = WireName::cut(*title);
        tab.terminals = [terminal].into();
        tab
    });
    ws.tabs = WireVec::cut(tabs.collect());
    ws
}

fn all_on(app: &ClientApp) -> OverviewView {
    let on = MessagesStateView::On;
    let agents = [
        (1, "Dashboards", on.clone()),
        (12, "Price API", on.clone()),
        (13, "Translation", on),
    ];
    let mut view = OverviewView::default();
    view.workspaces = [workspace(app, "shop", &agents)].into();
    view
}

/// `app` with the page open on `messages`, and what it sent for that taken.
fn opened(mut app: ClientApp, messages: Vec<AgentMessageView>, pairs: Vec<PairView>) -> ClientApp {
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    app.run(Command::AgentMessages);
    let view = all_on(&app);
    app.overview_view(view);
    look(&mut app, WIDE);
    app.deliver(told(true, messages, pairs, &kinds()));
    look(&mut app, WIDE);
    app.take_sent();
    app
}

fn open(messages: Vec<AgentMessageView>, pairs: Vec<PairView>) -> ClientApp {
    opened(window(0, 1, MessagesStateView::On), messages, pairs)
}

fn events(app: &mut ClientApp, size: (f32, f32), events: Vec<Event>) -> FullOutput {
    let shown = FrameIn::new(events)
        .screen(screen(size.0, size.1))
        .after(0.1);
    app.frame(shown)
}

/// A few frames without input in a window of `size`, the last one's output.
fn look(app: &mut ClientApp, size: (f32, f32)) -> FullOutput {
    for _ in 0..4 {
        events(app, size, Vec::new());
    }
    events(app, size, Vec::new())
}

fn sheet(app: &ClientApp, size: (f32, f32)) -> frame::OverlayRects {
    frame::layout(
        screen(size.0, size.1),
        app.mirror.area(),
        app.has_workspace(),
    )
}

/// The texts on the sheet that show, under its toolbar.
fn texts(app: &mut ClientApp, size: (f32, f32)) -> Vec<String> {
    let out = look(app, size);
    let r = sheet(app, size);
    let under = r.sheet.with_min_y(r.toolbar.bottom());
    out.shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Text(t) => {
                let at = s
                    .clip_rect
                    .intersect(under)
                    .intersect(t.visual_bounding_rect());
                at.is_positive().then(|| t.galley.text().to_owned())
            }
            _ => None,
        })
        .collect()
}

fn has(app: &mut ClientApp, size: (f32, f32), wanted: &str) -> bool {
    texts(app, size).iter().any(|t| t == wanted)
}

/// Where `label` is on the sheet, the leftmost of several.
fn place(app: &mut ClientApp, size: (f32, f32), label: &str) -> Rect {
    let out = look(app, size);
    let on = sheet(app, size).sheet;
    let mut at: Vec<Rect> = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) if t.galley.text() == label && on.contains(t.pos) => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
        .collect();
    at.sort_by(|a, b| a.left().total_cmp(&b.left()));
    *at.first()
        .unwrap_or_else(|| panic!("{label:?} is drawn on the sheet"))
}

fn click_on(app: &mut ClientApp, size: (f32, f32), label: &str) -> FullOutput {
    let at = place(app, size, label).center();
    events(app, size, vec![Event::PointerMoved(at), primary(at, true)]);
    events(app, size, vec![primary(at, false)])
}

/// The conversations listed, from the top, by their names.
fn listed(app: &mut ClientApp, size: (f32, f32)) -> Vec<String> {
    let out = look(app, size);
    let r = sheet(app, size);
    let mut rows: Vec<(f32, String)> = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t)
                if t.galley.text().contains(" ↔ ") && t.pos.x < r.sheet.left() + 60.0 =>
            {
                Some((t.pos.y, t.galley.text().to_owned()))
            }
            _ => None,
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|r| r.1).collect()
}

fn changes(app: &ClientApp) -> Vec<ClientMsg> {
    let is_change = |m: &ClientMsg| {
        matches!(
            m,
            ClientMsg::SetPairStopped { .. }
                | ClientMsg::DiscardMessage { .. }
                | ClientMsg::SetAgentMessages { .. }
                | ClientMsg::Reveal { .. }
                | ClientMsg::SwitchWorkspace { .. }
        )
    };
    app.take_sent().into_iter().filter(is_change).collect()
}

fn is_open(app: &ClientApp) -> bool {
    matches!(app.dialog.as_ref(), Some(Dialog::Messages(_)))
}

const FIRST: &str = "Dashboards ↔ Price API";

const SECOND: &str = "Price API ↔ Translation";

const THIRD: &str = "Dashboards ↔ Translation";

/// The names over the conversation beside the list.
fn heading(app: &mut ClientApp) -> String {
    let out = look(app, WIDE);
    let beside_the_list = sheet(app, WIDE).sheet.left() + 300.0;
    let names = shapes(&out).into_iter().find_map(|s| match s {
        Shape::Text(t) if t.pos.x > beside_the_list && t.galley.text().contains(" ↔ ") => {
            Some(t.galley.text().to_owned())
        }
        _ => None,
    });
    names.expect("a conversation is shown")
}

/// The view `all_on` gives, with the terminal of `Price API` as the scratch terminal, whose agent takes part as `state`.
fn with_scratch(app: &ClientApp, state: MessagesStateView) -> OverviewView {
    let agents = [
        (1, "Dashboards", MessagesStateView::On),
        (12, "Price API", state),
    ];
    let mut ws = workspace(app, "shop", &agents);
    let mut tabs = std::mem::take(&mut ws.tabs).into_vec();
    let mut scratch = tabs.pop().expect("its tab");
    ws.scratch_terminal = std::mem::take(&mut scratch.terminals).into_vec().pop();
    ws.tabs = WireVec::cut(tabs);
    let mut view = OverviewView::default();
    view.workspaces = [ws].into();
    view
}

/// Two columns with little room for the conversation.
const LEAST_WIDE: (f32, f32) = (720.0, 700.0);
