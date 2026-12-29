//! The window that adds or edits a server, after `edit-server-modal.tsx` and `custom-commands-fields.tsx`.

use iced::widget::{column, text_editor};

use super::*;
use crate::commands::Step;
use crate::form::{Edit, Form, Tab, Text};

/// Name and icon of the tabs, in order.
const TABS: [(Tab, Both, &[u8]); 5] = [
    (Tab::Connection, Both("Connection", "Połączenie"), SERVERS),
    (Tab::Behavior, Both("Behavior", "Zachowanie"), ZAP),
    (Tab::Chat, Both("Chat and display", "Czat i wyświetlanie"), MESSAGE),
    (Tab::Notifications, Both("Notifications", "Powiadomienia"), BELL),
    (Tab::Commands, Both("Custom commands", "Własne komendy"), COMMAND),
];

const LOGO: Both = Both("Logo", "Logo");
const NAME: Both = Both("Server name", "Nazwa serwera");
const HOST: Both = Both("Host / address", "Host / adres");
const PORT: Both = Both("Port", "Port");
const PASSWORD: Both = Both("Password (optional)", "Hasło (opcjonalnie)");
const USERNAME: Both = Both("Username (optional)", "Nazwa użytkownika (opcjonalnie)");
const REAL_NAME: Both = Both("Real name (optional)", "Prawdziwe imię (opcjonalnie)");
const NICKS: Both = Both("Nicknames", "Nicki");
const TLS: Both = Both("Use TLS / SSL", "Użyj TLS / SSL");
const HISTORY: Both = Both("Older history from Luna (optional)", "Starsza historia z Luny (opcjonalnie)");
const CONNECT: Both = Both("Auto-connect on startup", "Łącz automatycznie przy starcie");
const RECONNECT: Both = Both("Auto-reconnect on disconnect", "Łącz ponownie po rozłączeniu");
const ZNC: Both = Both("Parse legacy ZNC timestamps", "Odczytuj stare znaczniki czasu ZNC");
const STARTUP: Both = Both("Commands on connect", "Komendy na start");

/// What the search field finds, and where it is.
const SEARCH: [(Both, Tab); 18] = [
    (LOGO, Tab::Connection),
    (NAME, Tab::Connection),
    (HOST, Tab::Connection),
    (PORT, Tab::Connection),
    (PASSWORD, Tab::Connection),
    (USERNAME, Tab::Connection),
    (REAL_NAME, Tab::Connection),
    (NICKS, Tab::Connection),
    (TLS, Tab::Connection),
    (CONNECT, Tab::Behavior),
    (RECONNECT, Tab::Behavior),
    (ZNC, Tab::Behavior),
    (STARTUP, Tab::Behavior),
    (MOTD_TITLE, Tab::Chat),
    (NAMES_TITLE, Tab::Chat),
    (FOLD_TITLE, Tab::Chat),
    (Both("Notifications", "Powiadomienia"), Tab::Notifications),
    (Both("Custom commands", "Własne komendy"), Tab::Commands),
];

fn edit(edit: Edit) -> Message {
    Message::Form(edit)
}

fn input<'a>(hint: &str, value: &str, name: Text) -> text_input::TextInput<'a, Message> {
    field(hint, value).font(if value.is_empty() { MEDIUM } else { SEMIBOLD }).on_input(move |value| edit(Edit::Text(name, value))).on_submit(Message::Save)
}

fn heading<'a>(label: &str) -> text::Text<'a> {
    text(label.to_uppercase()).size(12).font(BOLD).color(ZINC_300)
}

fn labelled<'a>(label: Both, content: impl Into<Element<'a, Message>>) -> iced::widget::Column<'a, Message> {
    column![heading(label.get()), content.into()].spacing(8)
}

fn small(label: &str) -> text::Text<'_> {
    text(label).size(12).color(ZINC_400).wrapping(WRAP)
}

