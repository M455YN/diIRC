//! The window with the settings of the client, after `settings-modal.tsx`. There is one visual style, that of Windows 11.

use iced::widget::{column, slider};

use super::form::{action, found, labelled, lines, small, tabbed, top};
use super::*;
use crate::servers::{Channel, Completion, Dates, Header, Host, Language, Updates, Uploads};
use crate::settings::{Edit, Looking, Tab, Transfer, Window};

const TABS: [(Tab, Both, &[u8]); 6] = [
    (Tab::Look, Both("Appearance", "Wygląd"), PALETTE),
    (Tab::Writing, Both("Writing", "Pisanie"), KEYBOARD),
    (Tab::Reading, Both("Reading", "Czytanie"), EYE),
    (Tab::Notifications, Both("Notifications", "Powiadomienia"), BELL),
    (Tab::Media, Both("Links and media", "Linki i media"), LINK),
    (Tab::App, Both("App", "Aplikacja"), MONITOR),
];

const COLORS: Both = Both("Colors", "Kolory");
const TILES_TITLE: Both = Both("Window layout", "Układ okna");
const LAYOUTS: Both = Both("Message layout", "Układ wiadomości");
const EMOJI: Both = Both("Enlarged emoji size (Jumboji)", "Powiększony rozmiar emoji (Jumboji)");
const DATES: Both = Both("Date display format", "Format wyświetlania daty");
const ROLE_GROUPS: Both = Both("Group users by role", "Grupuj użytkowników według roli");
const RECENT: Both = Both("Newest private messages first", "Najnowsze prywatne wiadomości na górze");
const UNREAD: Both = Both("Sort private messages by unread", "Sortuj prywatne wiadomości wg nieprzeczytanych");
const ORDER: Both = Both("Sort private messages", "Sortowanie prywatnych wiadomości");
const STATUS: Both = Both("Connection status indicator", "Wskaźnik statusu połączenia");
const MARKDOWN: Both = Both("Markdown rendering", "Renderowanie Markdown");
const PREVIEW: Both = Both("Message formatting preview", "Podgląd formatowania wiadomości");
const HINTS: Both = Both("Slash command autocomplete", "Podpowiedzi komend /");
const REPLYING: Both = Both("Default reply format", "Domyślny format odpowiedzi");
const COMPLETION: Both = Both("Nickname completion format", "Format uzupełniania nicku");
const IDENTITY: Both = Both("Nickname, quit and away messages", "Nick, wiadomość wyjścia i away");
const TYPING: Both = Both("Send typing notifications", "Wysyłaj informację o pisaniu");
const LEAVING: Both = Both("Confirm before leaving channel", "Potwierdzaj wyjście z kanału");
const EVENTS: Both = Both("Join, part, quit, nick and kick lines", "Wejścia, wyjścia, quity, nicki i kicki");
const FOLD_EVENTS: Both = Both("Fold series of events into one line", "Składaj serie zdarzeń w jedną linię");
const WORDS: Both = Both("Highlight custom words", "Wyróżniaj własne słowa");
const IGNORED: Both = Both("Ignored users", "Ignorowani użytkownicy");
const SCROLL_TO_NEW: Both =
    Both("Scroll to new messages on return and when opening a chat", "Przewijaj do nowych wiadomości po powrocie i otwarciu czatu");
const RULES: Both = Both("Global notification settings", "Globalne ustawienia powiadomień");
const ASK: Both = Both("Ask before opening links", "Pytaj przed otwarciem linków");
const PREVIEWS: Both = Both("Link previews (embeds)", "Podglądy linków (osadzenia)");
const FOLD_IMAGES: Both = Both("Collapse images by default", "Domyślnie zwijaj obrazy");
const MOTD_MEDIA: Both = Both("Render media embeds in MOTD", "Renderuj osadzone media w MOTD");
const PAGES: Both = Both("Fetch web page metadata", "Pobieraj metadane stron");
const UPLOADS: Both = Both("File sharing provider", "Dostawca wysyłania plików");
const HEADERS: Both = Both("Image read authorization (URL headers)", "Autoryzacja odczytu obrazów (nagłówki URL)");
const LANGUAGE: Both = Both("Language", "Język");
const CHANNEL: Both = Both("Update channel", "Kanał aktualizacji");
const UPDATES: Both = Both("Software updates", "Aktualizacje oprogramowania");
const PREVIOUS: Both = Both("Previous version", "Poprzednia wersja");
const TRANSFER: Both = Both("Import and export", "Import i eksport");
const RESET_ALL: Both = Both("Restore factory settings", "Przywróć ustawienia fabryczne");
const ABOUT: Both = Both("About", "O programie");

/// What the search field finds, and where it is.
const SEARCH: [(Both, Tab); 42] = [
    (COLORS, Tab::Look),
    (LAYOUTS, Tab::Look),
    (TILES_TITLE, Tab::Look),
    (EMOJI, Tab::Look),
    (NAMES_TITLE, Tab::Look),
    (DATES, Tab::Look),
    (ROLE_GROUPS, Tab::Look),
    (RECENT, Tab::Look),
    (UNREAD, Tab::Look),
    (ORDER, Tab::Look),
    (STATUS, Tab::Look),
    (MARKDOWN, Tab::Writing),
    (PREVIEW, Tab::Writing),
    (HINTS, Tab::Writing),
    (REPLYING, Tab::Writing),
    (COMPLETION, Tab::Writing),
    (IDENTITY, Tab::Writing),
    (TYPING, Tab::Writing),
    (LEAVING, Tab::Writing),
    (EVENTS, Tab::Reading),
    (FOLD_EVENTS, Tab::Reading),
    (WORDS, Tab::Reading),
    (IGNORED, Tab::Reading),
    (SCROLL_TO_NEW, Tab::Reading),
    (MOTD_TITLE, Tab::Reading),
    (RULES, Tab::Notifications),
    (Both("Notification sound", "Dźwięk powiadomień"), Tab::Notifications),
    (ASK, Tab::Media),
    (PREVIEWS, Tab::Media),
    (FOLD_IMAGES, Tab::Media),
    (MOTD_MEDIA, Tab::Media),
    (PAGES, Tab::Media),
    (UPLOADS, Tab::Media),
    (HEADERS, Tab::Media),
    (LANGUAGE, Tab::App),
    (UPDATES, Tab::App),
    (Both("Check for updates", "Sprawdź aktualizacje"), Tab::App),
    (CHANNEL, Tab::App),
    (PREVIOUS, Tab::App),
    (TRANSFER, Tab::App),
    (RESET_ALL, Tab::App),
    (ABOUT, Tab::App),
];

