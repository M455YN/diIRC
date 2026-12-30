//! What is done with every message of the window: a click, a key, or an answer that came from elsewhere.

use super::*;

impl App {
    pub fn update(&mut self, message: Message) -> Task<Message> {
        let inner = if let Message::Tile(tiles::Do::In(_, inner)) = &message { inner } else { &message };
        let is_edit = matches!(inner, Message::Compose(Compose::Action(action)) if action.is_edit());
        let task = self.handle(message);
        self.arrange();
        self.keep_drafts();
        self.keep_private();
        self.tell_typing(is_edit);
        for Session { model, sender, .. } in &mut self.sessions {
            model.mark_read(false);
            for command in model.requests.drain(..) {
                // The connection reports by itself when it is lost.
                let _ = sender.as_ref().map(|sender| sender.send(command));
            }
        }
        Task::batch([task, self.follow_search()])
    }

    pub fn handle(&mut self, message: Message) -> Task<Message> {
        // Those inside of a tile come here again without it.
        let automatic = message.is_automatic() || matches!(message, Message::Tile(_));
        if !automatic {
            self.tiles.lifted = None;
            self.over = None;
            self.moves += 1;
            self.card = None;
            // Escape closes only the menu.
            let was_open = self.person_menu.take().is_some() | self.message_menu.take().is_some() | self.channel_menu.take().is_some();
            if was_open && matches!(message, Message::Cancel) {
                return Task::none();
            }
        }
        if !automatic && !matches!(message, Message::Menu) {
            self.menu = false;
        }
        match message {
            Message::AddServer => {
                self.settings = None;
                self.form = Some(self.new_form());
            }
            Message::EditServer => {
                let server = self.sessions[self.active].server.clone();
                let rules = self.alerts.own(&Scope::Server(server.id.clone()));
                self.form = Some(Form::edit_server(server.clone(), rules, self.free_histories(server.luna_logs.as_ref())));
            }
            Message::Form(edit) => {
                if let Some(form) = &mut self.form {
                    form.apply(edit);
                }
            }
            Message::ChooseLogo => {
                let file = choose_file(t("Images", "Obrazy"), &["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico"]);
                return Task::perform(file, |path| Message::Form(Edit::Logo(path)));
            }
            Message::ChooseCommands => return Task::perform(choose_file("JSON", &["json"]), |path| Message::Form(Edit::Commands(path))),
            Message::Save => return self.submit_form(),
            Message::Discard => self.form = None,
            Message::Cancel if self.dismiss_extension() => {}
            Message::Cancel if self.quick.take().is_some() => return operation::focus(INPUT_ID),
            Message::Quick(action) => return self.quick(action),
            Message::Cancel => return self.cancel(),
            Message::Remove => self.removing = !self.sessions.is_empty(),
            Message::ConfirmRemoval => {
                self.removing = false;
                self.sessions.remove(self.active);
                self.select(0);
                self.save_servers();
                if self.sessions.is_empty() {
                    return self.update(Message::AddServer);
                }
            }
            Message::Settings => self.settings = Some(settings::Window::new(&self.client)),
            Message::Edit(edit) => return self.change_settings(edit),
            Message::SystemColors(light) => {
                self.system_light = light;
                self.use_client();
            }
            Message::Feature(message) => return self.feature(message),
            Message::Extension(message) => return self.extension(message),
            Message::Client(client) => self.set_client(*client),
            Message::Motd(motd, nowhere) => {
                self.sessions[self.active].server.motd = motd;
                if nowhere {
                    self.set_client(Client { motd: Motd::Never, ..self.client.clone() });
                }
                self.save_servers();
            }
            Message::Tab(back) => return self.tab(back),
            Message::Complete(hint) => {
                self.composer.set_text(&hint);
                return operation::focus(INPUT_ID);
            }
            Message::Connect => {
                self.sessions[self.active].failures = 0;
                self.connect(self.active);
            }
            Message::Disconnect => self.disconnect(),
            Message::Connection(updates) => return self.connection_events(updates),
            Message::Open(index, name) => {
                self.select(index);
                self.found = None;
                self.sessions[index].model.open(&name);
                self.alerts.seen(&self.sessions[index].server.id, &name);
                return self.show_opened();
            }
            Message::Select(index) => {
                self.select(index);
                self.found = None;
                return self.show_opened();
            }
            Message::Leave(name) if self.client.confirm_leave && is_channel(&name) => self.leaving = Some(name),
            Message::Leave(name) => self.leave(&name),
            Message::ConfirmLeave => {
                if let Some(name) = self.leaving.take() {
                    self.leave(&name);
                }
            }
            Message::Prompt(channel) => {
                self.prompt = Some(Prompt { channel, name: String::new(), temporary: false });
                return operation::focus(PROMPT_ID);
            }
            Message::PromptInput(value) => {
                if let Some(prompt) = &mut self.prompt {
                    prompt.name = value;
                }
            }
            Message::PromptTemporary(value) => {
                if let Some(prompt) = &mut self.prompt {
                    prompt.temporary = value;
                }
            }
            Message::Channel(action) => return self.channel(action),
            Message::PromptSubmit => return self.submit_prompt(),
            Message::Menu => self.menu = !self.menu,
            Message::Toggle(panel) => {
                if !self.hidden.remove(&panel) {
                    self.hidden.insert(panel);
                }
            }
            Message::Fold(group) => {
                if !self.folded.remove(&group) {
                    self.folded.insert(group);
                }
            }
            Message::RefreshUsers => return self.refresh_users(),
            Message::ShowAnswered(number) => return self.show_answered(number),
            Message::Over(over, true) => {
                self.moves += 1;
                let is_shown = over == Over::Card || self.card.as_ref().is_some_and(|card| Over::Person(card.person.clone()) == over);
                self.over = Some(over);
                if !is_shown {
                    return self.rest(CARD_OPENS);
                }
            }
            Message::Over(over, false) => {
                // The pointer may already be over something else.
                if self.over == Some(over) {
                    self.over = None;
                    self.moves += 1;
                    if self.card.is_some() {
                        return self.rest(CARD_CLOSES);
                    }
                }
            }
            Message::Rested(moves) if moves == self.moves => match self.over {
                Some(Over::Person(_)) => return iced::advanced::widget::operate(repaint::Locate::new(PERSON_ID)).map(Message::ShowCard),
                Some(Over::Card) => {}
                None => self.card = None,
            },
            Message::Rested(_) => {}
            Message::ShowCard(bounds) => self.show_card(bounds),
            Message::PersonMenu(person) => return self.open_person_menu(&person),
            Message::MenuAt(at) => self.place_menu(at),
            Message::MenuInvites => {
                if let Some(menu) = &mut self.person_menu {
                    menu.invites = true;
                }
            }
            // It is closed already, like by every other message.
            Message::CloseMenu | Message::WhoisLate => {}
            Message::Act(nick, act) => return self.act(&nick, act),
            Message::MessageMenu(number) => self.message_menu = Some(MessageMenu { number, at: None, full: true }),
            Message::Delete(number) => self.ask_to_delete(number),
            Message::ConfirmDelete => return self.delete(),
            Message::CopyMessage(number) => return self.copy_message(number),
            Message::Bookmark(number) => return self.toggle_bookmark(number),
            Message::Bookmarks => self.shows_bookmarks = true,
            Message::Search(action) => return self.search(action),
            Message::RawLog(action) => return self.change_raw_log(action),
            Message::Notes(action) => return self.change_notes(action),
            Message::Changelog(action) => return self.change_changelog(action),
            Message::RemoveBookmark(index) => {
                if index < self.bookmarks.len() {
                    self.bookmarks.remove(index);
                    self.save_bookmarks();
                }
            }
            Message::GoToBookmark(index) => {
                let Some(mark) = self.bookmarks.get(index).cloned() else { return Task::none() };
                return self.handle(Message::GoTo(mark.into()));
            }
            Message::GoTo(mark) => {
                let Some(index) = self.sessions.iter().position(|session| session.server.id == mark.server) else { return Task::none() };
                self.shows_bookmarks = false;
                return self.go_to(index, &mark);
            }
            Message::ForgetFound => self.found = self.found.filter(|(_, since)| since.elapsed() < FOUND_TIME),
            Message::ShowOlder => self.sessions[self.active].model.show_older(),
            Message::Away(away) => self.set_away(self.tiles.focused, away),
            Message::Tile(action) => return self.tile(action),
            Message::ShowNewest => {
                self.tiles.current_mut().away = None;
                return show_newest();
            }
            Message::Link(url) if url.starts_with(view::SPOILER) => {
                if !self.revealed.remove(&url) {
                    self.revealed.insert(url);
                }
            }
            Message::Link(url) => self.follow_link(url),
            Message::Update(release) => {
                self.offer = release.map(|release| Offer { release, installing: false, error: None });
                if self.offer.is_some() && self.client.updates == Updates::Install {
                    return self.update(Message::InstallUpdate);
                }
            }
            Message::InstallUpdate => {
                if let Some(offer) = self.offer.as_mut().filter(|offer| !offer.installing) {
                    offer.installing = true;
                    offer.error = None;
                    return Task::perform(update::install(*offer.release.clone()), Message::Installed);
                }
            }
            Message::Installed(Ok(())) => {
                self.notes.save(&self.dir);
                self.set_client(Client { channel_switched: false, ..self.client.clone() });
                return iced::exit();
            }
            Message::Close => {
                // What cannot be written now is tried again when this version closes the next time.
                let _ = self.hand_over(false);
                return iced::exit();
            }
            Message::Installed(Err(error)) => {
                if let Some(offer) = &mut self.offer {
                    offer.installing = false;
                    offer.error = Some(error);
                }
            }
            Message::Preview(url) => return self.load_preview(url),
            Message::Hidden(url) => self.media.hide(&url),
            Message::Previewed(url, content) => self.media.loaded(url, *content),
            Message::FoldImage(url) => {
                if !self.media.folded.remove(&url) {
                    self.media.folded.insert(url);
                }
            }
            Message::View(url) => return self.view_image(url),
            Message::Viewed(url, content) => {
                if let Some(viewer) = self.viewer.as_mut().filter(|viewer| viewer.url == url) {
                    viewer.content = Some(*content);
                }
            }
            Message::SaveImage => {
                if let Some(viewer) = &self.viewer {
                    let folder = dirs::download_dir().unwrap_or_else(|| self.dir.clone());
                    return Task::perform(media::save(viewer.url.clone(), folder), Message::ImageSaved);
                }
            }
            Message::ImageSaved(result) => {
                if let Some(viewer) = &mut self.viewer {
                    viewer.saved = Some(match result {
                        Ok(path) => format!("{} {}", t("Saved as", "Zapisano jako"), path.display()),
                        Err(error) => format!("{}: {error}", t("Image not saved", "Nie zapisano obrazu")),
                    });
                }
            }
            Message::Alerts(scope) => self.scope = Some(scope),
            Message::Rule(rule) => self.change_rule(rule),
            Message::TestTone(tone) => tone::play(tone, &self.dir),
            Message::Mute(name) => self.toggle_mute(name),
            Message::Popup(Ok((id, chat))) => return self.open_from_popup(&id, chat),
            Message::Popup(Err(error)) => {
                self.error = Some(format!("{}: {error}", t("Notification not shown", "Nie pokazano powiadomienia")));
            }
            Message::Focus(focused) => return self.focus_changed(focused),
            // Windows gives a minimized window no size.
            Message::Resized(size) => {
                self.minimized = size.width == 0.0;
                if !self.minimized {
                    self.size = size;
                }
            }
            Message::TrustLink(trust) => {
                if let Some(link) = &mut self.link {
                    link.trust = trust;
                }
            }
            Message::OpenLink => self.open_link(),
            Message::CopyLink => {
                let link = self.link.take().map(|link| link.url);
                if let Some(link) = link.or_else(|| self.viewer.as_ref().map(|viewer| viewer.url.clone())) {
                    return clipboard::write(link);
                }
            }
            Message::Copy => {
                return chat_text::selected().then(|text| if text.is_empty() { Task::none() } else { clipboard::write(text) });
            }
            Message::Retry => self.retry_connections(),
            Message::CopyText(text) => return clipboard::write(text),
            // A file can be dropped on an open window.
            Message::Compose(Compose::Attach(_)) if self.is_covered() => {}
            Message::Compose(action) => return self.compose(action),
            Message::Send => {
                self.send();
                if self.channel.is_some() {
                    return operation::focus(channels::FIELD_ID);
                }
                return self.forget_error();
            }
        }
        Task::none()
    }

