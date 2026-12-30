//! Small windows above the rest that ask or tell something.

use iced::widget::column;

use super::*;

/// Asks before a server is removed.
pub fn removal(session: &Session) -> Element<'_, Message> {
    let question = if polish() {
        format!("Serwer {} zniknie z Luny razem z ustawieniami. Historia rozmów zostanie na dysku.", session.server.title())
    } else {
        format!("The server {} will disappear from Luna with its settings. The history stays on the disk.", session.server.title())
    };
    let remove =
        button(text(t("Remove server", "Usuń serwer")).font(MEDIUM)).padding([9, 16]).style(filled(color!(0xe11d48), Color::WHITE));
    column![
        text(t("Remove server", "Usuń serwer")).size(24).font(BOLD).color(colors().title).width(Fill).align_x(Center),
        text(question).color(colors().muted).wrapping(WRAP).width(Fill).align_x(Center),
        row![space().width(Fill), cancel(), remove.on_press(Message::ConfirmRemoval)].spacing(8),
    ]
    .spacing(16)
    .width(400)
    .into()
}

impl crate::Deleting {
    /// Asks before a message is deleted.
    pub fn view(&self) -> Element<'_, Message> {
        let delete = button(text(t("Delete", "Usuń")).font(MEDIUM)).padding([9, 16]).style(filled(color!(0xe11d48), Color::WHITE));
        let about = t(
            "The server will ask the clients of others to hide it. Those with older clients or with their own logs may still have it.",
            "Serwer poprosi programy innych osób o jej ukrycie. Kto ma starszy program albo własne logi, nadal może ją mieć.",
        );
        let said = container(text(&self.text).color(colors().body).line_height(LINE).wrapping(WRAP)).max_height(100).clip(true);
        column![
            text(t("Delete message?", "Usunąć wiadomość?")).size(24).font(BOLD).color(colors().title).width(Fill).align_x(Center),
            setting(said),
            text(about).color(colors().muted).wrapping(WRAP).width(Fill).align_x(Center),
            row![space().width(Fill), cancel(), delete.on_press(Message::ConfirmDelete)].spacing(8),
        ]
        .spacing(16)
        .width(400)
        .into()
    }
}

/// Asks before a channel is left.
pub fn leaving(name: &str) -> Element<'_, Message> {
    let leave = button(text(t("Leave channel", "Opuść kanał")).font(MEDIUM)).padding([9, 16]).style(filled(color!(0xe11d48), Color::WHITE));
    let about =
        t("You will no longer receive messages sent to this channel.", "Wiadomości wysyłane na ten kanał przestaną do Ciebie docierać.");
    column![
        text(format!("{} {name}", t("Leave", "Opuść")))
            .size(24)
            .font(BOLD)
            .color(colors().title)
            .wrapping(WRAP)
            .width(Fill)
            .align_x(Center),
        text(about).color(colors().muted).wrapping(WRAP).width(Fill).align_x(Center),
        row![space().width(Fill), cancel(), leave.on_press(Message::ConfirmLeave)].spacing(8),
    ]
    .spacing(16)
    .width(400)
    .into()
}

