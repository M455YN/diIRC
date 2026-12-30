//! The window of Ctrl+K and the search in the history.

use super::*;

impl App {
    /// Everything that can be opened from the window of Ctrl+K and fits what was written.
    pub fn quick_entries(&self) -> Vec<quick::Entry> {
        use quick::{Entry, Group};
        let (Some(window), Some(session)) = (&self.quick, self.sessions.get(self.active)) else { return Vec::new() };
        let open = |group, name: &str| Entry {
            group,
            label: name.to_string(),
            about: String::new(),
            message: Message::Open(self.active, name.to_string()),
        };
        let (mut channels, mut people) = (Vec::new(), BTreeMap::new());
        for (key, buffer) in session.model.buffers.iter().filter(|(key, _)| *key != SERVER) {
            if is_channel(key) {
                channels.push(open(Group::Channels, &buffer.name));
                people.extend(buffer.members.iter().map(|(key, (_, nick))| (key.clone(), nick)));
            } else {
                people.insert(key.clone(), &buffer.name);
            }
        }
        people.remove(&session.model.nick.to_lowercase());
        let people = people.into_values().map(|nick| open(Group::People, nick)).collect();
        let servers = self.sessions.iter().enumerate().filter(|_| self.sessions.len() > 1);
        let servers = servers.map(|(index, session)| Entry {
            group: Group::Servers,
            label: session.server.title().to_string(),
            about: String::new(),
            message: Message::Select(index),
        });
        let action = |label: &str, message| Entry { group: Group::Actions, label: label.to_string(), about: String::new(), message };
        let mut actions = vec![
            action(view::t("Settings", "Ustawienia"), Message::Settings),
            action(view::t("Bookmarks", "Zakładki"), Message::Bookmarks),
            action(view::t("Server settings", "Ustawienia serwera"), Message::EditServer),
            action(view::t("Raw IRC traffic", "Surowy ruch IRC"), Message::RawLog(crate::raw_log::Do::Open)),
        ];
        if session.sender.is_some() {
            actions.push(action(view::t("Join channel", "Dołącz do kanału"), Message::Prompt(true)));
            actions.push(action(view::t("Channel list", "Lista kanałów"), Message::Channel(channels::Do::List)));
        }
        let mut entries = quick::find([channels, people, servers.collect(), actions], &window.text);
        let query = search::Query::new(&window.text, chrono::Local::now().date_naive());
        let messages = window.messages.iter().flatten().flatten().cloned();
        entries.extend(messages.map(|mark| Entry {
            group: Group::Messages,
            label: quick::excerpt(&mark.text, &query),
            about: format!("{} · {} · {}", mark.nick, mark.chat, mark.time.get(..16).unwrap_or(&mark.time)),
            message: Message::GoTo(mark.into()),
        }));
        entries
    }

    pub fn quick(&mut self, action: quick::Do) -> Task<Message> {
        use quick::Do;
        let entries = self.quick_entries();
        let Some(window) = &mut self.quick else {
            if matches!(action, Do::Toggle) && !self.is_covered() {
                self.quick = Some(quick::Window::default());
                return operation::focus(quick::FIELD_ID);
            }
            return Task::none();
        };
        let picked = match action {
            Do::Toggle => {
                self.quick = None;
                return operation::focus(INPUT_ID);
            }
            Do::Input(text) => {
                let wait = async { tokio::time::sleep(Duration::from_millis(250)).await };
                let due = text.clone();
                let later = if quick::is_enough(&text) {
                    Task::perform(wait, move |()| Message::Quick(Do::Due(due.clone())))
                } else {
                    Task::none()
                };
                *window = quick::Window { text, chosen: 0, messages: None };
                return Task::batch([operation::snap_to(quick::LIST_ID, scrollable::RelativeOffset::START), later]);
            }
            Do::Due(text) if text == window.text => return self.quick_messages(text),
            Do::Found(text, found) if text == window.text => {
                window.messages = Some(found);
                return Task::none();
            }
            Do::Due(_) | Do::Found(..) => return Task::none(),
            Do::Move(down) => {
                let last = entries.len().saturating_sub(1);
                window.chosen = if down { (window.chosen + 1).min(last) } else { window.chosen.saturating_sub(1) };
                let y = Some(quick::offset(&entries, window.chosen));
                return operation::scroll_to(quick::LIST_ID, scrollable::AbsoluteOffset { x: None, y });
            }
            Do::Submit => window.chosen,
            Do::Pick(index) => index,
        };
        let Some(entry) = entries.into_iter().nth(picked) else { return Task::none() };
        self.quick = None;
        self.handle(entry.message)
    }

    /// Looks for the text in all conversations of the open server.
    fn quick_messages(&self, text: String) -> Task<Message> {
        let Some(session) = self.sessions.get(self.active) else { return Task::none() };
        let (history, server) = (self.history(&session.server), session.server.id.clone());
        let query = search::Query::new(&text, chrono::Local::now().date_naive());
        if query.is_empty() {
            return Task::done(Message::Quick(quick::Do::Found(text, Ok(Vec::new()))));
        }
        let senders = query.sender.as_ref().map(|name| search::senders(name, &session.model.known_people())).unwrap_or_default();
        let chats = session.model.buffers.iter().filter(|(key, _)| *key != SERVER).map(|(_, buffer)| buffer.name.clone()).collect();
        let work = move || quick::find_messages(&history, &server, chats, &query, &senders).map_err(|error| error.to_string());
        let work = async { tokio::task::spawn_blocking(work).await.unwrap_or_else(|error| Err(error.to_string())) };
        Task::perform(work, move |found| Message::Quick(quick::Do::Found(text.clone(), found)))
    }