/// Changes one of the settings.
macro_rules! set {
    ($client:ident, $field:ident) => {
        move |$field| Message::Client(Client { $field, ..$client.clone() }.into())
    };
}

fn edit(edit: Edit) -> Message {
    Message::Edit(edit)
}

/// The name of a group of settings, above them.
fn group<'a>(label: Both) -> Element<'a, Message> {
    let label = text(label.get().to_uppercase()).size(12).font(BOLD).color(colors().muted);
    container(column![label, bar(Fill, 1, colors().edge, border::radius(0))].spacing(6)).padding(padding::top(8)).into()
}

/// A setting that is on or off, with an icon.
fn option<'a>(
    image: &'static [u8],
    label: Both,
    about: &'a str,
    value: bool,
    message: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    let texts = column![text(label.get()).font(SEMIBOLD).color(colors().strong).wrapping(WRAP), small(about)].spacing(2).width(Fill);
    setting(row![icon(image, 16.0, INDIGO), texts, toggle(value, message)].spacing(12).align_y(Center)).into()
}

/// One of a few values to choose from, side by side.
fn tile<'a>(image: &'static [u8], label: &'a str, about: &'a str, selected: bool, message: Message) -> Element<'a, Message> {
    let color = if selected { colors().link } else { colors().muted };
    let content = column![icon(image, 18.0, color), text(label).font(SEMIBOLD).color(colors().title), small(about)].spacing(4);
    button(content).width(Fill).height(Fill).padding(12).style(chosen(selected)).on_press(message).into()
}

/// A button that stands out while its value is chosen.
fn chosen(selected: bool) -> impl Fn(&Theme, motion::Status) -> motion::Style {
    move |_, status| {
        let hovered = matches!(status, motion::Status::Hovered | motion::Status::Pressed);
        motion::Style {
            background: Some(if selected { INDIGO.scale_alpha(0.1) } else { colors().input }.into()),
            border: border::rounded(8).width(1).color(if selected {
                INDIGO
            } else if hovered {
                colors().outline
            } else {
                colors().line
            }),
            ..motion::Style::default()
        }
    }
}

/// Asks before everything is forgotten.
pub(super) fn reset<'a>() -> Element<'a, Message> {
    let question = t(
        "This permanently removes all settings, servers and channels. Export first if you want a backup. Chat logs on disk are not deleted.",
        "To trwale usunie wszystkie ustawienia, serwery i kanały. Jeśli chcesz kopię zapasową, najpierw wyeksportuj dane. Logi czatów na dysku nie są usuwane.",
    );
    let confirm = button(text(RESET_ALL.get()).font(MEDIUM)).padding([9, 16]).style(filled(color!(0xe11d48), Color::WHITE));
    column![
        text(format!("{}?", RESET_ALL.get())).size(20).font(BOLD).color(colors().title).width(Fill).align_x(Center),
        text(question).color(colors().muted).wrapping(WRAP).width(Fill).align_x(Center),
        row![space().width(Fill), cancel(), confirm.on_press(edit(Edit::ConfirmReset))].spacing(8),
    ]
    .spacing(16)
    .width(440)
    .into()
}