/// A button that is only an icon.
fn action<'a>(image: &'static [u8], label: &'a str, message: Option<Message>) -> Element<'a, Message> {
    let color = if message.is_some() { ZINC_400 } else { ZINC_600 };
    tooltip(button(icon(image, 16.0, color)).padding(4).style(flat(None, 4.0)).on_press_maybe(message), tip_box(label), tooltip::Position::Left).into()
}

impl Form {
    pub fn view<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let (title, about, save) = if self.is_new {
            (
                t("Add IRC server", "Dodaj serwer IRC"),
                t("Configure host, port, and nickname to connect to your IRC server.", "Skonfiguruj host, port i nick, aby połączyć się z serwerem IRC."),
                t("Connect & add", "Połącz i dodaj"),
            )
        } else {
            (
                t("Edit server settings", "Edytuj ustawienia serwera"),
                t("Update connection parameters and configuration for your IRC server.", "Zaktualizuj parametry połączenia i konfigurację serwera IRC."),
                t("Save changes", "Zapisz zmiany"),
            )
        };
        let can_cancel = !app.sessions.is_empty();
        let top = column![
            text(title).size(24).font(BOLD).color(ZINC_100),
            text(about).color(ZINC_400).wrapping(WRAP),
            space().height(8),
            field(t("Search settings", "Szukaj w ustawieniach"), &self.query).padding(9).on_input(|query| edit(Edit::Query(query))),
        ];
        let mut top = stack![container(top.spacing(4).align_x(Center)).padding(padding::all(24).bottom(20))];
        if can_cancel {
            let close = button(icon(X, 16.0, ZINC_400)).padding(6).style(flat(None, 6.0)).on_press(Message::Cancel);
            top = top.push(container(close).align_right(Fill).padding(12));
        }

        let searching = !self.query.trim().is_empty();
        let tabs = column(TABS.map(|(tab, label, image)| {
            let selected = tab == self.tab && !searching;
            let color = if selected { color!(0xa5b4fc) } else { ZINC_300 };
            let content = row![icon(image, 16.0, color), text(label.get()).font(SEMIBOLD).color(color)].spacing(10).align_y(Center);
            button(content).width(Fill).padding([8, 12]).style(flat(selected.then_some(INDIGO.scale_alpha(0.2)), 6.0)).on_press(edit(Edit::Tab(tab))).into()
        }));
        let tabs = container(tabs.spacing(4)).padding(12).width(208).height(Fill).style(|_| container::background(SIDE));

        let content = match self.tab {
            _ if searching => self.found(),
            Tab::Connection => self.connection(),
            Tab::Behavior => self.behavior(),
            Tab::Chat => self.chat(app),
            Tab::Notifications => {
                let title = row![icon(BELL, 16.0, ZINC_200), text(t("Server notification overrides", "Nadpisania powiadomień serwera")).size(13).font(BOLD).color(ZINC_100)];
                let rules = rules(self.draft.rules, Some(app.alerts.effective(&Scope::All)), true, true);
                setting(column![title.spacing(8).align_y(Center), small(FROM_CLIENT.get()), rules].spacing(12)).into()
            }
            Tab::Commands => self.commands(),
        };

        let error = text(self.error.as_deref().unwrap_or_default()).size(12).color(ROSE).wrapping(WRAP);
        let cancel = button(text(t("Cancel", "Anuluj")).font(SEMIBOLD).color(ZINC_300)).padding([10, 16]).style(flat(None, 6.0)).on_press(Message::Cancel);
        let save = button(text(save).font(SEMIBOLD)).padding([10, 24]).style(filled(color!(0x4f46e5), Color::WHITE)).on_press(Message::Save);
        let bottom = row![container(error).width(Fill)].push(can_cancel.then_some(cancel)).push(save).spacing(8).align_y(Center);
        let bottom = container(bottom).padding([16, 24]).style(|_| container::background(SIDE).border(border::rounded(border::bottom(11))));

