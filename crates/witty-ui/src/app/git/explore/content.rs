//! Source lines and blame navigation. Back can restore a selected line without retaining
//! file contents, old path handles or an entire blame reply.

use std::collections::VecDeque;

use egui::{
    Align, Button, FontId, Id, Label, Layout, RichText, ScrollArea, Sense, TextEdit, Ui, vec2,
};
use witty_core::git::{
    MAX_PATCH,
    explore::{MAX_BLOB, SYMLINK},
};
use witty_protocol::review::explore::{Content, Format, Line, Request};

use super::origin::{describe, mapping, provenance};
use super::{ChromeColors, Intent, kind, line_text, row, short, title};
use crate::hover::Hover as _;

#[derive(Clone)]
struct Cursor {
    selected: u32,
    input: String,
    reveal: bool,
}

type Cursors = VecDeque<(Id, Cursor)>;

impl Cursor {
    fn take(ui: &Ui, id: Id, file: &Content) -> Self {
        ui.data_mut(|data| {
            let states = data.get_temp_mut_or_default::<Cursors>(Id::unique("git-source-lines"));
            if let Some(i) = states.iter().position(|(key, _)| *key == id)
                && let Some((_, cursor)) = states.remove(i)
            {
                return cursor;
            }
            let selected = file.line.clamp(file.first, file.total.max(file.first));
            Self {
                selected,
                input: selected.to_string(),
                reveal: true,
            }
        })
    }

    fn save(self, ui: &Ui, id: Id) {
        ui.data_mut(|data| {
            let states = data.get_temp_mut_or_default::<Cursors>(Id::unique("git-source-lines"));
            if states.len() == 16 {
                states.pop_front();
            }
            states.push_back((id, self));
        });
    }

    fn select(&mut self, line: u32) {
        self.selected = line;
        self.input = line.to_string();
    }
}

pub(super) fn draw(ui: &mut Ui, file: &Content, c: &ChromeColors, bare: bool) -> Option<Intent> {
    let id = ui.scope_id().with((
        "source",
        &file.at,
        &file.path.label,
        file.blame,
        file.line,
        file.expanded,
        file.anchor,
    ));
    let mut cursor = Cursor::take(ui, id, file);
    let mut action = toolbar(ui, file, c, bare, cursor.selected);
    let empty = match file.format {
        Format::Image => Some("Image preview unavailable"),
        Format::Binary => Some("Binary file"),
        Format::Text if file.lines.is_empty() => Some("Empty file"),
        Format::Text => None,
    };
    if let Some(reason) = empty {
        ui.label(reason);
        return action;
    }
    if file.incomplete {
        notice(ui, file, c, &cursor, &mut action);
    }
    ui.horizontal_wrapped(|ui| {
        if cursor.selected == file.line.min(file.total) {
            mapping(ui, file.anchor, c);
        }
        if let Some(a) = jump(ui, file, &mut cursor) {
            action = Some(a);
        }
        let selected = cursor.selected.saturating_sub(file.first) as usize;
        if let Some(origin) = file
            .lines
            .get(selected)
            .and_then(|line| line.origin.as_deref())
            && let Some(a) = provenance(ui, file, origin)
        {
            action = Some(a);
        }
    });
    lines(ui, id, file, &mut cursor, c);
    cursor.save(ui, id);
    action
}

fn toolbar(ui: &mut Ui, file: &Content, c: &ChromeColors, bare: bool, line: u32) -> Option<Intent> {
    let mut action = None;
    ui.horizontal(|ui| {
        title(ui, &file.at, &file.path.label, c);
    });
    ui.horizontal_wrapped(|ui| {
        if file.format == Format::Text
            && file.size <= MAX_BLOB as u64
            && ui.selectable_label(file.blame, "Blame").clicked()
        {
            action = Some(open(file, line, !file.blame, file.expanded));
        }
        if ui.button("File history").clicked() {
            action = Some(Intent::Trace {
                at: file.at.clone(),
                path: file.path.clone(),
                follow: true,
            });
        }
        if !bare
            && file.mode != SYMLINK
            && ui
                .button("Edit working file")
                .hover_text("Open the checked-out file at the selected line")
                .clicked()
        {
            action = Some(Intent::Editor {
                path: file.path.key,
                line: (!file.lines.is_empty()).then_some(line),
            });
        }
        ui.colored_label(
            c.dim,
            format!("{}  ·  {} bytes", kind(file.mode), file.size),
        );
    });
    action
}