impl Window {
    pub fn view<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let searching = !self.query.trim().is_empty();
        let client = &app.client;
        let content = match self.tab {
            _ if searching => {
                let place = |tab: &Tab| TABS.iter().find(|(id, ..)| id == tab).map_or("", |(_, label, _)| label.get());
                found(&self.query, SEARCH.iter().map(|(label, tab)| (label.get(), place(tab), edit(Edit::Tab(*tab)))))
            }
            Tab::Look => look(client),
            Tab::Writing => writing(client),
            Tab::Reading => self.reading(client),
            Tab::Notifications => {
                let title =
                    row![icon(BELL, 16.0, INDIGO), text(RULES.get()).font(SEMIBOLD).color(colors().strong)].spacing(8).align_y(Center);
                let about = small(t(
                    "Configure default audio alerts, desktop popups, and taskbar indicators. You can override these per server or channel.",
                    "Skonfiguruj domyślne alerty dźwiękowe, okna na pulpicie i wskaźniki paska zadań. Możesz je nadpisać dla serwera lub kanału.",
                ));
                setting(column![title, about, rules(app.alerts.effective(&Scope::All), None, true, true)].spacing(12)).into()
            }
            Tab::Media => media(client, app),
            Tab::App => self.app(app),
        };
        let content = match &app.error {
            Some(error) => column![text(error).size(12).color(ROSE).wrapping(WRAP), content].spacing(12).into(),
            None => content,
        };
        let about =
            t("Manage application preferences, notifications and links.", "Zarządzaj preferencjami aplikacji, powiadomieniami i linkami.");
        let tabs = TABS.iter().map(|(tab, label, image)| (label.get(), *image, *tab == self.tab && !searching, edit(Edit::Tab(*tab))));
        let top = top(t("Settings", "Ustawienia"), about, &self.query, |query| edit(Edit::Query(query)), true);
        column![top, bar(Fill, 1, colors().edge, border::radius(0)), tabbed(tabs, content)].into()
    }

    fn reading<'a>(&'a self, client: &'a Client) -> Element<'a, Message> {
        let kinds = [
            Both("Show joins", "Pokazuj wejścia"),
            Both("Show parts", "Pokazuj wyjścia"),
            Both("Show quits", "Pokazuj quity"),
            Both("Show nick changes", "Pokazuj zmiany nicków"),
            Both("Show kicks", "Pokazuj kicki"),
        ];
        let kinds = kinds.into_iter().enumerate().map(|(index, label)| {
            let change = move |shown| {
                let mut events = client.events;
                events[index] = shown;
                Message::Client(Client { events, ..client.clone() }.into())
            };
            row![text(label.get()).color(colors().body).width(Fill), toggle(client.events[index], change)].align_y(Center).into()
        });
        let about = small(t(
            "Hidden lines stay in the log; this only changes what the chat shows.",
            "Ukryte linie zostają w logu; zmienia się tylko to, co pokazuje czat.",
        ));
        let title = row![icon(LOG_OUT, 16.0, INDIGO), text(EVENTS.get()).font(SEMIBOLD).color(colors().strong)].spacing(8).align_y(Center);
        let events = setting(column![title, about, column(kinds).spacing(10)].spacing(10));

        let texts = column![
            text(WORDS.get()).font(SEMIBOLD).color(colors().strong),
            small(t(
                "Messages that contain your own words (below), besides your nick, are highlighted and notify you like a mention.",
                "Wiadomości zawierające Twoje własne słowa (poniżej), oprócz Twojego nicku, są wyróżniane i powiadamiają jak wzmianka.",
            )),
        ];
        let switch = row![icon(HIGHLIGHTER, 16.0, INDIGO), texts.spacing(2).width(Fill), toggle(client.highlight, set!(client, highlight))]
            .spacing(12)
            .align_y(Center);
        let mut words = column![switch].spacing(10);
        if client.highlight {
            words = words.push(lines(&self.words, t("deploy\nbuild failed", "wdrożenie\nbuild nie przeszedł"), |action| {
                edit(Edit::Words(action))
            }));
        }
        let motd = [Motd::Changed, Motd::Always, Motd::Never].map(|motd| (motd, motd_label(motd).to_string()));
        column![
            group(Both("Events", "Zdarzenia")),
            events,
            option(
                LIST,
                FOLD_EVENTS,
                t(
                    "Three or more events in a row become a single line such as \"alice, bob joined · carol left\".",
                    "Trzy lub więcej zdarzeń z rzędu zamienia się w jedną linię, np. „alice, bob dołączyli · carol wyszli”.",
                ),
                client.fold_events,
                set!(client, fold_events),
            ),
            group(Both("Highlights and ignoring", "Wyróżnianie i ignorowanie")),
            setting(words),
            card_with(
                USER_X,
                IGNORED.get(),
                t(
                    "One per line. Messages from these users are hidden (you can show each one) and do not notify or count as unread; their notices are dropped. Use a nick, nick!user@host, user@host or @host; * and ? work as wildcards. Also: /ignore <mask> and /unignore <mask>.",
                    "Po jednym w linii. Wiadomości tych użytkowników są ukryte (każdą można pokazać), nie powiadamiają i nie liczą się jako nieprzeczytane; ich notice są odrzucane. Wpisz nick, nick!user@host, user@host albo @host; * i ? działają jak wieloznaczniki. Działają też komendy /ignore <maska> i /unignore <maska>.",
                ),
                lines(&self.ignored, t("spammer\n*!*@bad.example.net", "spamer\n*!*@zly.example.net"), |action| edit(Edit::Ignored(action))),
            ),
            group(Both("Scrolling", "Przewijanie")),
            option(
                CHEVRON_DOWN,
                SCROLL_TO_NEW,
                t(
                    "When you come back to the app or open a chat that has unread messages, jump straight to the first one.",
                    "Po powrocie do aplikacji lub otwarciu czatu z nieprzeczytanymi wiadomościami przejdź od razu do pierwszej z nich.",
                ),
                client.scroll_to_new,
                set!(client, scroll_to_new),
            ),
            group(MOTD_TITLE),
            card_with(
                SCROLL,
                MOTD_TITLE.get(),
                t(
                    "Choose when to automatically display server MOTD popups upon connecting or joining.",
                    "Wybierz, kiedy automatycznie pokazywać okno MOTD serwera po połączeniu lub dołączeniu.",
                ),
                pick(motd.into(), &client.motd, set!(client, motd)).width(Fill),
            ),
        ]
        .spacing(12)
        .into()
    }

    fn app<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let client = &app.client;
        let languages = [
            (Language::System, t("System default", "Domyślny systemu").to_string()),
            (Language::English, "English".to_string()),
            (Language::Polish, "Polski".to_string()),
        ];
        let modes = [
            (
                Updates::Install,
                t("Automatic update on startup", "Automatyczna aktualizacja przy starcie"),
                t("Install a new version by itself and restart Luna.", "Zainstaluj nową wersję bez pytania i uruchom Lunę ponownie."),
            ),
            (
                Updates::Ask,
                t("Ask about an update on startup", "Pytaj o aktualizację przy starcie"),
                t(
                    "Show a dialog when a new version is detected with options: \"Update now\" or \"Remind me later\".",
                    "Pokaż okno po wykryciu nowej wersji z opcjami: „Aktualizuj teraz” lub „Przypomnij mi później”.",
                ),
            ),
            (
                Updates::Off,
                t("Disable automatic updates", "Wyłącz automatyczne aktualizacje"),
                t(
                    "Application will not check for updates automatically on startup.",
                    "Aplikacja nie będzie sprawdzać aktualizacji automatycznie przy starcie.",
                ),
            ),
        ];
        let modes = modes.map(|(mode, label, about)| {
            let selected = client.updates == mode;
            let dot = container(bar(8, 8, if selected { colors().accent } else { Color::TRANSPARENT }, border::radius(4))).center(18);
            let dot = dot.style(move |_| {
                container::Style::default().border(border::rounded(9).width(1).color(if selected {
                    colors().accent
                } else {
                    colors().outline
                }))
            });
            let texts = column![text(label).font(SEMIBOLD).color(colors().title), small(about)].spacing(2).width(Fill);
            let updates = Message::Client(Client { updates: mode, ..client.clone() }.into());
            button(row![dot, texts].spacing(12).align_y(Center)).width(Fill).padding(12).style(chosen(selected)).on_press(updates).into()
        });
        let version =
            container(text(format!("v{}", update::current())).size(12).font(Font::MONOSPACE).color(colors().link)).padding([3, 8]);
        let version = version.style(|_| container::background(INDIGO.scale_alpha(0.12)).border(border::rounded(4)));
        let title = row![icon(REFRESH, 16.0, INDIGO), text(UPDATES.get()).font(SEMIBOLD).color(colors().strong).width(Fill), version]
            .spacing(8)
            .align_y(Center);
        let channels = vec![
            (Channel::Official, "Official".to_string()),
            (Channel::Skipahead, t("Skipahead (this build)", "Skipahead (ta wersja)").to_string()),
            (Channel::Custom, t("Custom URL", "Niestandardowy URL").to_string()),
        ];
        let mut channel = column![
            bar(Fill, 1, colors().edge, border::radius(0)),
            row![icon(SERVERS, 16.0, INDIGO), text(CHANNEL.get()).font(SEMIBOLD).color(colors().strong)].spacing(8).align_y(Center),
            small(t(
                "Choose where updates come from. After switching, the next check offers that channel's latest build.",
                "Wybierz źródło aktualizacji. Po zmianie kolejne sprawdzenie zaproponuje najnowszą wersję z tego kanału.",
            )),
            pick(channels, &client.channel, set!(client, channel)).width(Fill),
        ]
        .spacing(8);
        channel = match client.channel {
            Channel::Official => channel.push(small(t(
                "Stable releases from the original diIRC project. They have no native Luna yet.",
                "Stabilne wydania oryginalnego projektu diIRC. Nie ma w nich jeszcze natywnej Luny.",
            ))),
            Channel::Skipahead => channel.push(small(t(
                "Early builds with features that are not in the official release yet.",
                "Wczesne wersje z funkcjami, których nie ma jeszcze w oficjalnym wydaniu.",
            ))),
            Channel::Custom => channel
                .push(
                    field("https://example.com/latest.json", &client.custom_update_url).size(12).on_input(set!(client, custom_update_url)),
                )
                .push(small(t(
                    "The HTTPS address of an update manifest (JSON). The files of the native Luna have to be next to it.",
                    "Adres HTTPS manifestu aktualizacji (JSON). Pliki natywnej Luny muszą leżeć obok niego.",
                )))
                .push(
                    field(t("Public key (optional)", "Klucz publiczny (opcjonalnie)"), &client.custom_update_key)
                        .size(12)
                        .on_input(set!(client, custom_update_key)),
                )
                .push(small(t(
                    "The Minisign public key the releases are signed with. Leave empty to use the key of this build.",
                    "Klucz publiczny Minisign, którym podpisywane są wydania. Zostaw puste, aby użyć klucza tej wersji.",
                ))),
        };
        let (label, look, outcome) = match &self.looking {
            Looking::Now => (t("Checking for updates...", "Sprawdzanie aktualizacji..."), None, None),
            Looking::Done(result) => {
                let outcome = match result {
                    Ok(()) => text(t("You have the newest version.", "Masz najnowszą wersję.")).color(colors().online),
                    Err(error) => text(error).color(ROSE),
                };
                (t("Check for updates", "Sprawdź aktualizacje"), Some(Edit::LookForUpdate), Some(outcome.size(12).wrapping(WRAP)))
            }
            Looking::No => (t("Check for updates", "Sprawdź aktualizacje"), Some(Edit::LookForUpdate), None),
        };
        let look = row![secondary(label).on_press_maybe(look.map(edit))].push(outcome).spacing(12).align_y(Center);

        let author = |name, page: &'static str| {
            let page = format!("https://github.com/{page}");
            button(text(name).font(MEDIUM).color(colors().link)).padding([4, 8]).style(flat(None, 4.0)).on_press(Message::Link(page)).into()
        };
        let authors =
            [author("Jakub Baka", "TheStami"), author("Bartosz Sebastian Kasprzycki", "Bar-Kas"), author("Mateusz Afelt", "M455YN")];
        let source = row![icon(GITHUB, 16.0, colors().title), text(t("Source code on GitHub", "Kod źródłowy na GitHubie")).font(MEDIUM)]
            .spacing(8)
            .align_y(Center);
        let about = column![
            text("Luna IRC").size(18).font(BOLD).color(colors().title),
            small(if polish() { "Wersja natywna, bez przeglądarki" } else { "Native version, without a browser" }),
            text(format!("{} {}", t("Version", "Wersja"), update::current())).size(12).color(colors().body),
            row![text(t("Authors", "Autorzy")).size(12).color(colors().muted)].extend(authors).spacing(4).align_y(Center).wrap(),
            button(source)
                .padding([8, 12])
                .style(filled(colors().line, colors().title))
                .on_press(Message::Link("https://github.com/M455YN/diIRC".into())),
        ];
        let about = container(about.spacing(8).align_x(Center)).center_x(Fill);

        column![
            group(LANGUAGE),
            card_with(
                LANGUAGES,
                LANGUAGE.get(),
                t("Language of the application interface.", "Język interfejsu aplikacji."),
                pick(languages.into(), &client.language, set!(client, language)).width(Fill),
            ),
            group(Both("Updates", "Aktualizacje")),
            setting(column![title, column(modes).spacing(8), channel, look].spacing(12)),
            group(PREVIOUS),
            setting(
                column![
                    small(t(
                        "Closes this version and starts the previous one. Your messages, private conversations, reactions, bookmarks, servers and settings go with you.",
                        "Zamyka tę wersję i uruchamia poprzednią. Wiadomości, rozmowy prywatne, reakcje, zakładki, serwery i ustawienia przechodzą razem z Tobą.",
                    )),
                    secondary(t("Go back to the previous version", "Wróć do poprzedniej wersji")).on_press(edit(Edit::GoBack)),
                ]
                .push(self.switch_error.as_ref().map(|error| text(error).size(12).color(ROSE).wrapping(WRAP)))
                .spacing(12),
            ),
            group(TRANSFER),
            self.transfer(app),
            group(ABOUT),
            setting(about),
        ]
        .spacing(12)
        .into()
    }

    fn transfer<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let Transfer { settings, servers, passwords, skipped, unfolded } = &self.transfer;
        let line = |label: &'a str, value, message: fn(bool) -> Edit| {
            row![text(label).font(MEDIUM).color(colors().strong).width(Fill), toggle(value, move |value| edit(message(value)))]
                .align_y(Center)
        };
        let check = |label: &'a str, id: &'a str, channel: Option<&'a String>| {
            let taken = !skipped.contains(&(id.to_string(), channel.cloned()));
            checkbox(taken)
                .label(label)
                .size(16)
                .text_size(13)
                .text_wrapping(WRAP)
                .on_toggle(move |_| edit(Edit::Skip(id.into(), channel.cloned())))
        };
        let mut tree = column![].spacing(6);
        for server in app.sessions.iter().map(|session| &session.server) {
            let open = unfolded.contains(&server.id);
            let arrow =
                button(icon(if open { CHEVRON_DOWN } else { CHEVRON_RIGHT }, 14.0, colors().muted)).padding(3).style(flat(None, 4.0));
            // Nothing to unfold without channels.
            let arrow = arrow.on_press_maybe((!server.channels.is_empty()).then(|| edit(Edit::Unfold(server.id.clone()))));
            tree = tree.push(row![arrow, check(server.title(), &server.id, None)].spacing(4).align_y(Center));
            if open && !skipped.contains(&(server.id.clone(), None)) {
                let channels = server.channels.iter().map(|channel| check(channel, &server.id, Some(channel)).into());
                tree = tree.push(container(column(channels).spacing(6)).padding(padding::left(44)));
            }
        }
        let secrets = if *passwords {
            text(t(
                "The file will contain passwords in plain text. Keep it private.",
                "Plik będzie zawierał hasła jawnym tekstem. Nie udostępniaj go.",
            ))
            .color(colors().warning)
        } else {
            text(t(
                "Server passwords, channel keys, header values and login lines (such as NickServ IDENTIFY) are left out.",
                "Hasła serwerów, klucze kanałów, wartości nagłówków i linie logowania (np. NickServ IDENTIFY) zostaną pominięte.",
            ))
            .color(colors().muted)
        };
        let mut content = column![
            small(t(
                "Save your settings and servers to a file, or restore them from one. Existing servers are never overwritten; duplicates are skipped. The file works in both versions of Luna.",
                "Zapisz ustawienia i serwery do pliku lub przywróć je z pliku. Istniejące serwery nie są nadpisywane, duplikaty są pomijane. Plik działa w obu wersjach Luny.",
            )),
            line(t("Settings", "Ustawienia"), *settings, Edit::WithSettings),
            line(t("Servers and channels", "Serwery i kanały"), *servers, Edit::WithServers),
        ]
        .spacing(12);
        if *servers && !app.sessions.is_empty() {
            content = content.push(container(tree).padding(padding::left(8)));
        }
        content = content
            .push(line(t("Include passwords", "Dołącz hasła"), *passwords, Edit::WithPasswords))
            .push(secrets.size(12).wrapping(WRAP));
        let labelled = |image, label| row![icon(image, 14.0, Color::WHITE), text(label).font(MEDIUM)].spacing(8).align_y(Center);
        let export = button(labelled(DOWNLOAD, t("Export", "Eksportuj"))).padding([9, 16]).style(filled(INDIGO, Color::WHITE));
        let import = row![icon(UPLOAD, 14.0, colors().title), text(t("Import", "Importuj")).font(MEDIUM)].spacing(8).align_y(Center);
        let import = button(import).padding([9, 16]).style(filled(colors().line, colors().title));
        let any = *settings || *servers;
        content = content.push(
            row![export.on_press_maybe(any.then(|| edit(Edit::Export))), import.on_press_maybe(any.then(|| edit(Edit::Import)))].spacing(8),
        );
        if let Some((is_good, outcome)) = &self.outcome {
            content = content.push(text(outcome).size(12).color(if *is_good { colors().online } else { ROSE }).wrapping(WRAP));
        }
        let reset = button(labelled(RESET, RESET_ALL.get()))
            .padding([9, 16])
            .style(filled(color!(0xe11d48), Color::WHITE))
            .on_press(edit(Edit::Reset(true)));
        let content = content.push(bar(Fill, 1, colors().edge, border::radius(0))).push(reset).push(small(t(
            "Removes everything stored by the app: settings, servers and channels. Chat logs on disk are not deleted.",
            "Usuwa wszystko, co zapisała aplikacja: ustawienia, serwery i kanały. Logi czatów na dysku nie są usuwane.",
        )));
        setting(content).into()
    }
}

