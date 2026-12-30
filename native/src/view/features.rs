//! The window with what only Lunas do, after `luna-modal.tsx` and `extensions-settings.tsx`, and the windows of extensions.

use iced::widget::{column, text_editor};
use serde_json::Value;

use super::form::{beside, small, tabbed};
use super::*;
use crate::extensions::{self, network, store, Dialog, Field, Kind as SettingKind, Manifest, Text, FIELD_ID};
use crate::features::Forward;
pub use crate::features::{Do, Tab};

pub const TITLE: Both = Both("Luna features", "Funkcje Luna");
const TABS: [(Tab, Both, &[u8]); 4] = [
    (Tab::Settings, Both("Settings", "Ustawienia"), SETTINGS),
    (Tab::Peers, Both("Detected Lunas", "Wykryte Luny"), USERS),
    (Tab::Extensions, Both("Extensions", "Rozszerzenia"), PUZZLE),
    (Tab::Log, Both("Log", "Log"), SCROLL),
];
const SENT: Color = color!(0x7dd3fc);
const RECEIVED: Color = color!(0x6ee7b7);

fn act(action: Do) -> Message {
    Message::Feature(action)
}

fn ext(action: extensions::Do) -> Message {
    Message::Extension(action)
}

/// A small button with an icon.
fn tool<'a>(image: &'static [u8], label: &'a str, message: Option<Message>) -> Element<'a, Message> {
    let color = if message.is_some() { colors().body } else { colors().faint };
    let content = row![icon(image, 14.0, color), text(label).size(12).font(MEDIUM).color(color)].spacing(6).align_y(Center);
    button(content).padding([6, 10]).style(outlined).on_press_maybe(message).into()
}

fn heading(label: &str) -> text::Text<'_> {
    text(label).font(SEMIBOLD).color(colors().title)
}

pub(super) fn problem<'a>(error: &'a str) -> Element<'a, Message> {
    text(error).size(12).color(ROSE).wrapping(WRAP).into()
}

fn option<'a>(
    image: &'static [u8],
    label: &'a str,
    about: &'a str,
    value: bool,
    message: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    let texts = column![text(label).font(SEMIBOLD).color(colors().strong).wrapping(WRAP), small(about)].spacing(2).width(Fill);
    setting(row![icon(image, 16.0, INDIGO), texts, toggle(value, message)].spacing(12).align_y(Center)).into()
}

