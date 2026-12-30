//! Switches and lists of choices in the settings, and the names of what can be chosen.

use iced::widget::column;

use super::*;

/// A text in both languages that is used in more than one place.
pub struct Both(pub &'static str, pub &'static str);

impl Both {
    pub fn get(&self) -> &'static str {
        t(self.0, self.1)
    }
}

pub const MOTD_TITLE: Both = Both("Message of the day (MOTD)", "Wiadomość dnia (MOTD)");
pub const NAMES_TITLE: Both = Both("User display name format", "Format nazwy użytkownika");
pub const FOLD_TITLE: Both = Both("Image preview collapse", "Zwijanie podglądów obrazów");
pub const FROM_CLIENT: Both = Both(
    "Customize notification rules for messages on this server. Choose \"Default\" to inherit from client settings.",
    "Dostosuj reguły powiadomień dla wiadomości na tym serwerze. Wybierz „Domyślne”, aby dziedziczyć z ustawień klienta.",
);
pub fn motd_label(motd: Motd) -> &'static str {
    match motd {
        Motd::Changed => t("When changed", "Po zmianie"),
        Motd::Always => t("Always", "Zawsze"),
        Motd::Never => t("Never", "Nigdy"),
    }
}

pub fn names_label(names: Names) -> &'static str {
    match names {
        Names::Nick => t("Nickname", "Nick"),
        Names::RealName => t("Real name", "Prawdziwe imię"),
        Names::Username => t("Username", "Nazwa użytkownika"),
    }
}

pub const REPLY_MODES: [reply::Mode; 4] = [reply::Mode::Auto, reply::Mode::Tag, reply::Mode::Quote, reply::Mode::Both];
pub fn replies_label(mode: reply::Mode) -> &'static str {
    match mode {
        reply::Mode::Auto => t("Auto", "Auto"),
        reply::Mode::Tag => t("Modern IRCv3 only", "Tylko nowoczesne IRCv3"),
        reply::Mode::Quote => t("Legacy inline only", "Tylko starsze cytowanie inline"),
        reply::Mode::Both => t("Hybrid (both, recommended)", "Hybrydowe (oba, zalecane)"),
    }
}

pub fn fold_label(fold: bool) -> &'static str {
    if fold {
        t("Collapsed", "Zwinięte")
    } else {
        t("Expanded", "Rozwinięte")
    }
}

/// "Default" with the value it stands for.
pub fn default_label(value: &str) -> String {
    format!("{} ({value})", t("Default", "Domyślne"))
}

/// When a server shows its message of the day; `(_, true)` is never on any server.
pub fn motd_choices(client: Motd) -> Vec<((Option<Motd>, bool), String)> {
    let default = format!("{}: {}", t("global setting", "ustawienie globalne"), motd_label(client));
    vec![
        ((None, false), default_label(&default)),
        ((Some(Motd::Changed), false), t("Only when changed", "Tylko po zmianie").into()),
        ((Some(Motd::Always), false), t("Always show on connect", "Zawsze pokazuj po połączeniu").into()),
        ((Some(Motd::Never), false), t("Don't show again (this server)", "Nie pokazuj ponownie (ten serwer)").into()),
        ((None, true), t("Don't show again (all servers)", "Nie pokazuj ponownie (wszystkie serwery)").into()),
    ]
}

/// The notification settings of one level, a row for each.
pub fn rules<'a>(own: Rules, above: Option<Rules>, has_channels: bool, has_private: bool) -> Element<'a, Message> {
    let applied = own.or(above.unwrap_or_default());
    let on_off = [(true, t("Enabled", "Włączone").to_string()), (false, t("Disabled", "Wyłączone").to_string())];
    let modes = [
        (Channels::Mentions, t("Mentions only", "Tylko wzmianki").to_string()),
        (Channels::All, t("All messages", "Wszystkie wiadomości").to_string()),
        (Channels::Off, t("Disabled", "Wyłączone").to_string()),
    ];
    let tones = [
        (Tone::Chime, t("Harmonic Chime", "Harmonijny dzwonek").to_string()),
        (Tone::Ping, t("Crisp Ping", "Wyraźny ping").to_string()),
        (Tone::Bell, t("Warm Bell", "Ciepły dzwonek").to_string()),
        (Tone::Pop, t("Bubble Pop", "Bąbelkowy pop").to_string()),
        (Tone::Marimba, "Marimba".to_string()),
        (Tone::Glass, t("Glass Tap", "Szklane stuknięcie").to_string()),
    ];
    let pauses = [0, 1, 2, 3, 5, 10, 30, 60].map(|seconds| (seconds, format!("{seconds} s")));
    let line = |image, label, control: Element<'a, Message>| {
        let label = row![icon(image, 14.0, colors().faint), text(label).size(12).font(SEMIBOLD).color(colors().strong).wrapping(WRAP)]
            .spacing(6)
            .align_y(Center);
        let content = row![container(label).width(Fill), control].spacing(12).align_y(Center);
        column![bar(Fill, 1, colors().edge, border::radius(0)), container(content).padding([8, 0])].into()
    };
    let with_test = |tone: Option<Tone>, control| {
        let test = row![icon(PLAY_SOLID, 12.0, INDIGO), text("Test").size(12).font(MEDIUM)].spacing(6).align_y(Center);
        row![button(test).padding([7, 12]).style(outlined).on_press_maybe(tone.map(Message::TestTone)), control]
            .spacing(8)
            .align_y(Center)
            .into()
    };

    let mut lines: Vec<Element<'a, Message>> = Vec::new();
    if has_channels {
        let control = choice(&modes, own.channels, above.map(|above| above.channels), Rule::Channels);
        lines.push(line(HASH, t("Channel notifications", "Powiadomienia o kanałach"), control));
    }
    if has_private {
        let control = choice(&on_off, own.private, above.map(|above| above.private), Rule::Private);
        lines.push(line(MESSAGE, t("Private message notifications", "Powiadomienia o prywatnych wiadomościach"), control));
    }
    let control = choice(&on_off, own.sound, above.map(|above| above.sound), Rule::Sound);
    lines.push(line(VOLUME, t("Sound alert", "Alert dźwiękowy"), control));
    if applied.sound == Some(true) && has_channels {
        let control = choice(&tones, own.tone, above.map(|above| above.tone), Rule::Tone);
        lines.push(line(VOLUME, t("Channel sound", "Dźwięk kanałów"), with_test(applied.tone, control)));
    }
    if applied.sound == Some(true) && has_private {
        let control = choice(&tones, own.private_tone, above.map(|above| above.private_tone), Rule::PrivateTone);
        lines.push(line(VOLUME, t("Private message sound", "Dźwięk prywatnych wiadomości"), with_test(applied.private_tone, control)));
    }
    let control = choice(&pauses, own.cooldown, above.map(|above| above.cooldown), Rule::Cooldown);
    lines.push(line(CLOCK, t("Pause between notifications", "Przerwa między powiadomieniami / limit"), control));
    let control = choice(&on_off, own.popup, above.map(|above| above.popup), Rule::Popup);
    lines.push(line(BELL, t("Desktop notification", "Powiadomienie na pulpicie"), control));
    let control = choice(&on_off, own.taskbar, above.map(|above| above.taskbar), Rule::Taskbar);
    lines.push(line(MONITOR, t("Taskbar alert", "Alert na pasku zadań"), control));
    column(lines).into()
}