fn look(client: &Client) -> Element<'_, Message> {
    let color = |image, label, about, colors| {
        tile(image, label, about, client.colors == colors, Message::Client(Client { colors, ..client.clone() }.into()))
    };
    let tiles = row![
        color(MONITOR, t("System", "Systemowy"), t("Follow the OS setting", "Zgodnie z ustawieniem systemu"), Colors::System),
        color(SUN, t("Light", "Jasny"), t("Bright surfaces", "Jasne powierzchnie"), Colors::Light),
        color(MOON, t("Dark", "Ciemny"), t("Default dark theme", "Domyślny ciemny motyw"), Colors::Dark),
        color(SPARKLES, "OLED", t("Pure black surfaces", "Czysta czerń"), Colors::Oled),
    ];
    let layout = |image, label, about, compact| {
        tile(image, label, about, client.compact == compact, Message::Client(Client { compact, ..client.clone() }.into()))
    };
    let layouts = row![
        layout(
            MESSAGE,
            t("Modern", "Nowoczesny"),
            t("Avatars, name above the text, grouped messages.", "Awatary, nazwa nad tekstem, grupowane wiadomości."),
            false,
        ),
        layout(
            LAYOUT,
            t("Compact (IRC)", "Kompaktowy (IRC)"),
            t("One dense line per message: [time] <nick> text.", "Jedna zwarta linia na wiadomość: [czas] <nick> tekst."),
            true,
        ),
    ];

    let window = |image, label, about, tiles| {
        tile(image, label, about, client.tiles == tiles, Message::Client(Client { tiles, ..client.clone() }.into()))
    };
    let windows = row![
        window(
            MESSAGE,
            t("One conversation", "Jedna rozmowa"),
            t("An opened conversation takes the place of the last one.", "Otwarta rozmowa zastępuje poprzednią."),
            false,
        ),
        window(
            TILES,
            t("Tiles", "Kafelki"),
            t(
                "Every opened conversation gets its own tile. Drag its title to move it.",
                "Każda otwarta rozmowa ma swój kafelek. Przeciągnij jego tytuł, żeby go przenieść."
            ),
            true,
        ),
    ];

    // Below that the emoji would be smaller than the text.
    let size = slider(0..=64u8, client.emoji_size, move |size| {
        let emoji_size = if size == 0 { 0 } else { size.max(14) };
        Message::Client(Client { emoji_size, ..client.clone() }.into())
    });
    let size = size.step(2u8).style(|_, _| slider::Style {
        rail: slider::Rail { backgrounds: (colors().accent.into(), colors().solid.into()), width: 4.0, border: border::rounded(2) },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 9.0 },
            background: colors().accent.into(),
            border_width: 4.0,
            border_color: colors().round,
        },
    });
    let label = if client.emoji_size == 0 { t("Off", "Wył.").to_string() } else { format!("{} px", client.emoji_size) };
    let sample =
        container(text("😀").size(if client.emoji_size == 0 { 14.0 } else { f32::from(client.emoji_size) })).center_x(80).center_y(72);
    let size = row![size, text(label).size(12).font(SEMIBOLD).color(colors().strong).width(44), sample].spacing(12).align_y(Center);

    let names = [
        (Names::Nick, t("Nickname", "Nick").to_string()),
        (Names::RealName, t("RealName (fallback to nickname)", "Prawdziwe imię (w razie braku nick)").to_string()),
        (Names::Username, t("Username (fallback to nickname)", "Nazwa użytkownika (w razie braku nick)").to_string()),
    ];
    let example = chrono::NaiveDate::from_ymd_opt(2026, 8, 20).and_then(|day| day.and_hms_opt(23, 30, 0)).unwrap_or_default();
    let formats = Dates::ALL.map(|dates| {
        let name = match dates {
            Dates::Default => t("Default", "Domyślny"),
            Dates::Iso => "ISO 8601",
            Dates::Us => t("US format", "Format amerykański"),
            Dates::European => t("European format", "Format europejski"),
            Dates::Time => t("Time only", "Sama godzina"),
            Dates::Custom => return (dates, t("Custom format", "Własny format").to_string()),
        };
        (dates, format!("{name} ({})", dates::show(&example, dates.pattern(""), polish())))
    });
    let mut dates = column![pick(formats.into(), &client.dates, set!(client, dates)).width(Fill)].spacing(8);
    if client.dates == Dates::Custom {
        dates = dates.push(field("yyyy/MM/dd HH:mm", &client.custom_date).on_input(set!(client, custom_date)));
        dates = dates.push(small(t(
            "yyyy, MM, MMM, dd, EEE, HH, hh, mm, ss, a; text in single quotes stays as it is.",
            "yyyy, MM, MMM, dd, EEE, HH, hh, mm, ss, a; tekst w pojedynczych cudzysłowach zostaje bez zmian.",
        )));
    }
    let now = dates::show(&chrono::Local::now().naive_local(), client.dates.pattern(&client.custom_date), polish());
    let dates = dates.push(text(format!("{} {now}", t("Preview:", "Podgląd:"))).size(12).color(colors().link).wrapping(WRAP));

    let orders =
        [(false, t("By opening order", "Wg kolejności otwarcia").to_string()), (true, t("Alphabetical", "Alfabetycznie").to_string())];
    let statuses = [
        (Status::Always, t("Always show", "Zawsze pokazuj").to_string()),
        (Status::Problems, t("Only on error", "Tylko przy błędzie").to_string()),
        (Status::Never, t("Disabled (hidden)", "Wyłączone (ukryte)").to_string()),
    ];
    column![
        group(Both("Theme", "Motyw")),
        labelled(COLORS, tiles.spacing(8).height(108)),
        group(Both("Messages", "Wiadomości")),
        labelled(LAYOUTS, layouts.spacing(8).height(96)),
        labelled(TILES_TITLE, windows.spacing(8).height(112)),
        card_with(
            SMILE,
            EMOJI.get(),
            t(
                "Adjust size for emoji-only messages. Set to 0 to disable enlarged emojis and display standard text font size.",
                "Ustaw rozmiar wiadomości złożonych tylko z emoji. Ustaw 0, aby wyłączyć powiększanie i użyć standardowego rozmiaru tekstu.",
            ),
            size,
        ),
        card_with(
            USER,
            NAMES_TITLE.get(),
            t("Select default member name format across chat messages and user lists.", "Domyślny format nazw członków w wiadomościach i listach użytkowników."),
            pick(names.into(), &client.names, set!(client, names)).width(Fill),
        ),
        card_with(CALENDAR, DATES.get(), t("Choose how timestamps are displayed in chat messages.", "Wybierz, jak wyświetlać znaczniki czasu w wiadomościach."), dates),
        group(Both("Lists", "Listy")),
        option(
            USERS,
            ROLE_GROUPS,
            t("Split the channel user list into owners, operators, voiced and users.", "Dziel listę użytkowników kanału na właścicieli, operatorów, voiced i zwykłych."),
            client.group_roles,
            set!(client, group_roles),
        ),
        option(
            CLOCK,
            RECENT,
            t(
                "Always keep the conversation with the latest message at the top. Turn off to use the order set below.",
                "Rozmowa z najnowszą wiadomością zawsze jest na górze listy. Wyłącz, aby użyć kolejności ustawionej niżej.",
            ),
            client.recent_first,
            set!(client, recent_first),
        ),
        option(
            BELL,
            UNREAD,
            t("Move private messages with unread messages to the top of the list.", "Przenoś prywatne rozmowy z nieprzeczytanymi wiadomościami na górę listy."),
            client.unread_first,
            set!(client, unread_first),
        ),
        card_with(
            LIST,
            ORDER.get(),
            t("Choose base sorting order for active private messages.", "Wybierz domyślną kolejność aktywnych prywatnych rozmów."),
            pick(orders.into(), &client.alphabetical, set!(client, alphabetical)).width(Fill),
        ),
        card_with(
            RADIO,
            STATUS.get(),
            t("Configure when the connection status badge is displayed.", "Ustaw, kiedy wyświetlać znacznik statusu połączenia."),
            pick(statuses.into(), &client.status, set!(client, status)).width(Fill),
        ),
    ]
    .spacing(12)
    .into()
}

