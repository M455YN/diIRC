//! Several conversations side by side, as in a tiling window manager.
//!
//! One tile has the focus. It shows what `App::active` and `Model::active` say, so everything that works on
//! the open conversation works on it; `arrange` brings the tiles in line with that after every message.

use std::collections::HashSet;
use std::mem;
use std::path::Path;

use iced::widget::operation;
use iced::widget::pane_grid::{Axis, Configuration, Direction, DragEvent, Edge, Node, Pane, Region, ResizeEvent, State, Target};
use iced::{Point, Rectangle, Size, Task};
use serde::{Deserialize, Serialize};

use crate::composer::Composer;
use crate::model::SERVER;
use crate::view::t;
use crate::{servers, App, Message, Panel, INPUT_ID};

const FILE: &str = "tiles.json";
/// The space between tiles, and the least width and height one can be dragged to.
pub const GAP: f32 = 6.0;
pub const LEAST: f32 = 160.0;
/// Smaller tiles are not made by opening a conversation; it takes the place of another one instead.
const ROOM: Size = Size::new(320.0, 240.0);
/// The height of the bar above the chat.
const HEADER: f32 = 48.0;

/// The id of the server and the lowercase name of the conversation.
pub type Place = (String, String);

#[derive(Default)]
pub struct Tile {
    pub place: Place,
    /// While the user reads older messages: the number that the next message had when they left the end.
    pub away: Option<i64>,
}

pub struct Tiles {
    pub grid: State<Tile>,
    pub focused: Pane,
    /// The next opened conversation gets a tile of its own.
    beside: bool,
    /// While a divider is dragged nothing is written.
    resizing: bool,
    saved: Option<Saved>,
    pub lifted: Option<Lifted>,
    /// Shown where nothing was written yet.
    pub blank: Composer,
}

/// A conversation dragged from the list, and where the pointer is.
pub struct Lifted {
    server: usize,
    pub name: String,
    pub at: Point,
}

#[derive(Debug, Clone)]
pub enum Do {
    /// Something done inside of a tile.
    In(Pane, Box<Message>),
    Click(Pane),
    /// Moves the focus.
    Toward(Direction),
    /// Closes a tile, or the one with the focus. The conversation stays on the list.
    Close(Option<Pane>),
    Drag(DragEvent),
    Resize(ResizeEvent),
    /// Opens a conversation of the open server in a new tile.
    Beside(String),
    /// Drags a conversation of the server with this index from the list.
    Lift(usize, String, Point),
    /// Lets it go where the pointer is.
    Drop,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Saved {
    Split { side_by_side: bool, ratio: f32, a: Box<Saved>, b: Box<Saved> },
    Chat { server: String, name: String, focused: bool },
}

impl Saved {
    fn of(node: &Node, tiles: &Tiles) -> Option<Self> {
        Some(match node {
            Node::Split { axis, ratio, a, b, .. } => Self::Split {
                side_by_side: *axis == Axis::Vertical,
                ratio: *ratio,
                a: Box::new(Self::of(a, tiles)?),
                b: Box::new(Self::of(b, tiles)?),
            },
            Node::Pane(pane) => {
                let (server, name) = tiles.grid.get(*pane)?.place.clone();
                Self::Chat { server, name, focused: *pane == tiles.focused }
            }
        })
    }

    /// Without the conversations that are gone.
    fn restore(&self, exists: &impl Fn(&Place) -> bool) -> Option<Configuration<Tile>> {
        match self {
            Self::Split { side_by_side, ratio, a, b } => match (a.restore(exists), b.restore(exists)) {
                (Some(a), Some(b)) => {
                    let axis = if *side_by_side { Axis::Vertical } else { Axis::Horizontal };
                    Some(Configuration::Split { axis, ratio: *ratio, a: Box::new(a), b: Box::new(b) })
                }
                (a, b) => a.or(b),
            },
            Self::Chat { server, name, .. } => {
                let place = (server.clone(), name.clone());
                exists(&place).then_some(Configuration::Pane(Tile { place, away: None }))
            }
        }
    }