impl App {
    pub(super) fn features(&self, tab: Tab) -> Element<'_, Message> {
        let title = row![icon(ORBIT, 22.0, INDIGO), text(TITLE.get()).size(24).font(BOLD).color(colors().title)].spacing(8).align_y(Center);
        let about = text(t(
            "Features specific to Luna: what Lunas send to each other (none of it shows up in a channel), and extensions.",
            "Funkcje właściwe dla Luny: co Luny wysyłają do siebie (na kanale nic z tego nie widać) oraz rozszerzenia.",
        ));
        let top = container(column![title, about.color(colors().muted).wrapping(WRAP)].spacing(4).align_x(Center))
            .center_x(Fill)
            .padding(padding::all(24).bottom(20));
        let close = button(icon(X, 16.0, colors().muted)).padding(6).style(flat(None, 6.0)).on_press(Message::Cancel);
        let top = stack![top, container(close).align_right(Fill).padding(12)];
        let peers: usize = self.sessions.iter().map(|session| session.luna.peers.len()).sum();
        let tabs = TABS.iter().map(move |(id, label, image)| {
            let label = if *id == Tab::Peers && peers > 0 { format!("{} ({peers})", label.get()) } else { label.get().to_string() };
            (label, *image, *id == tab, act(Do::Open(*id)))
        });
        let content = match tab {
            Tab::Settings => tabbed(tabs, self.luna_settings()),
            Tab::Peers => tabbed(tabs, self.peers()),
            Tab::Extensions => tabbed(tabs, self.extension_list()),
            Tab::Log => beside(tabs, self.luna_log()),
        };
        column![top, bar(Fill, 1, colors().edge, border::radius(0)), content].into()
    }

    fn luna_settings(&self) -> Element<'_, Message> {
        let client = &self.client;
        let mut content = column![].push(self.error.as_deref().map(problem)).spacing(12);
        content = content
            .push(option(
                ORBIT,
                t("Announce Luna to other Luna clients", "Ogłaszaj Lunę innym klientom Luna"),
                t(
                    "Tells other Lunas that you run Luna (hidden, not a chat line) and notes who answers. Avatars and reactions only go to Lunas that said hello. Shows “Luna <version>” on a user's card. Turn off to stay invisible; Luna-only features then stop working.",
                    "Daje znać innym Lunom, że używasz Luny (w ukryciu, nie na czacie) i zapamiętuje, kto odpowie. Awatary i reakcje trafiają tylko do Lun, które się przywitały. Pokazuje „Luna <wersja>” na karcie użytkownika. Wyłącz, żeby pozostać niewidocznym; funkcje tylko dla Luny przestaną wtedy działać.",
                ),
                client.announce,
                |on| act(Do::Announce(on)),
            ))
            .push(option(
                USERS,
                t("Avatars between Luna clients", "Awatary między klientami Luna"),
                t(
                    "Shows small avatars of Luna users and shares yours. They travel in short private messages and are stored only on each client. Also enable it per server below.",
                    "Pokazuje małe awatary użytkowników Luny i udostępnia Twój. Idą w krótkich prywatnych wiadomościach i są zapisane tylko u każdego klienta. Włącz je też dla serwera poniżej.",
                ),
                client.avatars,
                |on| act(Do::Avatars(on)),
            ))
            .push(option(
                FORWARD,
                t("Forward to channel", "Przekaż na kanał"),
                t(
                    "Adds an arrow next to “Reply” on every message: pick a channel on the same server and the message is sent there with its author and source channel.",
                    "Dodaje przy każdej wiadomości strzałkę obok „Odpowiedz”: wybierasz kanał na tym samym serwerze, a wiadomość jest tam wysyłana z autorem i kanałem źródłowym.",
                ),
                client.forward,
                |on| act(Do::Forwarding(on)),
            ));
        if !client.avatars {
            return content.into();
        }
        content = content.push(heading(t("Avatars per server", "Awatary na serwerach")));
        if !client.announce {
            let warning = t(
                "Turn on announcing above, otherwise nobody can find out who is a Luna.",
                "Włącz powyżej ogłaszanie, inaczej nikt nie dowie się, kto jest Luną.",
            );
            content = content.push(text(warning).size(12).color(colors().warning).wrapping(WRAP));
        }
        for session in &self.sessions {
            let server = &session.server;
            let id = &server.id;
            let texts = column![
                heading(server.title()),
                small(t(
                    "Show avatars of Lunas on this server and share yours.",
                    "Pokazuj awatary Lun na tym serwerze i udostępniaj swój."
                ))
            ]
            .spacing(2)
            .width(Fill);
            let mut card =
                column![row![texts, toggle(server.avatars, move |on| act(Do::ServerAvatars(id.clone(), on)))].spacing(12).align_y(Center)]
                    .spacing(12);
            if server.avatars {
                let choose = tool(IMAGE_PLUS, t("Choose image", "Wybierz obrazek"), Some(act(Do::ChooseFace(id.clone()))));
                let remove = session.own_face.is_some().then(|| tool(TRASH, t("Remove", "Usuń"), Some(act(Do::RemoveFace(id.clone())))));
                card = card.push(
                    row![avatar(&session.model.nick, 48.0, session.own_face.as_ref()), choose].push(remove).spacing(10).align_y(Center),
                );
            }
            content = content.push(setting(card));
        }
        content.into()
    }

    fn peers(&self) -> Element<'_, Message> {
        let mut content = column![small(t(
            "Users who sent a Luna hello this session. Only these are ever sent Luna messages.",
            "Użytkownicy, którzy w tej sesji wysłali powitanie Luny. Tylko do nich wysyłane są wiadomości Luny.",
        ))]
        .spacing(8);
        let mut is_empty = true;
        for session in &self.sessions {
            for peer in session.luna.peers.values() {
                is_empty = false;
                let place = format!("{} · Luna {}", session.server.title(), peer.version);
                let chips = peer.features.iter().map(|feature| {
                    let label = match feature.as_str() {
                        "react" => t("reactions", "reakcje"),
                        "avatar" => t("avatars", "awatary"),
                        other => other,
                    };
                    container(text(label).size(11).color(colors().link))
                        .padding([2, 6])
                        .style(|_| container::background(INDIGO.scale_alpha(0.15)).border(border::rounded(4)))
                        .into()
                });
                let texts = column![heading(&peer.nick), text(place).size(12).color(colors().muted)].spacing(2).width(Fill);
                let entry =
                    row![avatar(&peer.nick, 32.0, session.face(&peer.nick)), texts, row(chips).spacing(4)].spacing(12).align_y(Center);
                content = content.push(setting(entry).padding([8, 12]));
            }
        }
        if is_empty {
            let nobody = t(
                "No other Luna seen yet. They appear when someone with Luna joins or speaks in a channel you are in.",
                "Nie widziano jeszcze innej Luny. Pojawią się, gdy ktoś z Luną wejdzie albo napisze na kanale, na którym jesteś.",
            );
            content = content.push(container(text(nobody).color(colors().muted).wrapping(WRAP).align_x(Center)).center_x(Fill).padding(24));
        }
        content.into()
    }

    fn luna_log(&self) -> Element<'_, Message> {
        let name = |id: &str| {
            self.sessions
                .iter()
                .find(|session| session.server.id == id)
                .map_or(id.to_string(), |session| session.server.title().to_string())
        };
        let lines = self.shared.log.iter().map(|entry| {
            let (time, line) = entry.show(false);
            let server = if self.sessions.len() > 1 { format!("[{}] ", name(&entry.server)) } else { String::new() };
            let color = if entry.sent { SENT } else { RECEIVED };
            let line = text(format!("{server}{line}")).size(11).font(Font::MONOSPACE).color(color).wrapping(WRAP).width(Fill);
            row![text(time).size(11).font(Font::MONOSPACE).color(color!(0x71717a)), line].spacing(8).into()
        });
        let empty = self.shared.log.is_empty().then(|| {
            let empty =
                t("Nothing yet. Hellos and avatar transfers appear here.", "Na razie nic. Tu pojawią się powitania i transfery awatarów.");
            container(text(empty).color(color!(0x71717a))).center_x(Fill).padding(16)
        });
        let list = scroll(column(lines).push(empty).spacing(4).padding(10).width(Fill)).anchor_bottom().height(Fill);
        let list = container(list).height(Fill).style(|_| container::background(color!(0x09090b)).border(border::rounded(6)));
        let note = small(t(
            "Sent (>>) and received (<<) this session. Long lines are cut on screen, Copy keeps them whole.",
            "Wysłane (>>) i odebrane (<<) w tej sesji. Długie linie są ucięte na ekranie, Kopiuj zachowuje je w całości.",
        ));
        let has_lines = !self.shared.log.is_empty();
        let copy = tool(COPY, t("Copy", "Kopiuj"), has_lines.then(|| act(Do::CopyLog)));
        let clear = tool(TRASH, t("Clear", "Wyczyść"), has_lines.then(|| act(Do::ClearLog)));
        container(column![list, row![note.width(Fill), copy, clear].spacing(8).align_y(Center)].spacing(10)).padding([16, 24]).into()
    }

    fn extension_list(&self) -> Element<'_, Message> {
        let all = &self.extensions;
        let intro = t(
            "A .js file that adds commands to Luna. It can't see your chats or passwords, and it only reaches the servers you approve when you install it.",
            "Plik .js, który dodaje do Luny komendy. Nie widzi Twoich czatów ani haseł i łączy się tylko z serwerami, które zatwierdzisz przy instalacji.",
        );
        let mut content = column![
            small(intro),
            text(t("Only install extensions from a source you trust.", "Instaluj rozszerzenia tylko z zaufanego źródła."))
                .size(12)
                .color(colors().warning)
        ]
        .push(all.error.as_deref().map(problem))
        .spacing(12);
        content = content.push(
            row![
                heading(t("Installed", "Zainstalowane")).width(Fill),
                tool(PLUS, t("Add from file…", "Dodaj z pliku…"), Some(ext(extensions::Do::Add)))
            ]
            .align_y(Center),
        );
        if all.installed.is_empty() {
            content = content.push(small(t("No extensions installed.", "Brak zainstalowanych rozszerzeń.")));
        }
        for manifest in &all.installed {
            content = content.push(self.installed(manifest));
        }
        content.push(self.store()).into()
    }

    fn installed<'a>(&'a self, manifest: &'a Manifest) -> Element<'a, Message> {
        let all = &self.extensions;
        let id = &manifest.id;
        let mut card =
            column![row![described(manifest), toggle(all.is_enabled(id), move |on| ext(extensions::Do::Enable(id.clone(), on)))]
                .spacing(12)
                .align_y(Center)]
            .spacing(10);
        card = card.push(all.problems.get(id).map(|error| problem(error)));
        for setting in &manifest.settings {
            let key = &setting.key;
            let label = if setting.label.is_empty() { key } else { &setting.label };
            let set = move |value: Value| ext(extensions::Do::Set(id.clone(), key.clone(), value.into()));
            card = card.push(match (setting.kind, all.value(id, setting)) {
                (SettingKind::Text, value) => Element::from(
                    column![
                        small(label),
                        field(&setting.placeholder, value.as_str().unwrap_or_default()).padding(8).on_input(move |text| set(text.into()))
                    ]
                    .spacing(4),
                ),
                (SettingKind::Boolean, value) => {
                    row![small(label).width(Fill), toggle(value == true, move |on| set(on.into()))].align_y(Center).into()
                }
            });
        }
        for host in all.trusted(id) {
            let label = format!("{}: {host}", t("Trusted certificate", "Zaufany certyfikat"));
            let forget = tool(X, t("Forget", "Zapomnij"), Some(ext(extensions::Do::Forget(id.clone(), host.clone()))));
            card = card.push(row![text(label).size(12).color(colors().muted).wrapping(WRAP).width(Fill), forget].align_y(Center));
        }
        card = card.push(if all.removing.as_ref() == Some(id) {
            let question = t("Remove the extension “{}”?", "Usunąć rozszerzenie „{}”?").replace("{}", &manifest.name);
            let no = tool(X, t("Cancel", "Anuluj"), Some(ext(extensions::Do::AskRemove(None))));
            row![
                text(question).size(12).color(colors().body).wrapping(WRAP).width(Fill),
                no,
                tool(TRASH, t("Remove", "Usuń"), Some(ext(extensions::Do::Remove(id.clone()))))
            ]
            .spacing(8)
            .align_y(Center)
        } else {
            row![space().width(Fill), tool(TRASH, t("Remove", "Usuń"), Some(ext(extensions::Do::AskRemove(Some(id.clone())))))]
        });
        setting(card).into()
    }

    fn store(&self) -> Element<'_, Message> {
        let all = &self.extensions;
        let about = t(
            "A folder with .js files: on this computer, shared by a server (\\\\server\\luna) or the https:// address of a web server that lists its files.",
            "Folder z plikami .js: na tym komputerze, udostępniony na serwerze (\\\\serwer\\luna) albo adres https:// serwera WWW, który pokazuje listę plików.",
        );
        let can_browse = !all.store().trim().is_empty() && !all.loading;
        let browse = can_browse.then(|| ext(extensions::Do::Browse));
        let place = field(t("Folder or address", "Folder lub adres"), all.store())
            .padding(8)
            .on_input(|place| ext(extensions::Do::Place(place)))
            .on_submit_maybe(browse.clone());
        let choose = tool(FOLDER, t("Folder…", "Folder…"), Some(ext(extensions::Do::ChooseFolder)));
        let label = if all.loading { t("Loading…", "Wczytywanie…") } else { t("Refresh", "Odśwież") };
        let mut content = column![
            heading(t("Extension store", "Sklep z rozszerzeniami")),
            small(about),
            row![place, choose, tool(REFRESH, label, browse)].spacing(8).align_y(Center)
        ]
        .spacing(10);
        content = content.push(all.store_error.as_deref().map(problem));
        if all.trusts_store() {
            let forget = tool(X, t("Forget", "Zapomnij"), Some(ext(extensions::Do::ForgetStore)));
            content = content.push(
                row![
                    small(t("You trusted the certificate of this server.", "Certyfikat tego serwera ma Twoje zaufanie.")).width(Fill),
                    forget
                ]
                .align_y(Center),
            );
        }
        let Some(found) = &all.found else { return content.into() };
        if found.is_empty() {
            content = content.push(small(t("There are no extensions in this place.", "W tym miejscu nie ma rozszerzeń.")));
        }
        for found in found {
            let manifest = &found.manifest;
            let install = |image, label| tool(image, label, Some(ext(extensions::Do::Install(manifest.id.clone()))));
            let state = match all.installed.iter().find(|installed| installed.id == manifest.id) {
                None => install(DOWNLOAD, t("Install", "Zainstaluj")),
                Some(installed) if store::is_newer(manifest, installed) => install(REFRESH, t("Update", "Aktualizuj")),
                Some(_) => small(t("Installed", "Zainstalowane")).into(),
            };
            content = content.push(setting(row![described(manifest), state].spacing(12).align_y(Center)));
        }
        content.into()
    }
}