    /// Closes what is on top: a window, a question, or a menu of suggestions.
    fn cancel(&mut self) -> Task<Message> {
        if !self.is_covered() && self.search.is_some() {
            let has_popup = self.search_popup().is_some();
            return self.search(if has_popup { search::Do::Hide } else { search::Do::Close });
        }
        if !self.is_covered() && self.composer.close() {
            return Task::none();
        }
        if let Some(form) = &mut self.form {
            if self.sessions.is_empty() {
                return Task::none();
            }
            if form.is_changed() {
                form.closing = !form.closing;
            } else {
                self.form = None;
            }
            return Task::none();
        }
        let above_motd = self.removing
            || self.leaving.is_some()
            || self.deleting.is_some()
            || self.settings.is_some()
            || self.prompt.is_some()
            || self.channel.is_some()
            || self.link.is_some()
            || self.scope.is_some()
            || self.viewer.is_some()
            || self.whois
            || self.features.is_some()
            || self.forward.is_some()
            || self.shows_bookmarks
            || self.notes.window.is_some()
            || self.shows_raw_log
            || self.changelog.is_some();
        if !above_motd && self.close_motd() {
            return Task::none();
        }
        self.removing = false;
        self.leaving = None;
        self.deleting = None;
        if let Some(window) = &mut self.settings {
            // Closes a question above the settings first.
            if !std::mem::take(&mut window.resetting) && self.link.is_none() {
                self.settings = None;
            }
        }
        // A link or an image opened from there closes first.
        if self.link.is_none() && self.viewer.is_none() {
            self.changelog = None;
            self.notes.window = None;
            self.notes.save(&self.dir);
        }
        self.prompt = None;
        self.channel = None;
        self.link = None;
        self.scope = None;
        self.viewer = None;
        self.whois = false;
        self.features = None;
        self.forward = None;
        self.shows_bookmarks = false;
        self.shows_raw_log = false;
        self.offer = self.offer.take().filter(|offer| offer.installing);
        Task::none()
    }