/// A list of values. With `above`, the first one is "Default" and shows what it stands for.
fn choice<'a, T: Copy + PartialEq + 'static>(
    values: &[(T, String)],
    own: Option<T>,
    above: Option<Option<T>>,
    rule: fn(Option<T>) -> Rule,
) -> Element<'a, Message> {
    let default = above.map(|above| {
        let value = values.iter().find(|(value, _)| Some(*value) == above).map_or("", |(_, label)| label);
        (None, format!("🌐 {}", default_label(value)))
    });
    let options = default.into_iter().chain(values.iter().map(|(value, label)| (Some(*value), label.clone()))).collect();
    pick(options, &own, move |value| Message::Rule(rule(value))).into()
}

type Pick<'a, T> = pick_list::PickList<'a, Choice<T>, Vec<Choice<T>>, Choice<T>, Message>;
/// A list of labelled values with one chosen.
pub fn pick<'a, T: Clone + PartialEq + 'static>(options: Vec<(T, String)>, chosen: &T, message: impl Fn(T) -> Message + 'a) -> Pick<'a, T> {
    let options: Vec<Choice<T>> = options.into_iter().map(|(value, label)| Choice(value, label)).collect();
    let selected = options.iter().find(|option| option.0 == *chosen).cloned();
    pick_list(options, selected, move |option| message(option.0))
        .padding([7, 12])
        .text_size(12)
        .font(SEMIBOLD)
        .style(|_, status| {
            let active = !matches!(status, pick_list::Status::Active);
            pick_list::Style {
                text_color: colors().title,
                placeholder_color: colors().muted,
                handle_color: colors().title,
                background: colors().input.into(),
                border: border::rounded(4).width(1).color(if active { colors().accent } else { colors().line }),
            }
        })
        .menu_style(|_| menu::Style {
            background: colors().menu.into(),
            border: border::rounded(8).width(1).color(colors().line),
            text_color: colors().strong,
            selected_text_color: colors().on_accent,
            selected_background: colors().accent.into(),
            shadow: Shadow::default(),
        })
}

#[derive(Clone, PartialEq)]
pub struct Choice<T>(pub T, pub String);

impl<T> std::fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

/// A framed group of settings.
pub fn setting<'a>(content: impl Into<Element<'a, Message>>) -> container::Container<'a, Message> {
    container(content)
        .padding(14)
        .width(Fill)
        .style(|_| container::background(colors().card).border(border::rounded(8).width(1).color(colors().edge)))
}

/// A setting that is on or off.
pub fn switch<'a>(label: &'a str, about: &'a str, value: bool, message: impl Fn(bool) -> Message + 'a) -> Element<'a, Message> {
    let texts = column![text(label).font(SEMIBOLD).color(colors().strong), text(about).size(12).color(colors().muted).wrapping(WRAP)]
        .spacing(2)
        .width(Fill);
    setting(row![texts, toggle(value, message)].spacing(12).align_y(Center)).into()
}

/// The switch of Windows 11.
pub fn toggle<'a>(value: bool, message: impl Fn(bool) -> Message + 'a) -> Element<'a, Message> {
    let off = Paint { back: Color::TRANSPARENT, frame: colors().outline, knob: colors().outline };
    let on = Paint { back: colors().accent, frame: colors().accent, knob: colors().on_accent };
    motion::switch(value, off, on, message)
}

/// A setting with an icon, an explanation and a control below.
pub fn card_with<'a>(
    image: &'static [u8],
    label: &'a str,
    about: &'a str,
    control: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let heading = row![icon(image, 16.0, INDIGO), text(label).font(SEMIBOLD).color(colors().strong)].spacing(8).align_y(Center);
    setting(column![heading, text(about).size(12).color(colors().muted).wrapping(WRAP), control.into()].spacing(10)).into()
}