fn writing(client: &Client) -> Element<'_, Message> {
    let shortcuts = [
        ("Ctrl+B", t("bold", "pogrubienie")),
        ("Ctrl+I", t("italic", "kursywa")),
        ("Ctrl+U", t("underline", "podkreślenie")),
        ("Ctrl+Shift+X", t("strike", "przekreślenie")),
        ("Ctrl+Shift+E", t("inline code", "kod w linii")),
        ("Ctrl+Shift+H", "spoiler"),
        ("Ctrl+Z", t("undo", "cofnij")),
        ("Ctrl+Y", t("redo", "ponów")),
    ];
    let shortcuts = shortcuts.map(|(keys, what)| {
        let keys = container(text(keys).size(11).font(Font::MONOSPACE).color(colors().strong)).padding([2, 6]);
        let keys = keys.style(|_| container::background(colors().input).border(border::rounded(4).width(1).color(colors().line)));
        row![keys, small(what)].spacing(6).align_y(Center).into()
    });
    let texts = column![
        text(MARKDOWN.get()).font(SEMIBOLD).color(colors().strong),
        small(t(
            "Render **bold**, *italic*, __underline__, ~~strike~~, `code`, ||spoiler||, lists, quotes and links.",
            "Renderuj **pogrubienie**, *kursywę*, __podkreślenie__, ~~przekreślenie~~, `kod`, ||spoiler||, listy, cytaty oraz linki.",
        )),
    ];
    let markdown = row![icon(TYPE, 16.0, INDIGO), texts.spacing(2).width(Fill), toggle(client.markdown, set!(client, markdown))]
        .spacing(12)
        .align_y(Center);
    let markdown = setting(
        column![markdown, small(t("Composer shortcuts:", "Skróty edytora:")), row(shortcuts).spacing(12).wrap().vertical_spacing(6)]
            .spacing(10),
    );

    let replies = REPLY_MODES.map(|mode| (mode, replies_label(mode).to_string()));
    let forms = Completion::ALL.map(|form| {
        let label = match form {
            Completion::Plain => t("Plain nickname (Nick )", "Sam nick (Nick )"),
            Completion::Colon => t("Colon after nick (Nick: )", "Dwukropek po nicku (Nick: )"),
            Completion::Comma => t("Comma after nick (Nick, )", "Przecinek po nicku (Nick, )"),
            Completion::At => t("At-sign before nick (@Nick )", "Małpa przed nickiem (@Nick )"),
            Completion::Arrow => t("Arrow after nick (Nick > )", "Strzałka po nicku (Nick > )"),
            Completion::Hyphen => t("Hyphen after nick (Nick - )", "Myślnik po nicku (Nick - )"),
            Completion::Brackets => t("Square brackets around nick ([Nick] )", "Nawiasy kwadratowe wokół nicku ([Nick] )"),
            Completion::Custom => t("Custom format pattern", "Własny wzorzec formatu"),
        };
        (form, label.to_string())
    });
    let mut completion = column![pick(forms.into(), &client.completion, set!(client, completion)).width(Fill)].spacing(8);
    if client.completion == Completion::Custom {
        completion = completion.push(field("{nick}: ", &client.custom_completion).on_input(set!(client, custom_completion)));
    }
    let example = client.completion.write("Alice", &client.custom_completion);
    let example = format!("{} {example}{}", t("Preview:", "Podgląd:"), t("hello there!", "cześć!"));
    let completion = completion.push(text(example).size(12).color(colors().link).wrapping(WRAP));

    // Spaces cannot be part of a nick.
    let nick = field("User", &client.nick)
        .on_input(move |nick| Message::Client(Client { nick: nick.split_whitespace().collect(), ..client.clone() }.into()));
    let you = column![
        labelled(Both("Default nickname for new servers", "Domyślny nick dla nowych serwerów"), nick),
        labelled(
            Both("Quit message (when you disconnect)", "Wiadomość wyjścia (przy rozłączeniu)"),
            field(crate::QUIT, &client.quit).on_input(set!(client, quit))
        ),
        labelled(
            Both("Default away reason (/away without text)", "Domyślny powód away (/away bez tekstu)"),
            field(crate::AWAY, &client.away).on_input(set!(client, away))
        ),
    ];
    let mut content = column![group(Both("Message box", "Pole wiadomości")), markdown].spacing(12);
    if client.markdown {
        content = content.push(option(
            EYE,
            PREVIEW,
            t(
                "Show a live preview of bold, italic, underline, and strikethrough while composing messages.",
                "Pokazuj na żywo podgląd pogrubienia, kursywy, podkreślenia i przekreślenia podczas pisania.",
            ),
            client.draft_preview,
            set!(client, draft_preview),
        ));
    }
    content
        .extend([
            option(
                COMMAND,
                HINTS,
                t("Show suggestions popup when typing / in chat.", "Pokazuj podpowiedzi, gdy w czacie wpisujesz /."),
                client.command_hints,
                set!(client, command_hints),
            ),
            card_with(
                REPLY,
                REPLYING.get(),
                t(
                    "Choose how replies are sent to servers. Auto uses modern IRCv3 tags if supported and falls back to legacy inline quoting.",
                    "Wybierz, jak odpowiedzi są wysyłane na serwery. Auto używa nowoczesnych tagów IRCv3, jeśli są wspierane, w przeciwnym razie cytowania inline.",
                ),
                pick(replies.into(), &client.replies, set!(client, replies)).width(Fill),
            ),
            card_with(
                AT,
                COMPLETION.get(),
                t("Choose how member nicknames are formatted when completed with Tab.", "Wybierz, jak formatować nicki po uzupełnieniu klawiszem Tab."),
                completion,
            ),
            group(Both("You", "Ty")),
            setting(you.spacing(12)).into(),
            option(
                MESSAGE,
                TYPING,
                t(
                    "Lets others in the chat see \"is typing...\" while you write. Needs a server with IRCv3 client tags (message-tags); on other servers nothing is sent. You always see when others are typing.",
                    "Pozwala innym w czacie widzieć „pisze…”, gdy piszesz wiadomość. Wymaga serwera z tagami klienta IRCv3 (message-tags); na innych serwerach nic nie jest wysyłane. Zawsze widzisz, kiedy piszą inni.",
                ),
                client.send_typing,
                set!(client, send_typing),
            ),
            option(
                LOG_OUT,
                LEAVING,
                t("Show a confirmation dialog when leaving a channel.", "Pokazuj okno potwierdzenia przy wyjściu z kanału."),
                client.confirm_leave,
                set!(client, confirm_leave),
            ),
        ])
        .into()
}