/// What an extension says about itself.
fn described(manifest: &Manifest) -> Element<'_, Message> {
    let author = if manifest.author.is_empty() { String::new() } else { format!(" · {}", manifest.author) };
    let about = (!manifest.description.is_empty()).then(|| small(&manifest.description));
    column![row![
        heading(&manifest.name).wrapping(WRAP),
        text(format!("{}{author}", manifest.version)).size(12).color(colors().muted).wrapping(WRAP)
    ]
    .spacing(8)
    .align_y(Center),]
    .push(about)
    .push(text(network(manifest)).size(11).color(colors().muted).wrapping(WRAP))
    .spacing(3)
    .width(Fill)
    .into()
}

/// Asks where to send a message.
pub(super) fn forward<'a>(forward: &'a Forward, session: &'a Session) -> Element<'a, Message> {
    let channels = session.model.buffers.values().filter(|buffer| is_channel(&buffer.name) && !buffer.members.is_empty());
    let channels: Vec<Element<'a, Message>> = channels
        .map(|buffer| {
            let content = row![icon(HASH, 14.0, colors().muted), text(buffer.name.trim_start_matches('#')).color(colors().title)]
                .spacing(8)
                .align_y(Center);
            button(content).width(Fill).padding([8, 10]).style(flat(None, 6.0)).on_press(act(Do::ForwardTo(buffer.name.clone()))).into()
        })
        .collect();
    let list: Element<'a, Message> = if channels.is_empty() {
        small(t("You are not on any channel of this server.", "Nie jesteś na żadnym kanale tego serwera.")).into()
    } else {
        column(channels).into()
    };
    let quote = container(text(&forward.text).size(12).color(colors().body).wrapping(WRAP)).padding(10).width(Fill);
    let quote = quote.style(|_| container::background(colors().input).border(border::rounded(6)));
    column![
        text(t("Forward message", "Przekaż wiadomość")).size(20).font(BOLD).color(colors().title),
        small(t("Choose the channel to send it to.", "Wybierz kanał, na który ją wysłać.")),
        quote,
        container(scroll(list)).max_height(260),
    ]
    .push(forward.failed.then(|| problem(t("Could not send the message.", "Nie udało się wysłać wiadomości."))))
    .push(row![space().width(Fill), cancel()])
    .spacing(12)
    .width(420)
    .into()
}