        let line = || bar(Fill, 1, BORDER, border::radius(0));
        let middle = row![tabs, bar(1, Fill, BORDER, border::radius(0)), scroll(container(content).padding([16, 24])).height(Fill)];
        column![top, line(), middle.height(Fill), line(), bottom].into()
    }

    /// Asks what to do with the changes.
    pub fn unsaved(&self) -> Element<'_, Message> {
        let question = t("Save the changes to this server before closing?", "Zapisać zmiany w ustawieniach serwera przed zamknięciem?");
        column![
            text(t("Unsaved changes", "Niezapisane zmiany")).size(20).font(BOLD).color(ZINC_100).width(Fill).align_x(Center),
            text(question).color(ZINC_400).wrapping(WRAP).width(Fill).align_x(Center),
            row![
                space().width(Fill),
                cancel(),
                secondary(t("Discard changes", "Odrzuć zmiany")).on_press(Message::Discard),
                primary(t("Save changes", "Zapisz zmiany")).on_press(Message::Save),
            ]
            .spacing(8),
        ]
        .spacing(16)
        .width(420)
        .into()
    }

    fn found(&self) -> Element<'_, Message> {
        let query = self.query.trim().to_lowercase();
        let mut list = column![].spacing(8);
        let mut is_empty = true;
        for (label, tab) in SEARCH.iter().filter(|(label, _)| label.get().to_lowercase().contains(&query)) {
            is_empty = false;
            let place = TABS.iter().find(|(id, ..)| id == tab).map_or("", |(_, label, _)| label.get());
            let content = row![text(label.get()).font(MEDIUM).color(ZINC_100).width(Fill), text(place).size(12).color(ZINC_400)].align_y(Center);
            list = list.push(button(content).width(Fill).padding([10, 12]).style(outlined).on_press(edit(Edit::Tab(*tab))));
        }
        if is_empty {
            let none = format!("{} \"{}\".", t("No settings match", "Brak ustawień pasujących do"), self.query.trim());
            list = list.push(container(text(none).color(ZINC_400).wrapping(WRAP)).center_x(Fill).padding([32, 0]));
        }
        list.into()
    }

    fn connection(&self) -> Element<'_, Message> {
        let server = &self.draft.server;
        let logo: Element<'_, Message> = match &self.logo {
            Some(logo) => Show(logo).into(),
            None => container(icon(SERVERS, 28.0, ZINC_400)).center(64).style(|_| container::background(ROUND).border(border::rounded(16))).into(),
        };
        let choose = row![icon(IMAGE_PLUS, 16.0, ZINC_100), text(t("Choose image", "Wybierz obraz")).font(SEMIBOLD)].spacing(6).align_y(Center);
        let choose = button(choose).padding([8, 12]).style(filled(color!(0x292524), ZINC_100)).on_press(Message::ChooseLogo);
        let remove = button(row![icon(X, 16.0, ZINC_300), text(t("Remove", "Usuń")).font(MEDIUM).color(ZINC_300)].spacing(6).align_y(Center));
        let remove = remove.padding([8, 12]).style(flat(None, 6.0)).on_press(edit(Edit::RemoveLogo));
        let choose = row![choose].push(server.logo.is_some().then_some(remove)).spacing(8);
        let logo = row![logo, column![choose, small(t("Stored on this device only.", "Zapisywane tylko na tym urządzeniu."))].spacing(6)].spacing(16).align_y(Center);

        let add = action(PLUS, t("Add a nickname", "Dodaj nick"), Some(edit(Edit::AddNick)));
        let mut nicks = column![row![container(heading(NICKS.get())).width(Fill), add].align_y(Center), input("User", &server.nick, Text::Nick)].spacing(6);
        for (index, nick) in server.other_nicks.iter().enumerate() {
            let remove = action(TRASH, t("Remove", "Usuń"), Some(edit(Edit::RemoveNick(index))));
            nicks = nicks.push(row![input(t("Fallback nick", "Zapasowy nick"), nick, Text::OtherNick(index)), remove].spacing(8).align_y(Center));
        }

        let mut form = column![
            labelled(LOGO, logo),
            labelled(NAME, input(t("e.g. Local Ergo or Libera Chat", "np. Local Ergo lub Libera Chat"), &server.name, Text::Name)),
            row![
                labelled(HOST, input("127.0.0.1", &server.host, Text::Host)).width(FillPortion(2)),
                labelled(PORT, input("6667", &self.draft.port, Text::Port)).width(FillPortion(1)),
            ]
            .spacing(14),
            labelled(PASSWORD, input(t("Optional", "Opcjonalnie"), &server.password, Text::Password).secure(true))
                .push(small(t("The password is saved unencrypted on this computer.", "Hasło jest zapisywane na tym komputerze bez szyfrowania."))),
            labelled(USERNAME, input(t("Ident (defaults to primary nickname)", "Ident (domyślnie główny nick)"), &server.username, Text::Username)),
            labelled(REAL_NAME, input(t("e.g. John Doe", "np. Jan Kowalski"), &server.real_name, Text::RealName)),
            nicks,
            switch(
                TLS.get(),
                t("Encrypt connection via TLS/SSL (default port 6697)", "Szyfruj połączenie przez TLS/SSL (domyślny port 6697)"),
                server.tls,
                |tls| edit(Edit::Tls(tls)),
            ),
        ]
        .spacing(16);
        if !self.folders.is_empty() {
            let none = (None, t("None", "Brak").to_string());
            let folders = std::iter::once(none).chain(self.folders.iter().map(|folder| (Some(folder.id.clone()), folder.to_string()))).collect();
            form = form.push(labelled(HISTORY, pick(folders, &server.luna_logs, |folder| edit(Edit::Folder(folder))).width(Fill)));
        }
        form.into()
    }

    fn behavior(&self) -> Element<'_, Message> {
        let server = &self.draft.server;
        let editor = text_editor(&self.startup)
            .placeholder(t("/msg NickServ IDENTIFY password", "/msg NickServ IDENTIFY hasło"))
            .on_action(|action| edit(Edit::Startup(action)))
            .font(Font::MONOSPACE)
            .size(12)
            .padding(10)
            .height(90)
            .style(|_, status| {
                let focused = matches!(status, text_editor::Status::Focused { .. });
                text_editor::Style {
                    background: color!(0x0c0a09).into(),
                    border: border::rounded(6).width(1).color(if focused { INDIGO } else { ZINC_700 }),
                    placeholder: ZINC_400,
                    value: ZINC_100,
                    selection: INDIGO.scale_alpha(0.6),
                }
            });
        let startup = column![
            text(STARTUP.get()).font(SEMIBOLD).color(ZINC_200),
            small(t(
                "One per line, run after connecting and before the channels are joined: /msg NickServ IDENTIFY password, /mode MyNick +x, /wait 2 (pause in seconds). Lines starting with ; are ignored. Saved in plain text, like the server password.",
                "Po jednej w linii, wykonywane po połączeniu i przed wejściem na kanały: /msg NickServ IDENTIFY hasło, /mode MójNick +x, /wait 2 (pauza w sekundach). Linie zaczynające się od ; są pomijane. Zapisane jawnym tekstem, tak jak hasło serwera.",
            )),
            editor,
        ];
        column![
            switch(
                CONNECT.get(),
                t("Automatically connect to this server when application starts", "Automatycznie łącz z tym serwerem po uruchomieniu aplikacji"),
                server.connect,
                |value| edit(Edit::Connect(value)),
            ),
            switch(
                RECONNECT.get(),
                t("Automatically attempt to reconnect if connection drops", "Automatycznie próbuj ponownie się połączyć, gdy połączenie zostanie zerwane"),
                server.reconnect,
                |value| edit(Edit::Reconnect(value)),
            ),
            switch(
                ZNC.get(),
                t(
                    "Extract timestamps formatted as [HH:MM:SS] from older bouncers without IRCv3 server-time support",
                    "Wyciągaj znaczniki czasu w formacie [HH:MM:SS] ze starszych bouncerów bez wsparcia IRCv3 server-time",
                ),
                server.znc_times,
                |value| edit(Edit::ZncTimes(value)),
            ),
            setting(startup.spacing(8)),
        ]
        .spacing(16)
        .into()
    }

    fn chat(&self, app: &App) -> Element<'_, Message> {
        let server = &self.draft.server;
        let from_app = |value| default_label(&format!("{}: {value}", t("app setting", "ustawienie aplikacji")));
        let motd = pick(motd_choices(app.client.motd), &(server.motd, self.draft.no_motd), |(motd, nowhere)| edit(Edit::Motd(motd, nowhere)));
        let names = [Names::Nick, Names::RealName, Names::Username].map(|names| (Some(names), names_label(names).to_string()));
        let names = std::iter::once((None, from_app(names_label(app.client.names)))).chain(names).collect();
        let fold = vec![
            (None, from_app(fold_label(app.client.fold_images))),
            (Some(false), t("Always expanded", "Zawsze rozwinięte").to_string()),
            (Some(true), t("Always collapsed", "Zawsze zwinięte").to_string()),
        ];
        column![
            card_with(
                SCROLL,
                MOTD_TITLE.get(),
                t("Configure when to automatically display this server's MOTD on connect or join.", "Ustaw, kiedy automatycznie pokazywać MOTD tego serwera przy połączeniu lub dołączeniu."),
                motd.width(Fill),
            ),
            card_with(
                SPARKLES,
                NAMES_TITLE.get(),
                t("Select how member names are displayed for this server.", "Wybierz, jak wyświetlać nazwy członków na tym serwerze."),
                pick(names, &server.names, |names| edit(Edit::Names(names))).width(Fill),
            ),
            card_with(
                EYE_OFF,
                FOLD_TITLE.get(),
                t("Choose default collapse state for image attachments and previews on this server.", "Wybierz domyślny stan zwinięcia załączników i podglądów obrazów na tym serwerze."),
                pick(fold, &server.fold_images, |fold| edit(Edit::FoldImages(fold))).width(Fill),
            ),
        ]
        .spacing(16)
        .into()
    }

    fn commands(&self) -> Element<'_, Message> {
        let load = row![icon(FILE_JSON, 14.0, ZINC_400), text(t("Load from JSON", "Wczytaj z JSON")).size(12).font(SEMIBOLD).color(ZINC_400)].spacing(4).align_y(Center);
        let load = button(load).padding(4).style(flat(None, 4.0)).on_press(Message::ChooseCommands);
        let add = action(PLUS, t("Add a command", "Dodaj komendę"), Some(edit(Edit::AddCommand)));
        let mut list = column![
            row![container(heading(t("Custom commands", "Własne komendy"))).width(Fill), load, add].spacing(4).align_y(Center),
            small(t(
                "Map a slash command to chat text. Arguments are appended automatically. Optional description and suggestions appear in autocomplete. You can also load commands from a JSON file.",
                "Przypisz komendę ukośnikową do tekstu czatu. Argumenty są dodawane automatycznie. Opcjonalny opis i sugestie pojawiają się w podpowiedziach. Komendy możesz też wczytać z pliku JSON.",
            )),
            small(t(
                "Steps run in order. Use $1, $2… for single words typed after the command and $* for everything.",
                "Kroki wykonują się po kolei. $1, $2… to pojedyncze słowa wpisane po komendzie, a $* to wszystko.",
            )),
        ]
        .spacing(8);
        if self.draft.server.commands.is_empty() {
            let none = t("No custom commands. Click + to add one, or load a JSON file.", "Brak własnych komend. Kliknij +, aby dodać, lub wczytaj plik JSON.");
            list = list.push(text(none).size(12).font(ITALIC).color(ZINC_500));
        }
        for index in 0..self.draft.server.commands.len() {
            list = list.push(self.command(index));
        }
        list.into()
    }

    fn command(&self, index: usize) -> Element<'_, Message> {
        let command = &self.draft.server.commands[index];
        let tiny = |label: &str| text(label.to_uppercase()).size(10).font(MEDIUM).color(ZINC_500);
        let name = stack![
            input(t("command", "komenda"), &command.trigger, Text::Trigger(index)).padding(padding::all(10).left(24)),
            container(text("/").color(ZINC_400)).padding(padding::left(12)).center_y(Fill),
        ];
        let remove = action(TRASH, t("Remove command", "Usuń komendę"), Some(edit(Edit::RemoveCommand(index))));
        let mut content = column![tiny(t("Slash command", "Komenda ukośnikowa")), row![name, remove].spacing(8).align_y(Center)].spacing(8);

        for (number, step) in command.steps.iter().enumerate() {
            let place = Text::Step(index, number);
            let (image, kind, fields): (_, _, Element<'_, Message>) = match step {
                Step::Message { text } => (MESSAGE, SEND, input(t("Message, e.g. Hello $1!", "Wiadomość, np. Cześć $1!"), text, place).into()),
                Step::Mention { target, text } => {
                    let target = input(t("Nick or $1", "Nick lub $1"), target, Text::Target(index, number)).width(144);
                    (AT, MENTION, row![target, input(t("Optional text after the mention", "Opcjonalny tekst po oznaczeniu"), text, place)].spacing(8).into())
                }
                Step::OpenUrl { url } => (EXTERNAL, OPEN, input(t("https://example.com/search?q=$*", "https://example.com/szukaj?q=$*"), url, place).into()),
            };
            let mark = container(icon(image, 16.0, color!(0xa5b4fc))).center(36).style(|_| container::background(INDIGO.scale_alpha(0.12)).border(border::rounded(6)));
            let remove = (command.steps.len() > 1).then(|| edit(Edit::RemoveStep(index, number)));
            let remove = action(X, t("Remove step", "Usuń krok"), remove);
            content = content.push(row![tooltip(mark, tip_box(kind.get()), tooltip::Position::Top), fields, remove].spacing(8).align_y(Center));
        }

        let text_step = || Step::Message { text: String::new() };
        let steps = [
            (MESSAGE, SEND, text_step()),
            (AT, MENTION, Step::Mention { target: String::new(), text: String::new() }),
            (EXTERNAL, OPEN, Step::OpenUrl { url: String::new() }),
        ];
        let add = steps.map(|(image, label, step)| {
            let content = row![icon(image, 12.0, ZINC_300), text(label.get()).size(11).font(MEDIUM)].spacing(4).align_y(Center);
            button(content).padding([4, 8]).style(outlined).on_press(edit(Edit::AddStep(index, step))).into()
        });
        let add = row![text(t("Add step:", "Dodaj krok:")).size(11).color(ZINC_400)].extend(add);
        content = content.push(add.spacing(6).align_y(Center).wrap());

        let unfolded = self.unfolded.contains(&index);
        let details = row![
            icon(if unfolded { CHEVRON_DOWN } else { CHEVRON_RIGHT }, 12.0, ZINC_400),
            text(t("Description and suggestions", "Opis i podpowiedzi")).size(11).font(SEMIBOLD).color(ZINC_400),
        ];
        content = content.push(button(details.spacing(4).align_y(Center)).padding([2, 4]).style(flat(None, 4.0)).on_press(edit(Edit::Details(index))));
        if unfolded {
            content = content
                .push(tiny(t("Description", "Opis")))
                .push(input(t("Short description shown in autocomplete", "Krótki opis pokazywany w podpowiedziach"), &command.description, Text::Description(index)))
                .push(tiny(t("Suggestions", "Sugestie")))
                .push(input(t("option1, option2, option3", "opcja1, opcja2, opcja3"), &command.suggestions, Text::Suggestions(index)))
                .push(small(t("Comma-separated arguments shown in autocomplete", "Argumenty oddzielone przecinkami, pokazywane w podpowiedziach")).size(11));
        }
        setting(content).into()
    }
}

const SEND: Both = Both("Send message", "Wyślij wiadomość");
const MENTION: Both = Both("Mention someone", "Oznacz osobę");
const OPEN: Both = Both("Open link in browser", "Otwórz link w przeglądarce");