    fn focused(&self) -> Option<Place> {
        match self {
            Self::Split { a, b, .. } => a.focused().or_else(|| b.focused()),
            Self::Chat { server, name, focused } => focused.then(|| (server.clone(), name.clone())),
        }
    }
}

impl Default for Tiles {
    fn default() -> Self {
        let (grid, focused) = State::new(Tile::default());
        Self { grid, focused, beside: false, resizing: false, saved: None, lifted: None, blank: Composer::default() }
    }
}

impl Tiles {
    pub fn current(&self) -> &Tile {
        self.grid.get(self.focused).expect("the focused tile exists")
    }

    pub fn current_mut(&mut self) -> &mut Tile {
        self.grid.get_mut(self.focused).expect("the focused tile exists")
    }

    fn find(&self, place: &Place) -> Option<Pane> {
        self.grid.iter().find(|(_, tile)| tile.place == *place).map(|(pane, _)| *pane)
    }
}

impl App {
    /// The conversation that is open, or has the focus among several.
    pub fn open_place(&self) -> Option<Place> {
        self.sessions.get(self.active).map(|session| (session.server.id.clone(), session.model.active.clone()))
    }

    fn has_place(&self, (server, name): &Place) -> bool {
        self.sessions.iter().any(|session| session.server.id == *server && session.model.buffers.contains_key(name))
    }

    /// The tiles as they were when the program was closed.
    pub fn load_tiles(&mut self, dir: &Path) {
        let saved =
            std::fs::read_to_string(dir.join(FILE)).ok().and_then(|json| serde_json::from_str::<Option<Saved>>(&json).ok()).flatten();
        let Some(saved) = saved else { return self.arrange() };
        if let Some(layout) = saved.restore(&|place| self.has_place(place)) {
            let grid = State::with_configuration(layout);
            let focused = saved.focused().and_then(|place| grid.iter().find(|(_, tile)| tile.place == place).map(|(pane, _)| *pane));
            if let Some(focused) = focused.or_else(|| grid.iter().next().map(|(pane, _)| *pane)) {
                (self.tiles.grid, self.tiles.focused) = (grid, focused);
            }
        }
        self.tiles.saved = Some(saved);
        self.focus_tile(self.tiles.focused);
    }

    /// The width right of the lists of servers and conversations.
    pub fn header_width(&self) -> f32 {
        let list = |panel, width| if self.hidden.contains(&panel) { 0.0 } else { width };
        self.size.width - list(Panel::Servers, 72.0) - list(Panel::Channels, 240.0)
    }

    /// The size of everything between the side panels. The list of users is one of them until there are several tiles.
    pub fn chat_size(&self) -> Size {
        let has_users = self.tiles.grid.len() == 1
            && self.sessions.get(self.active).is_some_and(|session| !session.model.buffers[&session.model.active].members.is_empty());
        let users = if has_users && !self.hidden.contains(&Panel::Users) { 240.0 } else { 0.0 };
        Size::new(self.header_width() - users, self.size.height - HEADER)
    }