    /// Tab moves between fields, or completes what is being written.
    fn tab(&mut self, back: bool) -> Task<Message> {
        if self.is_covered() {
            return if back { operation::focus_previous() } else { operation::focus_next() };
        }
        if let Some(chosen) = self.search_popup().and(self.search.as_ref()).map(|window| window.chosen) {
            return self.search(search::Do::Pick(chosen));
        }
        if let Some(emoji) = self.composer.suggestion() {
            return self.compose(Compose::Complete(emoji));
        }
        let Some(session) = self.sessions.get(self.active) else { return Task::none() };
        let draft = self.composer.text();
        let hints = if self.client.command_hints {
            commands::hints(&draft, &session.server.commands, self.extensions.commands())
        } else {
            Vec::new()
        };
        if let Some((hint, _)) = hints.into_iter().next() {
            return self.update(Message::Complete(hint));
        }
        let Client { completion, custom_completion, .. } = &self.client;
        let room = self.room();
        self.composer.complete_nick(back, |start| session.model.nicks_like(start), |nick| completion.write(nick, custom_completion), room);
        Task::batch([operation::focus(INPUT_ID), self.forget_error()])
    }

    /// Scrolls to the message that this one answers.
    fn show_answered(&mut self, number: i64) -> Task<Message> {
        let model = &mut self.sessions[self.active].model;
        for _ in 0..MAX_PAGES {
            let count = model.buffers[&model.active].lines.len();
            if let Some(found) = model.answered(number) {
                self.found = Some((found, Instant::now()));
                let wait = tokio::time::sleep;
                let forget = Task::perform(async move { wait(FOUND_TIME).await }, |()| Message::ForgetFound);
                return Task::batch([show_mark(FOUND_ID, 0.5), forget]);
            }
            model.show_older();
            if model.buffers[&model.active].lines.len() == count {
                break;
            }
        }
        self.composer.fail(t("The answered message was not found", "Nie znaleziono wiadomości, której dotyczy odpowiedź"));
        self.forget_error()
    }