fn media<'a>(client: &'a Client, app: &'a App) -> Element<'a, Message> {
    let mut trusted = column![].spacing(12);
    if !app.trusted.is_empty() {
        let sites = app.trusted.iter().map(String::as_str).collect::<Vec<_>>().join(", ");
        let list = text(format!("{}: {sites}", t("Trusted sites", "Zaufane strony")));
        let forget =
            button(text(t("Forget", "Zapomnij")).size(12).font(MEDIUM)).padding([5, 10]).style(outlined).on_press(edit(Edit::ForgetSites));
        trusted = trusted.push(row![list.size(12).color(colors().muted).wrapping(WRAP).width(Fill), forget].spacing(8).align_y(Center));
    }

    let uploads = &client.uploads;
    let upload = move |uploads| Message::Client(Client { uploads, ..client.clone() }.into());
    let hosts = [
        (Host::Disabled, t("Disabled", "Wyłączone")),
        (Host::Litterbox, t("Litterbox (public, expires after 1 h - 72 h)", "Litterbox (publiczne, wygasa po 1 h - 72 h)")),
        (Host::Pomf, t("POMF / Pomf.cat (public)", "POMF / Pomf.cat (publiczne)")),
    ];
    let hosts = hosts.map(|(host, label)| (host, label.to_string())).into();
    let mut provider = column![pick(hosts, &uploads.to, move |to| upload(Uploads { to, ..uploads.clone() })).width(Fill)].spacing(8);
    match uploads.to {
        Host::Disabled => {}
        Host::Litterbox => {
            let hours = [
                (1, t("1 hour", "1 godzina")),
                (12, t("12 hours", "12 godzin")),
                (24, t("24 hours (default)", "24 godziny (domyślnie)")),
                (72, t("72 hours (3 days)", "72 godziny (3 dni)")),
            ];
            let hours = hours.map(|(hours, label)| (hours, label.to_string()));
            provider = provider
                .push(small(t(
                    "Files expire automatically after the selected duration. They remain public until deleted.",
                    "Pliki wygasają automatycznie po wybranym czasie. Są publiczne do momentu usunięcia.",
                )))
                .push(pick(hours.into(), &uploads.hours, move |hours| upload(Uploads { hours, ..uploads.clone() })).width(Fill));
        }
        Host::Pomf => {
            let address = field("https://pomf.cat/upload.php", &uploads.pomf);
            provider = provider.push(address.on_input(move |pomf| upload(Uploads { pomf, ..uploads.clone() })));
        }
    }

    let with = move |headers| Message::Client(Client { headers, ..client.clone() }.into());
    let mut headers = column![].spacing(10);
    if client.headers.is_empty() {
        headers = headers.push(
            text(t("No read authorization rules configured.", "Nie skonfigurowano reguł autoryzacji odczytu."))
                .size(12)
                .font(ITALIC)
                .color(colors().faint),
        );
    }
    for (index, header) in client.headers.iter().enumerate() {
        let input = |hint, value: &str, change: fn(&mut Header, String)| {
            field(hint, value).size(12).on_input(move |value| {
                let mut headers = client.headers.clone();
                change(&mut headers[index], value);
                with(headers)
            })
        };
        let mut rest = client.headers.clone();
        rest.remove(index);
        let remove = action(TRASH, t("Remove", "Usuń"), Some(with(rest)));
        let address = input(
            t("URL prefix (e.g. https://private-host.org/)", "Prefiks URL (np. https://private-host.org/)"),
            &header.url,
            |header, value| header.url = value,
        );
        let name =
            input(t("Header (Authorization / X-Api-Key)", "Nagłówek (Authorization / X-Api-Key)"), &header.name, |header, value| {
                header.name = value
            });
        let value =
            input(t("Value (Bearer token / key)", "Wartość (token Bearer / klucz)"), &header.value, |header, value| header.value = value)
                .secure(true);
        headers = headers.push(column![row![address, remove].spacing(8).align_y(Center), row![name, value].spacing(8)].spacing(6));
    }
    let add = [client.headers.clone(), vec![Header::default()]].concat();
    let add_label =
        row![icon(PLUS, 14.0, colors().title), text(t("Add a rule", "Dodaj regułę")).size(12).font(MEDIUM)].spacing(6).align_y(Center);
    let headers = headers.push(button(add_label).padding([7, 12]).style(outlined).on_press(with(add)));
    let headers = headers
        .push(small(t("The values are saved unencrypted on this computer.", "Wartości są zapisywane na tym komputerze bez szyfrowania.")));

    let mut previews = column![option(
        IMAGE,
        PREVIEWS,
        t(
            "Show media previews (images, videos, YouTube, tweets, websites) in chat. Their sites learn the address of this computer.",
            "Pokazuj podglądy mediów (obrazy, filmy, YouTube, tweety, strony) w czacie. Ich serwery poznają adres tego komputera.",
        ),
        client.previews,
        set!(client, previews),
    )]
    .spacing(12);
    if client.previews {
        previews = previews.push(option(
            EYE_OFF,
            FOLD_IMAGES,
            t(
                "Automatically collapse image previews in chat messages into compact expandable cards.",
                "Automatycznie zwijaj podglądy obrazów w wiadomościach do kompaktowych, rozwijanych kart.",
            ),
            client.fold_images,
            set!(client, fold_images),
        ));
    }
    let previews = previews.extend([
        option(
            SCROLL,
            MOTD_MEDIA,
            t(
                "Show images, videos and YouTube in Message of the Day dialogs.",
                "Pokazuj obrazy, filmy i YouTube w oknach wiadomości dnia.",
            ),
            client.motd_previews,
            set!(client, motd_previews),
        ),
        option(
            GLOBE,
            PAGES,
            t(
                "Show title, description, and thumbnails for web pages and tweets. Direct images don't need it.",
                "Pokazuj tytuł, opis i miniatury stron oraz tweety. Bezpośrednie obrazy tego nie potrzebują.",
            ),
            client.pages,
            set!(client, pages),
        ),
    ]);
    column![
        group(Both("Links", "Linki")),
        option(
            EXTERNAL,
            ASK,
            t(
                "Shows the address and lets you copy it or cancel before a link from the chat opens. You can trust a site there to skip the question for it.",
                "Pokazuje adres i pozwala go skopiować albo anulować, zanim otworzy się link z czatu. Możesz tam zaufać stronie, żeby nie pytać o nią ponownie.",
            ),
            client.ask_links,
            set!(client, ask_links),
        ),
        trusted,
        group(Both("Previews", "Podglądy")),
        previews,
        group(Both("File uploads", "Wysyłanie plików")),
        card_with(
            UPLOAD,
            UPLOADS.get(),
            t("Attached files go to this site, where anyone with the link can open them.", "Załączniki trafiają na tę stronę, a otworzyć je może każdy, kto ma link."),
            provider,
        ),
        group(Both("Advanced", "Zaawansowane")),
        card_with(
            SHIELD,
            HEADERS.get(),
            t(
                "Define HTTP headers (e.g., tokens) to be sent when fetching and previewing images from specified URL prefixes.",
                "Zdefiniuj nagłówki HTTP (np. tokeny), wysyłane przy pobieraniu i podglądzie obrazów z podanych prefiksów URL.",
            ),
            headers,
        ),
    ]
    .spacing(12)
    .into()
}