    /// The tile and its part under a point of the window, and what a conversation dropped there would take.
    /// The parts are those of the pane grid.
    pub fn drop_place(&self, at: Point) -> Option<(Pane, Region, Rectangle)> {
        let panel = |panel, width| if self.hidden.contains(&panel) { 0.0 } else { width };
        let origin = Point::new(panel(Panel::Servers, 72.0) + panel(Panel::Channels, 240.0), HEADER);
        let regions = self.tiles.grid.layout().pane_regions(GAP, LEAST, self.chat_size());
        let (pane, tile) =
            regions.into_iter().map(|(pane, tile)| (pane, tile + (origin - Point::ORIGIN))).find(|(_, tile)| tile.contains(at))?;
        let (x, y) = ((at.x - tile.x) / tile.width, (at.y - tile.y) / tile.height);
        let (width, height) = (tile.width / 2.0, tile.height / 2.0);
        const THIRD: f32 = 1.0 / 3.0;
        let (region, part) = if x < THIRD {
            (Region::Edge(Edge::Left), Rectangle { width, ..tile })
        } else if x > 2.0 * THIRD {
            (Region::Edge(Edge::Right), Rectangle { x: tile.x + width, width, ..tile })
        } else if y < THIRD {
            (Region::Edge(Edge::Top), Rectangle { height, ..tile })
        } else if y > 2.0 * THIRD {
            (Region::Edge(Edge::Bottom), Rectangle { y: tile.y + height, height, ..tile })
        } else {
            (Region::Center, tile)
        };
        Some((pane, region, part))
    }

    /// Puts a conversation from the list into a tile, or beside it. One that is on screen already moves there.
    fn drop_lifted(&mut self) -> Task<Message> {
        let Some(Lifted { server, name, at }) = self.tiles.lifted.take() else { return Task::none() };
        let (Some((target, region, _)), Some(session)) = (self.drop_place(at), self.sessions.get(server)) else { return Task::none() };
        let place = (session.server.id.clone(), name.to_lowercase());
        // It can be gone since the drag began.
        if !self.has_place(&place) {
            return Task::none();
        }
        let shown = self.tiles.find(&place);
        let grid = &mut self.tiles.grid;
        let pane = if let Some(pane) = shown {
            if pane != target {
                grid.drop(pane, Target::Pane(target, region));
            }
            self.focus_tile(pane);
            return operation::focus(INPUT_ID);
        } else if let Region::Edge(edge) = region {
            let axis = if matches!(edge, Edge::Left | Edge::Right) { Axis::Vertical } else { Axis::Horizontal };
            let Some((new, _)) = grid.split(axis, target, Tile { place, away: None }) else { return Task::none() };
            if matches!(edge, Edge::Left | Edge::Top) {
                grid.swap(new, target);
            }
            new
        } else {
            if let Some(tile) = grid.get_mut(target) {
                *tile = Tile { place, away: None };
            }
            target
        };
        self.focus_tile(pane);
        self.show_opened()
    }

    /// How to split the tile with the focus: along its longer side when both halves are big enough.
    fn split_axis(&self, always: bool) -> Option<Axis> {
        let regions = self.tiles.grid.layout().pane_regions(GAP, LEAST, self.chat_size());
        let size = regions.get(&self.tiles.focused)?.size();
        let fits = |axis: &Axis| match axis {
            Axis::Vertical => size.width >= 2.0 * ROOM.width,
            Axis::Horizontal => size.height >= 2.0 * ROOM.height,
        };
        let order = if size.width > size.height { [Axis::Vertical, Axis::Horizontal] } else { [Axis::Horizontal, Axis::Vertical] };
        order.into_iter().find(fits).or(always.then_some(order[0]))
    }