    fn open_person_menu(&mut self, person: &Person) -> Task<Message> {
        let Some(nick) = self.nick_of(&person) else { return Task::none() };
        let session = &mut self.sessions[self.active];
        if let Some(sender) = &session.sender {
            for channel in session.model.ask_modes() {
                // Without an answer the channel is just not offered.
                let _ = sender.send(Command::Raw("MODE".into(), vec![channel]));
            }
        }
        self.person_menu = Some(Menu { nick, at: None, invites: false });
        Task::none()
    }

    fn place_menu(&mut self, at: Point) {
        if let Some(menu) = &mut self.person_menu {
            menu.at = Some(at);
        }
        if let Some(menu) = &mut self.message_menu {
            menu.at = Some(at);
        }
        if let Some(menu) = &mut self.channel_menu {
            menu.at = Some(at);
        }
    }

    fn ask_to_delete(&mut self, number: i64) {
        let Session { server, model, .. } = &self.sessions[self.active];
        let buffer = &model.buffers[&model.active];
        self.deleting = model.deletable(number).zip(buffer.line(number)).map(|(id, line)| Deleting {
            server: server.id.clone(),
            chat: buffer.name.clone(),
            id: id.into(),
            text: line.text.clone(),
        });
    }

    fn delete(&mut self) -> Task<Message> {
        let Some(Deleting { server, chat, id, .. }) = self.deleting.take() else { return Task::none() };
        let Some(session) = self.sessions.iter_mut().find(|session| session.server.id == server) else { return Task::none() };
        // The message changes when the server sends this back, as it may refuse.
        let command = Command::Raw("REDACT".into(), vec![chat.clone(), id]);
        if !session.sender.as_ref().is_some_and(|sender| sender.send(command).is_ok()) {
            session.model.note(&chat, t("Message not deleted: no connection", "Nie usunięto wiadomości: brak połączenia").into());
        }
        Task::none()
    }