/// A window that an extension asked for. It only describes it; this draws it and says whose it is.
pub(super) fn extension_dialog(dialog: &Dialog) -> Element<'_, Message> {
    let from = format!("{}: {}", t("Extension", "Rozszerzenie"), dialog.from);
    let mut content = column![column![
        text(&dialog.title).size(20).font(BOLD).color(colors().title).wrapping(WRAP),
        text(from).size(12).color(colors().muted)
    ]
    .spacing(2)]
    .spacing(12)
    .width(520);
    if !dialog.text.is_empty() {
        content = content.push(text(&dialog.text).color(colors().body).wrapping(WRAP));
    }
    for (index, Field { label, placeholder, value, .. }) in dialog.fields.iter().enumerate() {
        let id = if index == 0 { FIELD_ID.to_string() } else { format!("{FIELD_ID}-{index}") };
        let input: Element<'_, Message> = match value {
            Text::Line(value) => field(placeholder, value).id(id).on_input(move |text| ext(extensions::Do::Type(index, text))).into(),
            Text::Lines(value) => text_editor(value)
                .id(id)
                .placeholder(placeholder.as_str())
                .on_action(move |action| ext(extensions::Do::Edit(index, action)))
                .font(Font::MONOSPACE)
                .size(12)
                .padding(10)
                .height(220)
                .style(form::editor_style)
                .into(),
        };
        content = content.push(column![].push((!label.is_empty()).then(|| small(label))).push(input).spacing(4));
    }
    let shown = |value: &'_ str| {
        container(text(value.to_string()).size(12).font(Font::MONOSPACE).color(colors().body).wrapping(text::Wrapping::Glyph))
            .padding([8, 10])
            .width(Fill)
            .style(|_| container::background(colors().input).border(border::rounded(6)))
    };
    if !dialog.link.is_empty() {
        content = content.push(shown(&dialog.link));
    }
    if dialog.chat.is_some() && dialog.send != dialog.link {
        content = content.push(column![small(t("Will be sent:", "Zostanie wysłane:")), shown(&dialog.send)].spacing(4));
    }
    if dialog.sent == Some(false) {
        content = content.push(problem(t("Could not send the message.", "Nie udało się wysłać wiadomości.")));
    }
    let mut buttons: Vec<Element<'_, Message>> = Vec::new();
    if !dialog.copied_text().is_empty() {
        let label = if dialog.copied {
            t("Copied", "Skopiowano")
        } else if dialog.copy.is_empty() {
            t("Copy link", "Kopiuj link")
        } else {
            t("Copy", "Kopiuj")
        };
        buttons.push(tool(COPY, label, Some(ext(extensions::Do::Copy))));
    }
    if let Some(chat) = &dialog.chat {
        let is_sent = dialog.sent == Some(true);
        let label = if is_sent { t("Sent", "Wysłano").to_string() } else { format!("{} {}", t("Send to", "Wyślij do"), chat.target) };
        let color = if is_sent { colors().faint } else { colors().body };
        let send = row![icon(SEND, 14.0, color), text(label).size(12).font(MEDIUM).color(color)].spacing(6).align_y(Center);
        buttons.push(button(send).padding([6, 10]).style(outlined).on_press_maybe((!is_sent).then(|| ext(extensions::Do::Send))).into());
    }
    for choice in &dialog.buttons {
        let press = (!choice.primary || dialog.is_complete()).then(|| ext(extensions::Do::Press(choice.id.clone())));
        let shape = if choice.primary { primary(&choice.label) } else { secondary(&choice.label) };
        buttons.push(shape.on_press_maybe(press).into());
    }
    content.push(container(row(buttons).spacing(8).align_y(Center).wrap()).align_right(Fill)).into()
}