    pub fn search(&mut self, action: search::Do) -> Task<Message> {
        use search::Do;
        let focus = || operation::focus(search::FIELD_ID);
        let to_end = move || Task::batch([focus(), operation::move_cursor_to_end(search::FIELD_ID)]);
        let popup = self.search_popup();
        let Some(session) = self.sessions.get(self.active) else { return Task::none() };
        let place = (session.server.id.clone(), session.model.active.clone());
        let Some(window) = &mut self.search else {
            if matches!(action, Do::Open) && place.1 != SERVER {
                self.search = Some(search::Window::new(place));
                return focus();
            }
            return Task::none();
        };
        match action {
            Do::Open => return focus(),
            Do::Close => {
                self.search = None;
                return operation::focus(INPUT_ID);
            }
            Do::Input(text) => {
                window.write(text);
                return self.search_later();
            }
            Do::Submit => {
                let has_choice = match &popup {
                    Some(search::Popup::Filters(filters)) => !filters.is_empty(),
                    Some(search::Popup::People(_, people)) => !people.is_empty(),
                    _ => false,
                };
                if has_choice {
                    let chosen = window.chosen;
                    return self.search(Do::Pick(chosen));
                }
                window.hidden = true;
                return self.search_now();
            }
            Do::Hide => {
                window.hidden = true;
                return focus();
            }
            Do::Move(down) => {
                let count = match popup {
                    Some(search::Popup::Filters(filters)) => filters.len(),
                    Some(search::Popup::People(_, people)) => people.len(),
                    _ => 0,
                };
                if count > 0 {
                    window.chosen = (window.chosen + if down { 1 } else { count - 1 }) % count;
                }
            }
            Do::Pick(index) => {
                match popup {
                    Some(search::Popup::Filters(filters)) => {
                        let Some(filter) = filters.get(index) else { return Task::none() };
                        window.insert(search::FILTERS[*filter], "");
                    }
                    Some(search::Popup::People(filter, people)) => {
                        let Some((nick, _)) = people.get(index) else { return Task::none() };
                        window.insert(filter, nick);
                    }
                    _ => return Task::none(),
                }
                return Task::batch([to_end(), self.search_later()]);
            }
            Do::Month(month) => window.month = month,
            Do::Day(day) => {
                let Some(search::Popup::Day(filter)) = popup else { return Task::none() };
                window.insert(filter, &day.to_string());
                return Task::batch([to_end(), self.search_later()]);
            }
            Do::Due(run) if run == window.run => return self.search_now(),
            Do::Found(run, found) if run == window.run => {
                window.searching = false;
                window.found = Some(found);
                window.shown = search::PAGE;
                return operation::snap_to(search::RESULTS_ID, scrollable::RelativeOffset::START);
            }
            Do::Due(_) | Do::Found(..) => {}
            Do::Turn => {
                window.newest = !window.newest;
                return self.search_now();
            }
            Do::More => window.shown += search::PAGE,
            Do::Remove(range) => {
                window.remove(range);
                window.hidden = true;
                return self.search_now();
            }
            Do::GoTo(index) => {
                let Some(hit) = window.found.as_ref().and_then(|found| found.as_ref().ok()?.hits.get(index)).cloned() else {
                    return Task::none();
                };
                window.hidden = true;
                let mark = Bookmark { server: place.0, chat: place.1, nick: hit.nick, time: hit.time, text: hit.text };
                return self.go_to(self.active, &mark);
            }
        }
        Task::none()
    }

    /// What is suggested in the search field now.
    pub fn search_popup(&self) -> Option<search::Popup> {
        let session = self.sessions.get(self.active)?;
        self.search.as_ref()?.popup(|| session.model.known_people())
    }

    /// Searches when the user stops typing.
    fn search_later(&mut self) -> Task<Message> {
        const PAUSE: Duration = Duration::from_millis(500);
        let Some(window) = &mut self.search else { return Task::none() };
        window.run += 1;
        let run = window.run;
        if window.query.is_empty() {
            return self.search_now();
        }
        let wait = tokio::time::sleep;
        Task::perform(async move { wait(PAUSE).await }, move |()| Message::Search(search::Do::Due(run)))
    }

    fn search_now(&mut self) -> Task<Message> {
        let Some(session) = self.sessions.get(self.active) else { return Task::none() };
        let history = self.history(&session.server);
        let Some(window) = &mut self.search else { return Task::none() };
        window.run += 1;
        window.searching = !window.query.is_empty();
        if !window.searching {
            window.found = (!window.text.trim().is_empty()).then(|| Ok(search::Found::default()));
            return Task::none();
        }
        let senders = window.query.sender.as_ref().map(|name| search::senders(name, &session.model.known_people())).unwrap_or_default();
        let (run, query, newest, chat) = (window.run, window.query.clone(), window.newest, window.place.1.clone());
        let work = move || search::run(&history, &chat, &query, &senders, newest).map_err(|error| error.to_string());
        let work = async { tokio::task::spawn_blocking(work).await.unwrap_or_else(|error| Err(error.to_string())) };
        Task::perform(work, move |found| Message::Search(search::Do::Found(run, found)))
    }

    /// Searches again after another conversation was opened.
    pub fn follow_search(&mut self) -> Task<Message> {
        let Some(window) = &mut self.search else { return Task::none() };
        let place = self.sessions.get(self.active).map(|session| (session.server.id.clone(), session.model.active.clone()));
        let Some(place) = place.filter(|(_, chat)| chat != SERVER) else {
            self.search = None;
            return Task::none();
        };
        if window.place == place {
            return Task::none();
        }
        window.place = place;
        window.hidden = true;
        window.found = None;
        self.search_now()
    }
}