    /// Copies what is selected, or the whole message.
    fn copy_message(&mut self, number: i64) -> Task<Message> {
        let model = &self.sessions[self.active].model;
        let Some(line) = model.buffers[&model.active].line(number) else { return Task::none() };
        let whole = line.text.clone();
        chat_text::selected().then(move |text| clipboard::write(if text.is_empty() { whole.clone() } else { text }))
    }

    fn toggle_bookmark(&mut self, number: i64) -> Task<Message> {
        let Session { server, model, .. } = &self.sessions[self.active];
        let buffer = &model.buffers[&model.active];
        let Some(mark) = buffer.line(number).and_then(|line| Bookmark::new(&server.id, &buffer.name, line)) else { return Task::none() };
        match self.bookmarks.iter().position(|other| *other == mark) {
            Some(index) => drop(self.bookmarks.remove(index)),
            None => self.bookmarks.insert(0, mark),
        }
        self.save_bookmarks();
        Task::none()
    }

    /// Opens a link, or asks first.
    fn follow_link(&mut self, url: String) {
        self.viewer = None;
        let opens = !self.client.ask_links || self.trusted.contains(&link::host(&url));
        self.link = Some(Link { trust: false, url });
        if opens {
            self.open_link();
        }
    }

    fn load_preview(&mut self, url: String) -> Task<Message> {
        match self.media.show(&url) {
            None => {}
            Some(media::Source::Kept(packed)) => {
                return Task::perform(media::unpack(packed), move |content| Message::Previewed(url.clone(), content.into()))
            }
            Some(media::Source::Network) => {
                return window::latest().and_then(window::scale_factor).then(move |scale| {
                    let source = url.clone();
                    let load = media::load(url.clone(), media::PREVIEW, scale);
                    Task::perform(load, move |content| Message::Previewed(source.clone(), content.into()))
                })
            }
        }
        Task::none()
    }