    /// Brings the tiles in line with the open conversation and with those that are left.
    pub fn arrange(&mut self) {
        let beside = mem::take(&mut self.tiles.beside);
        let resizing = mem::take(&mut self.tiles.resizing);
        let Some(open) = self.open_place() else {
            self.tiles = Tiles { saved: self.tiles.saved.take(), ..Tiles::default() };
            return self.save_tiles();
        };
        let focused = self.tiles.focused;
        let gone: Vec<_> = self
            .tiles
            .grid
            .iter()
            .filter(|(pane, tile)| **pane != focused && !self.has_place(&tile.place))
            .map(|(pane, _)| *pane)
            .collect();
        for pane in gone {
            self.tiles.grid.close(pane);
        }
        let is_kept = self.has_place(&self.tiles.current().place);
        if self.tiles.current().place != open {
            if let Some(other) = self.tiles.find(&open) {
                if !is_kept {
                    self.tiles.grid.close(focused);
                }
                self.tiles.focused = other;
            } else if !is_kept && open.1 == SERVER && self.tiles.grid.len() > 1 {
                // The conversation was closed, so its tile goes too.
                if let Some((_, next)) = self.tiles.grid.close(focused) {
                    self.tiles.focused = next;
                    return self.focus_tile(next);
                }
            } else if let Some(axis) = (is_kept && (beside || self.client.tiles)).then(|| self.split_axis(beside)).flatten() {
                if let Some((new, _)) = self.tiles.grid.split(axis, focused, Tile { place: open.clone(), away: None }) {
                    self.tiles.focused = new;
                }
            } else {
                self.tiles.current_mut().place = open.clone();
            }
        }

        let several = self.tiles.grid.len() > 1;
        if several || self.tiles.saved.is_some() {
            for session in &mut self.sessions {
                let own = self.tiles.grid.iter().filter(|(_, tile)| several && tile.place.0 == session.server.id);
                let tiled: HashSet<_> = own.map(|(_, tile)| tile.place.1.clone()).collect();
                session.model.in_use = self.focused;
                session.model.set_tiled(tiled);
            }
        }
        let mut shown: Vec<_> = self.tiles.grid.iter().map(|(_, tile)| tile.place.clone()).collect();
        shown.sort();
        self.media.opened(shown);
        if !resizing {
            self.save_tiles();
        }
    }

    fn save_tiles(&mut self) {
        let layout = if self.tiles.grid.len() > 1 { Saved::of(self.tiles.grid.layout(), &self.tiles) } else { None };
        if layout == self.tiles.saved {
            return;
        }
        let saved = serde_json::to_vec(&layout).map_err(Into::into).and_then(|json| servers::write(&self.dir, FILE, &json));
        if let Err(error) = saved {
            self.error = Some(format!("{}: {error}", t("Layout of the tiles not saved", "Nie zapisano układu kafelków")));
        }
        self.tiles.saved = layout;
    }

    /// Opens what a tile shows, without scrolling it.
    fn focus_tile(&mut self, pane: Pane) {
        let Some(place) = self.tiles.grid.get(pane).map(|tile| tile.place.clone()) else { return };
        if let Some(index) = self.sessions.iter().position(|session| session.server.id == place.0) {
            self.select(index);
            self.sessions[index].model.open(&place.1);
            self.alerts.seen(&place.0, &place.1);
        }
        self.found = None;
        // They belong to the tile that was left.
        self.over = None;
        self.moves += 1;
        self.card = None;
        self.arrange();
        // What is typed next belongs here.
        self.keep_drafts();
    }

    pub fn tile(&mut self, action: Do) -> Task<Message> {
        let focused = self.tiles.focused;
        match action {
            Do::In(pane, message) => match *message {
                Message::Away(away) => self.set_away(pane, away),
                // shortcut: what opens under the pointer works only in the tile with the focus; tell the tiles apart in `Over` when that is missed.
                Message::Over(..) if pane != focused => {}
                message => {
                    if pane != focused && !message.is_automatic() {
                        self.focus_tile(pane);
                    }
                    return self.handle(message);
                }
            },
            Do::Click(pane) if pane != focused => {
                self.focus_tile(pane);
                return operation::focus(INPUT_ID);
            }
            Do::Click(_) => {}
            Do::Toward(direction) if !self.is_covered() => {
                if let Some(next) = self.tiles.grid.adjacent(focused, direction) {
                    return self.tile(Do::Click(next));
                }
            }
            Do::Close(pane) if !self.is_covered() => {
                if let Some((_, next)) = self.tiles.grid.close(pane.unwrap_or(focused)) {
                    if pane.is_none_or(|pane| pane == focused) {
                        self.tiles.focused = next;
                        self.focus_tile(next);
                    }
                    return operation::focus(INPUT_ID);
                }
            }
            Do::Toward(_) | Do::Close(_) => {}
            Do::Drag(DragEvent::Dropped { pane, target }) => self.tiles.grid.drop(pane, target),
            Do::Drag(_) => {}
            Do::Resize(ResizeEvent { split, ratio }) => {
                self.tiles.grid.resize(split, ratio);
                self.tiles.resizing = true;
            }
            Do::Lift(server, name, at) if !self.is_covered() => self.tiles.lifted = Some(Lifted { server, name, at }),
            Do::Lift(..) => {}
            Do::Drop => return self.drop_lifted(),
            Do::Beside(name) => {
                self.tiles.beside = true;
                return self.handle(Message::Open(self.active, name));
            }
        }
        Task::none()
    }