fn notice(
    ui: &mut Ui,
    file: &Content,
    c: &ChromeColors,
    cursor: &Cursor,
    action: &mut Option<Intent>,
) {
    ui.horizontal_wrapped(|ui| {
        let text = if file.blame && file.size > MAX_BLOB as u64 {
            "Partial file. Blame is limited to 2 MiB."
        } else {
            "Limited preview. Some text or attribution was cut."
        };
        ui.colored_label(c.warn_text, text);
        if !file.expanded && file.size > MAX_PATCH as u64 && ui.button("Show more").clicked() {
            let line = if cursor.selected == file.total {
                file.line.max(cursor.selected)
            } else {
                cursor.selected
            };
            *action = Some(open(file, line, file.blame, true));
        }
    });
}

fn open(file: &Content, line: u32, blame: bool, expanded: bool) -> Intent {
    Intent::Explore(Request::Content {
        at: file.at.clone(),
        path: file.path.key,
        line,
        blame,
        expanded,
    })
}

fn jump(ui: &mut Ui, file: &Content, cursor: &mut Cursor) -> Option<Intent> {
    let label = ui.label("Line");
    let field = ui
        .add(
            TextEdit::singleline(&mut cursor.input)
                .char_limit(10)
                .desired_width(62.0),
        )
        .labelled_by(label.id);
    let go = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let target = cursor
        .input
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|n| (1..=file.total).contains(n));
    let last = file
        .first
        .saturating_add(u32::try_from(file.lines.len()).unwrap_or_default())
        .saturating_sub(1);
    let mut to = None;
    if (ui
        .add_enabled(target.is_some(), Button::new("Go"))
        .clicked()
        || go)
        && let Some(n) = target
    {
        if (file.first..=last).contains(&n) {
            cursor.select(n);
            cursor.reveal = true;
        } else {
            to = Some(n);
        }
    }
    if file.first > 1 || file.total > last {
        if ui
            .add_enabled(file.first > 1, Button::new("Previous"))
            .clicked()
        {
            to = Some(file.first.saturating_sub(1));
        }
        if ui
            .add_enabled(file.total > last, Button::new("Next"))
            .clicked()
        {
            to = Some(last.saturating_add(1));
        }
        ui.label(format!("{}–{last} of {}", file.first, file.total));
    } else {
        ui.label(format!("of {}", file.total));
    }
    to.map(|line| open(file, line, file.blame, file.expanded))
}

fn lines(ui: &mut Ui, id: Id, file: &Content, cursor: &mut Cursor, c: &ChromeColors) {
    let height = ui.text_style_height(&egui::TextStyle::Monospace).max(21.0);
    let wide = ui.available_width() >= 480.0;
    let mut scroll = ScrollArea::both().id_salt(id).auto_shrink(false);
    if std::mem::take(&mut cursor.reveal) {
        let index = u16::try_from(cursor.selected.saturating_sub(file.first)).unwrap_or_default();
        let center = (f32::from(index) + 0.5) * height;
        scroll = scroll.vertical_scroll_offset((center - ui.available_height() * 0.5).max(0.0));
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    scroll.show_rows(ui, height, file.lines.len(), |ui, visible| {
        for i in visible {
            let n = file
                .first
                .saturating_add(u32::try_from(i).unwrap_or_default());
            let line = &file.lines[i];
            let width = if !file.blame {
                55.0
            } else if wide {
                230.0
            } else {
                132.0
            };
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), height),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let selected = n == cursor.selected;
                    if gutter(ui, line, n, selected, vec2(width, height), c) {
                        cursor.select(n);
                    }
                    if ui
                        .add(
                            Label::new(
                                RichText::new(line.text.as_str())
                                    .monospace()
                                    .color(if selected { c.strong } else { c.text }),
                            )
                            .extend()
                            .selectable(true),
                        )
                        .clicked()
                    {
                        cursor.select(n);
                    }
                },
            );
        }
    });
}

fn gutter(
    ui: &mut Ui,
    line: &Line,
    n: u32,
    selected: bool,
    size: egui::Vec2,
    c: &ChromeColors,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    row::background(ui, &response, selected, c);
    let paint = |s: &str, x, end, color| {
        line_text::paint(
            ui.painter(),
            s,
            rect.left() + x,
            rect.left() + end,
            rect.center().y,
            (&FontId::monospace(12.0), color),
        );
    };
    paint(
        &n.to_string(),
        6.0,
        54.0,
        if selected { c.strong } else { c.dim },
    );
    if let Some(origin) = &line.origin {
        paint(short(&origin.at), 58.0, 132.0, c.link_text);
        if size.x > 132.0 {
            paint(&origin.author, 132.0, size.x - 4.0, c.text);
        }
        response.clone().hover_ui(|ui| describe(ui, origin));
    }
    response.widget_info(|| {
        let name = line.origin.as_ref().map_or_else(
            || format!("Line {n}"),
            |o| format!("Line {n}, {}, {}", o.author, o.summary),
        );
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, name)
    });
    response.clicked()
}