    /// Shows an image in full size.
    fn view_image(&mut self, url: String) -> Task<Message> {
        self.viewer = Some(Viewer { url: url.clone(), content: None, saved: None });
        let screen =
            window::latest().and_then(|id| window::size(id).then(move |size| window::scale_factor(id).map(move |scale| (size, scale))));
        screen.then(move |(size, scale)| {
            let source = url.clone();
            let room = Size::new((size.width - 32.0).max(1.0), (size.height - 100.0).max(1.0));
            Task::perform(media::load(url.clone(), room, scale), move |content| Message::Viewed(source.clone(), content.into()))
        })
    }

    fn change_rule(&mut self, rule: Rule) {
        if let Some(form) = &mut self.form {
            rule.apply(&mut form.draft.rules);
        } else if let Some(scope) = self.scope.clone().or(self.settings.is_some().then_some(Scope::All)) {
            let mut rules = self.alerts.own(&scope);
            rule.apply(&mut rules);
            self.set_rules(&scope, rules);
        }
    }

    fn toggle_mute(&mut self, name: String) {
        let scope = Scope::Chat(self.sessions[self.active].server.id.clone(), name);
        let muted = self.alerts.effective(&scope).channels == Some(Channels::Off);
        // When the server is muted, only an own setting brings the channel back.
        let mut rules = Rules { channels: (!muted).then_some(Channels::Off), ..self.alerts.own(&scope) };
        if muted && scope.above().is_some_and(|above| self.alerts.effective(&above).channels == Some(Channels::Off)) {
            rules.channels = Some(Channels::Mentions);
        }
        self.set_rules(&scope, rules);
    }

    /// Opens the conversation of a notification that was clicked.
    fn open_from_popup(&mut self, id: &str, chat: String) -> Task<Message> {
        let found = self.sessions.iter().position(|session| session.server.id == id);
        // The channel may have been left since.
        let Some(index) =
            found.filter(|index| !is_channel(&chat) || self.sessions[*index].model.buffers.contains_key(&chat.to_lowercase()))
        else {
            return Task::none();
        };
        let raise = window::latest().and_then(|id| Task::batch([window::minimize(id, false), window::gain_focus(id)]));
        // Only a window that is shown again can be scrolled.
        raise.chain(self.update(Message::Open(index, chat)))
    }

    fn focus_changed(&mut self, focused: bool) -> Task<Message> {
        self.focus(focused);
        if focused {
            let colors =
                if self.client.colors == Colors::System { view::look_at_system().map(Message::SystemColors) } else { Task::none() };
            let new = if self.client.scroll_to_new { show_mark(NEW_ID, 0.0) } else { Task::none() };
            return Task::batch([colors, new]);
        }
        Task::none()
    }

