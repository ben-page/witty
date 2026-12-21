//! The whole of a name a list shows cut, in a tooltip while the mouse rests
//! on its row: the menus' lists, the palette's rows, the workspace picker's
//! list and the Overview's row menu (which keeps the whole text itself). A row
//! says what it names ([`Uncut`]) only when the cutting function cut its label
//! ([`Short`](crate::elide::Short)); the whole text is looked up only while the
//! tooltip shows.
//!
//! The tooltip answers the mouse alone. These lists are driven by keys too,
//! under a pointer left where it was, so a row's tooltip waits until the
//! pointer moves after the rows appeared, and after the last key press.

use std::borrow::Cow;

use egui::{AsIdSalt, Context, Event, Id, Response, Tooltip, Ui, Vec2};
use witty_protocol::{SessionId, TabId, WorkspaceId};

use crate::command::WindowFacts;
use crate::menus::session_label;

/// What a row whose name was cut names: where its whole text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Uncut {
    /// A tab, by its title.
    Tab(TabId),
    /// A workspace, by its name.
    Workspace(WorkspaceId),
    /// A closed session, by its title and folder.
    Closed(SessionId),
    /// The configured profile at this index, by its name.
    Profile(usize),
}

impl Uncut {
    /// The whole text, in the window as it is now; `None` when what it names
    /// is gone.
    fn text<'a>(self, facts: &WindowFacts<'a>) -> Option<Cow<'a, str>> {
        match self {
            Self::Tab(id) => {
                let tab = facts.tabs.iter().find(|t| t.id == id)?;
                Some(Cow::Borrowed(&tab.title))
            }
            Self::Workspace(id) => {
                let workspace = facts.workspaces.iter().find(|e| e.id == id)?;
                Some(Cow::Borrowed(&workspace.name))
            }
            Self::Closed(id) => {
                let session = facts.closed.iter().find(|s| s.id == id)?;
                Some(Cow::Owned(session_label(session, facts.home)))
            }
            Self::Profile(i) => Some(Cow::Borrowed(&facts.profiles.get(i)?.name)),
        }
    }

    /// [`whole_tooltip`] of the row `row` that names this, its text from
    /// `facts`.
    pub(crate) fn tooltip(self, row: &Response, facts: &WindowFacts<'_>) {
        whole_tooltip(row, self, || self.text(facts));
    }
}

/// Shows `text` as a tooltip of `row`, a row greyed out too, while the mouse
/// rests on it (see the module doc). `names` is what the row names: the
/// tooltip keeps its size by it, not by the row's place in its list. `text`
/// runs only while the tooltip shows; with no text there is none.
pub(crate) fn whole_tooltip<'a>(
    row: &Response,
    names: impl AsIdSalt,
    text: impl FnOnce() -> Option<Cow<'a, str>>,
) {
    if !mouse_moved_since(&row.ctx) {
        return;
    }
    let own = with_own_id(row, names);
    if Tooltip::should_show_tooltip(&own, true)
        && let Some(text) = text()
    {
        Tooltip::for_widget(&own).show(|ui| {
            // The area keeps the width of the text it opened with: a name
            // that changes while it shows would wrap there.
            ui.set_max_width(ui.spacing().tooltip_width);
            ui.label(&*text);
        });
    }
}

/// What [`mouse_moved_since`] keeps between passes.
#[derive(Clone, Copy)]
struct MouseMoved {
    /// The last pass a row that can show its whole name was drawn in.
    pass: u64,
    /// Whether the pointer has moved since those rows appeared and since the
    /// last key press.
    moved: bool,
}

/// Whether the pointer has moved since the rows that call this appeared (a
/// pass without any of them starts them anew) and since the last key press
/// or typed text. A pointer that enters the window, or is reported again
/// where it was, has not moved. It takes this pass's movement itself: egui
/// counts a pointer as moving for a moment after it stopped, which can
/// outlast the key press that came after.
fn mouse_moved_since(ctx: &Context) -> bool {
    let id = Id::unique("witty-uncut-mouse-moved");
    let pass = ctx.cumulative_pass_nr();
    let last = ctx.data(|d| d.get_temp::<MouseMoved>(id));
    if let Some(now) = last.filter(|l| l.pass == pass) {
        return now.moved;
    }
    let (key, movement) = ctx.input(|i| {
        // The raw events: a list takes the keys it uses out of the others
        // before its rows are drawn.
        (i.raw.events.iter().any(is_key), i.pointer.delta())
    });
    let earlier = last.is_some_and(|l| l.pass + 1 == pass);
    let moved = earlier && !key && (movement != Vec2::ZERO || last.is_some_and(|l| l.moved));
    ctx.data_mut(|d| d.insert_temp(id, MouseMoved { pass, moved }));
    moved
}

/// Whether `event` comes of a key pressed: the press, the text typed, or the
/// clipboard command the window toolkit sends in place of its keys.
fn is_key(event: &Event) -> bool {
    matches!(
        event,
        Event::Key { pressed: true, .. }
            | Event::Text(_)
            | Event::Ime(_)
            | Event::Copy
            | Event::Cut
            | Event::Paste(_)
    )
}

/// Shows `content` as a tooltip of `resp` while the pointer rests on it, as
/// `on_hover_ui` does, but under an id of its own `kind` ([`with_own_id`]).
pub(crate) fn own_tooltip(resp: &Response, kind: &str, content: impl FnOnce(&mut Ui)) {
    Tooltip::for_enabled(&with_own_id(resp, kind)).show(content);
}

/// `resp` as the owner of a tooltip of its own `kind`. egui sizes a
/// tooltip's area by its id and keeps the size it had, so a tooltip that
/// shared the id of another kind would keep that one's width; and egui
/// takes the id of the response for the widget that owns the tooltip, so
/// the kind's id goes there, on a copy of the response.
fn with_own_id(resp: &Response, kind: impl AsIdSalt) -> Response {
    let mut own = resp.clone();
    own.id = resp.id.with(kind);
    own
}

#[cfg(test)]
mod tests;