/// Shows a large window that takes most of the height.
pub fn sheet(content: Element<'_, Message>, can_close: bool) -> Element<'_, Message> {
    let card = container(content)
        .height(Fill)
        .max_width(896)
        .style(|_| container::background(colors().dialog).border(border::rounded(8).width(1).color(colors().edge)));
    let appearing = Shown::default();
    let shown = appearing.clone();
    let card = container(motion::rise(opaque(card), appearing.clone(), colors().dialog, 8.0)).height(FillPortion(8)).align_x(Center);
    let middle = column![space().height(FillPortion(1)), card, space().height(FillPortion(1))].align_x(Center);
    let backdrop = mouse_area(
        container(middle)
            .center_x(Fill)
            .height(Fill)
            .padding([0, 16])
            .style(move |_| container::background(Color::BLACK.scale_alpha(0.6 * shown.part()))),
    );
    motion::appear(opaque(if can_close { backdrop.on_press(Message::Cancel) } else { backdrop }), appearing)
}

/// Shows a window above the app. A click outside closes it when it can be closed.
pub fn dialog(content: Element<'_, Message>, can_close: bool) -> Element<'_, Message> {
    framed(content, 24.0, can_close)
}

pub fn framed(content: Element<'_, Message>, padding: f32, can_close: bool) -> Element<'_, Message> {
    let card = container(content)
        .padding(padding)
        .style(|_| container::background(colors().dialog).border(border::rounded(8).width(1).color(colors().line)));
    let appearing = Shown::default();
    let shown = appearing.clone();
    let card = motion::rise(opaque(card), appearing.clone(), colors().dialog, 8.0);
    let mut backdrop = mouse_area(
        container(scrollable(card).direction(Direction::Vertical(Scrollbar::hidden())))
            .center(Fill)
            .padding(16)
            .style(move |_| container::background(Color::BLACK.scale_alpha(0.6 * shown.part()))),
    );
    if can_close {
        backdrop = backdrop.on_press(Message::Cancel);
    }
    motion::appear(opaque(backdrop), appearing)
}

impl Offer {
    pub fn view(&self) -> Element<'_, Message> {
        let versions = row![
            text(format!("v{}", update::current())).size(12).font(Font::MONOSPACE).color(colors().muted),
            icon(CHEVRON_RIGHT, 16.0, INDIGO),
            text(format!("v{}", self.release.version)).font(Font::MONOSPACE).color(colors().link),
        ];
        let versions = container(versions.spacing(12).align_y(Center)).center_x(Fill).padding(12);
        let mut content = column![
            text(t("New version available", "Dostępna nowa wersja")).size(20).font(BOLD).color(colors().title).width(Fill).align_x(Center),
            versions.style(|_| container::background(colors().card).border(border::rounded(8).width(1).color(colors().line))),
        ];
        if !self.release.notes.is_empty() {
            let notes = container(text(&self.release.notes).size(12).color(colors().body).wrapping(WRAP)).padding(12).width(Fill);
            let notes =
                container(scrollable(notes)).max_height(200).style(|_| container::background(colors().input).border(border::rounded(4)));
            content =
                content.push(column![text(t("What's new:", "Co nowego:")).size(12).font(BOLD).color(colors().body), notes].spacing(6));
        }
        if let Some(error) = &self.error {
            let failed = format!("{}: {error}", t("The update failed", "Aktualizacja nie powiodła się"));
            content = content.push(text(failed).size(12).color(ROSE).wrapping(WRAP));
        }
        let mut buttons = row![space().width(Fill)].spacing(8);
        if self.installing {
            buttons = buttons.push(text(t("Downloading update...", "Pobieranie aktualizacji...")).color(colors().link));
        } else {
            buttons = buttons.push(secondary(t("Remind me later", "Przypomnij mi później")).on_press(Message::Cancel));
            if self.error.is_some() {
                buttons =
                    buttons.push(secondary(t("Open the website", "Otwórz stronę")).on_press(Message::Link(self.release.page().into())));
            }
            buttons = buttons.push(primary(t("Update now", "Aktualizuj teraz")).on_press(Message::InstallUpdate));
        }
        content.push(buttons.align_y(Center)).spacing(16).width(480).into()
    }
}

impl Link {
    pub fn view(&self) -> Element<'_, Message> {
        let host = link::host(&self.url);
        let address = container(text(&self.url).size(12).font(Font::MONOSPACE).color(colors().title).wrapping(WRAP).width(Fill))
            .padding(8)
            .style(|_| container::background(colors().input).border(border::rounded(4).width(1).color(colors().line)));
        let mut content = column![
            text(t("Open this link?", "Otworzyć ten link?")).size(20).font(BOLD).color(colors().title),
            text(t(
                "The link opens outside Luna. Check the address before you continue.",
                "Link otworzy się poza Luną. Sprawdź adres, zanim przejdziesz dalej.",
            ))
            .color(colors().muted),
            address,
        ];
        if link::is_suspicious(&host) {
            let warning = text(t(
                "This address uses a raw IP or look-alike characters, which scams often rely on.",
                "Ten adres używa surowego IP albo podobnie wyglądających znaków, na których często opierają się oszustwa.",
            ));
            content = content.push(warning.size(12).color(AMBER));
        }
        let trust = format!("{} {host}", t("Do not ask again for", "Nie pytaj ponownie dla"));
        content
            .push(checkbox(self.trust).label(trust).size(16).text_size(12).text_wrapping(WRAP).on_toggle(Message::TrustLink))
            .push(
                row![
                    space().width(Fill),
                    cancel(),
                    secondary(t("Copy link", "Kopiuj link")).on_press(Message::CopyLink),
                    primary(t("Open", "Otwórz")).on_press(Message::OpenLink),
                ]
                .spacing(8),
            )
            .spacing(16)
            .width(440)
            .into()
    }
}

impl Prompt {
    pub fn view(&self) -> Element<'_, Message> {
        let (heading, hint, action) = if self.channel {
            (t("Join channel", "Dołącz do kanału"), t("#channel", "#kanał"), t("Join", "Dołącz"))
        } else {
            (t("Start private message", "Rozpocznij prywatną wiadomość"), "Nick", t("Open", "Otwórz"))
        };
        let input = field(hint, &self.name).id(PROMPT_ID).on_input(Message::PromptInput).on_submit(Message::PromptSubmit);
        column![text(heading).size(20).font(BOLD).color(colors().title).width(Fill).align_x(Center), input,]
            .push(self.channel.then(|| {
                let about = t(
                    "You will not join this channel again after restarting the app.",
                    "Po restarcie aplikacji kanał nie otworzy się sam.",
                );
                switch(t("Join temporarily", "Dołącz tymczasowo"), about, self.temporary, Message::PromptTemporary)
            }))
            .push(row![space().width(Fill), cancel(), primary(action).on_press(Message::PromptSubmit)].spacing(8))
            .spacing(16)
            .width(360)
            .into()
    }
}