    /// Does what was chosen in the menu of a person.
    fn act(&mut self, nick: &str, act: Act) -> Task<Message> {
        if let Act::Ignore(add) = act {
            self.ignore(add, nick);
            return Task::none();
        }
        let Some(Session { model, sender: Some(sender), .. }) = self.sessions.get_mut(self.active) else { return Task::none() };
        let active = model.buffers[&model.active].name.clone();
        let command = match act {
            Act::Ignore(_) => return Task::none(),
            Act::Whois => {
                self.whois = true;
                if !model.asks_whois(nick) {
                    return Task::none();
                }
                Command::Raw("WHOIS".into(), vec![nick.into()])
            }
            Act::Invite(channel) => Command::INVITE(nick.into(), channel),
            Act::Away(is_away) => Command::AWAY(is_away.then(|| or(&self.client.away, AWAY).into())),
            Act::Mode(mode) => Command::Raw("MODE".into(), vec![active.clone(), mode.into(), nick.into()]),
        };
        if let Err(error) = sender.send(command) {
            model.note(&active, format!("{}: {error}", t("Not sent", "Nie wysłano")));
        }
        if self.whois {
            let wait = tokio::time::sleep;
            return Task::perform(async move { wait(model::ANSWER).await }, |()| Message::WhoisLate);
        }
        Task::none()
    }

    fn rest(&self, time: Duration) -> Task<Message> {
        let moves = self.moves;
        let wait = tokio::time::sleep;
        Task::perform(async move { wait(time).await }, move |()| Message::Rested(moves))
    }

    fn nick_of(&self, person: &Person) -> Option<String> {
        let model = &self.sessions.get(self.active)?.model;
        let buffer = &model.buffers[&model.active];
        match person {
            Person::Member(nick) => Some(nick.clone()),
            Person::Avatar(number) | Person::Author(number) => buffer.lines.get(usize::try_from(number - buffer.first).ok()?)?.nick.clone(),
            Person::Partner => Some(buffer.name.clone()),
        }
    }

    /// Shows who is under the pointer, next to their place in the window.
    fn show_card(&mut self, bounds: Rectangle) {
        let Some(Over::Person(person)) = &self.over else { return };
        let Some(nick) = self.nick_of(person) else { return };
        let session = &mut self.sessions[self.active];
        if let Some(sender) = &session.sender {
            if session.model.needs_check(&nick) && sender.send(Command::WHO(Some(nick.clone()), None)).is_ok() {
                session.model.asks_about(&nick);
            }
        }
        self.card = Some(Card { person: person.clone(), nick, bounds });
    }

    /// Opens the conversation of a message and scrolls to it, however old it is.
    pub fn go_to(&mut self, index: usize, mark: &Bookmark) -> Task<Message> {
        let opened = self.update(Message::Open(index, mark.chat.clone()));
        let model = &mut self.sessions[index].model;
        let Some(number) = model.reveal(mark) else {
            self.composer.fail(t("This message is not in the history", "Tej wiadomości nie ma w historii"));
            return Task::batch([opened, self.forget_error()]);
        };
        let line = model.buffers[&model.active].line(number);
        // One that is hidden could not be shown.
        self.revealed.extend(line.filter(|line| line.ignored).map(view::hidden_key));
        self.found = Some((number, Instant::now()));
        let wait = tokio::time::sleep;
        let forget = Task::perform(async move { wait(FOUND_TIME).await }, |()| Message::ForgetFound);
        opened.chain(Task::batch([show_mark(FOUND_ID, 0.5), forget]))
    }

    /// Opens the link that was clicked, and remembers its site when asked to.
    fn open_link(&mut self) {
        let Some(link) = self.link.take() else { return };
        self.error = None;
        if link.trust && self.trusted.insert(link::host(&link.url)) {
            self.save_trusted();
        }
        if let Err(error) = link::open(&link.url) {
            self.error = Some(format!("{}: {error}", t("Link not opened", "Nie otwarto linku")));
        }
    }

    pub fn new_form(&self) -> Form {
        Form::new(self.free_histories(None), &self.client.nick)
    }