    pub fn set_away(&mut self, pane: Pane, away: bool) {
        let Some(tile) = self.tiles.grid.get(pane) else { return };
        let (server, name) = &tile.place;
        let buffer = self.sessions.iter().find(|session| session.server.id == *server).and_then(|session| session.model.buffers.get(name));
        let next = buffer.map(|buffer| buffer.first + buffer.lines.len() as i64);
        if let Some(tile) = self.tiles.grid.get_mut(pane) {
            tile.away = if away { tile.away.or(next) } else { None };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::servers::Client;

    fn names(app: &App) -> Vec<String> {
        app.tiles.grid.iter().map(|(_, tile)| tile.place.1.clone()).collect()
    }

    #[test]
    fn conversations_share_the_window_and_come_back_after_a_restart() {
        let root = std::env::temp_dir().join(format!("luna-tiles-{}", servers::new_id()));
        let list = r##"[{"id":"s","host":"h","port":1,"nick":"me","connect":false,"channels":["#a","#b","#c"]},{"id":"t","host":"other","port":1,"nick":"me","connect":false,"channels":["#x"]}]"##;
        std::fs::create_dir_all(root.join("luna-native")).unwrap();
        std::fs::write(root.join("luna-native/servers.json"), list).unwrap();
        let mut app = App::load(root.clone());
        let send = |app: &mut App, message| drop(app.update(message));
        let hear = |app: &mut App, server: usize, chat: &str| {
            app.sessions[server].model.receive(format!(":ala!a@h PRIVMSG {chat} :hi\r\n").parse().unwrap());
            app.sessions[server].model.alert.take().is_some()
        };
        send(&mut app, Message::Focus(true));
        send(&mut app, Message::Resized(Size::new(1920.0, 1000.0)));
        send(&mut app, Message::Open(0, "#b".into()));
        assert_eq!(names(&app), ["#b"], "one takes the place of the other");

        send(&mut app, Message::Tile(Do::Beside("#a".into())));
        assert_eq!((names(&app), app.tiles.current().place.1.as_str()), (vec!["#b".into(), "#a".into()], "#a"));
        assert!(!hear(&mut app, 0, "#a") && !hear(&mut app, 0, "#b") && hear(&mut app, 0, "#c"), "only what is not on screen is announced");
        assert_eq!(app.sessions[0].model.buffers["#b"].unread, 0);

        // Each has its own unfinished message, and typing in one gives it the focus.
        let b = app.tiles.find(&("s".into(), "#b".into())).unwrap();
        let wrap = Message::Compose(crate::composer::Compose::Format(crate::markdown::Format::Wrap("**")));
        send(&mut app, Message::Tile(Do::In(b, Box::new(Message::Away(true)))));
        assert_eq!(app.tiles.current().place.1, "#a", "nothing the user did");
        send(&mut app, Message::Tile(Do::In(b, Box::new(wrap))));
        assert_eq!((app.sessions[0].model.active.as_str(), app.composer.text().as_str()), ("#b", "**text**"));
        send(&mut app, Message::Tile(Do::Toward(Direction::Right)));
        assert_eq!((app.sessions[0].model.active.as_str(), app.composer.text().as_str()), ("#a", ""));
        assert!(app.tiles.grid.get(b).unwrap().away.is_some(), "it keeps its place in the history");

        // With tiles turned on every opened one gets its own, also from another server.
        let client = Client { tiles: true, ..app.client.clone() };
        send(&mut app, Message::Client(client.into()));
        send(&mut app, Message::Open(0, "#b".into()));
        assert_eq!(names(&app).len(), 2, "already on screen");
        send(&mut app, Message::Select(1));
        assert_eq!((names(&app).len(), app.active, app.tiles.current().place.1.as_str()), (3, 1, "#x"));
        assert!(!hear(&mut app, 0, "#a"), "still seen while another server is open");
        send(&mut app, Message::Focus(false));
        assert!(hear(&mut app, 0, "#a") && hear(&mut app, 1, "#x"), "nobody looks");
        send(&mut app, Message::Focus(true));
        assert_eq!((app.sessions[0].model.buffers["#a"].unread, app.sessions[0].model.buffers["#a"].fresh), (0, 1));

        let mut again = App::load(root.clone());
        let layout = |app: &App| Saved::of(app.tiles.grid.layout(), &app.tiles);
        assert_eq!((layout(&again), again.active, again.tiles.current().place.1.as_str()), (layout(&app), 1, "#x"));
        // Leaving a channel closes its tile; closing a tile does not leave the channel.
        send(&mut again, Message::Open(0, "#a".into()));
        // Dragged from the list: to an edge of a tile, then to the middle of another one.
        let near = |app: &App, name: &str, x: f32, y: f32| {
            let tile = app.tiles.find(&("s".into(), name.into())).unwrap();
            let part = app.tiles.grid.layout().pane_regions(GAP, LEAST, app.chat_size())[&tile];
            Point::new(312.0 + part.x + part.width * x, HEADER + part.y + part.height * y)
        };
        let drag = |app: &mut App, name: &str, at| {
            [Do::Lift(0, name.into(), at), Do::Drop].into_iter().for_each(|action| drop(app.update(Message::Tile(action))))
        };
        let mut moved = App::load(root.clone());
        let at = near(&moved, "#b", 0.1, 0.5);
        drag(&mut moved, "#c", at);
        let (b, c) = (near(&moved, "#b", 0.0, 0.0), near(&moved, "#c", 0.0, 0.0));
        assert_eq!((names(&moved).len(), moved.sessions[0].model.active.as_str(), c.x < b.x && c.y == b.y), (4, "#c", true));
        let at = near(&moved, "#a", 0.5, 0.9);
        drag(&mut moved, "#c", at);
        let (a, c) = (near(&moved, "#a", 0.0, 0.0), near(&moved, "#c", 0.0, 0.0));
        assert_eq!((names(&moved).len(), a.x == c.x && a.y < c.y), (4, true), "moved, not shown twice");
        send(&mut moved, Message::Tile(Do::Close(None)));
        let at = near(&moved, "#b", 0.5, 0.5);
        drag(&mut moved, "#c", at);
        assert!(names(&moved).len() == 3 && !names(&moved).contains(&"#b".into()), "takes its place");
        drag(&mut moved, "#b", Point::new(100.0, 300.0));
        assert_eq!((names(&moved).len(), moved.tiles.lifted.is_none()), (3, true), "let go over the list");
        again.sessions[0].model.close("#a");
        send(&mut again, Message::Retry);
        assert!(names(&again).len() == 2 && !names(&again).iter().any(|name| name == "#a" || name == SERVER));
        send(&mut again, Message::Tile(Do::Close(None)));
        send(&mut again, Message::Tile(Do::Close(None)));
        assert_eq!((names(&again).len(), again.sessions[0].model.buffers.contains_key("#b")), (1, true), "the last one stays");
        assert_eq!(names(&App::load(root.clone())).len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