    /// The histories that no server writes to, such as those of removed servers, and the `chosen` one.
    fn free_histories(&self, chosen: Option<&String>) -> Vec<history::LunaFolder> {
        let mut folders = history::luna_folders(&self.luna_logs);
        folders.retain(|folder| {
            let mut servers = self.sessions.iter().map(|session| &session.server);
            chosen == Some(&folder.id) || !servers.any(|server| server.id == folder.id || server.luna_logs.as_ref() == Some(&folder.id))
        });
        folders
    }

    fn submit_form(&mut self) -> Task<Message> {
        let Some(form) = &mut self.form else { return Task::none() };
        let Some(Draft { server: mut new, rules, no_motd, .. }) = form.finish() else { return Task::none() };
        self.form = None;
        self.set_rules(&Scope::Server(new.id.clone()), rules);
        let mut problem = self.error.take();
        if no_motd {
            self.set_client(Client { motd: Motd::Never, ..self.client.clone() });
            problem = problem.or(self.error.take());
        }

        if let Some(index) = self.sessions.iter().position(|session| session.server.id == new.id) {
            let session = &mut self.sessions[index];
            // These may have changed while the window was open.
            new.channels = session.server.channels.clone();
            new.motd_seen = session.server.motd_seen;
            new.private = session.server.private.clone();
            let old = std::mem::replace(&mut session.server, new);
            session.refresh();
            session.show_faces(&self.client, &self.shared);
            if session.server.luna_logs != old.luna_logs {
                let history = self.history(&self.sessions[index].server);
                self.sessions[index].model.set_history(history);
            }
            if self.sessions[index].server.names != old.names {
                self.ask_names(index, None);
            }
            // A new address or nick takes effect at once, unless the user disconnected.
            let session = &self.sessions[index];
            if session.wanted && (session.connection.is_none() || !session.server.same_connection(&old)) {
                self.connect(index);
            }
            self.select(index);
        } else {
            self.sessions.push(self.session(new));
            self.select(self.sessions.len() - 1);
            self.connect(self.active);
        }
        self.save_servers();
        self.error = problem.or(self.error.take());
        show_newest()
    }

    fn submit_prompt(&mut self) -> Task<Message> {
        let Some(prompt) = &self.prompt else { return Task::none() };
        let name = prompt.name.trim();
        if name.is_empty() || name.contains([' ', ',']) {
            return Task::none();
        }
        let session = &mut self.sessions[self.active];
        if prompt.channel {
            let name = if is_channel(name) { name.to_string() } else { format!("#{name}") };
            // The channel opens once the server confirms.
            if !session.join(&name, None) {
                return Task::none();
            }
            if prompt.temporary && !session.joined().any(|channel| channel.eq_ignore_ascii_case(&name)) {
                session.temporary.push(name);
            }
        } else {
            session.model.open(name);
        }
        self.prompt = None;
        show_newest()
    }

    /// Leaves a channel or closes a private conversation.
    pub fn leave(&mut self, name: &str) {
        let session = &mut self.sessions[self.active];
        session.model.close(name);
        if is_channel(name) {
            session.forget(name);
            if let Some(sender) = &session.sender {
                let _ = sender.send_part(name);
            }
            self.save_servers();
        }
    }

    /// Scrolls a conversation that was just opened.
    pub fn show_opened(&mut self) -> Task<Message> {
        self.arrange();
        // The list tells when it is at the end again.
        let next = self.next_number();
        let tile = self.tiles.current_mut();
        tile.away = tile.away.map(|_| next);
        if self.client.scroll_to_new {
            Task::batch([show_newest(), show_mark(NEW_ID, 0.0)])
        } else {
            show_newest()
        }
    }

    /// The message of the day was read. Returns whether it was open.
    fn close_motd(&mut self) -> bool {
        let Some(session) = self.sessions.get_mut(self.active).filter(|session| session.motd_due) else { return false };
        session.motd_due = false;
        session.server.motd_seen = Some(session.model.motd_fingerprint());
        self.save_servers();
        true
    }
}
