//! The window with the notes of all versions, like `changelog-modal.tsx`.

use std::collections::HashSet;

use iced::widget::column;

use super::*;
use crate::changelog::{Do, Notes, Part, Window};
use crate::settings::Looking;

pub fn view<'a>(window: &'a Window, client: &'a Client, media: &'a Media, revealed: &'a HashSet<String>) -> Element<'a, Message> {
    let act = Message::Changelog;
    let current = update::current();
    let sign = container(icon(HISTORY, 20.0, INDIGO)).center(40);
    let sign =
        sign.style(|_| container::background(INDIGO.scale_alpha(0.2)).border(border::rounded(12).width(1).color(INDIGO.scale_alpha(0.2))));
    let version = container(text(format!("v{current}")).size(12).font(Font::MONOSPACE).color(colors().muted)).padding([2, 8]);
    let version = version.style(|_| container::background(colors().card).border(border::rounded(12).width(1).color(colors().line)));
    let names = column![
        row![text(t("Release notes", "Zmiany wersji")).size(18).font(BOLD).color(colors().title), version].spacing(8).align_y(Center),
        text(t("Release notes and update history for Luna IRC", "Informacje o wydaniach i historia aktualizacji Luna IRC"))
            .size(12)
            .color(colors().muted),
    ];
    let outcome = match &window.looking {
        Looking::Done(Ok(())) => Some(text(t("You are up to date", "Masz najnowszą wersję")).color(colors().online)),
        Looking::Done(Err(error)) => Some(text(error).color(ROSE).wrapping(WRAP)),
        _ => None,
    };
    let look = if let Some(release) = &window.found {
        let label = format!("{} v{}", t("Update to", "Zaktualizuj do"), release.version);
        button(text(label).font(MEDIUM)).padding([9, 16]).style(filled(INDIGO, Color::WHITE)).on_press(act(Do::Offer))
    } else if matches!(window.looking, Looking::Now) {
        secondary(t("Checking for updates...", "Sprawdzanie aktualizacji..."))
    } else {
        secondary(t("Check for updates", "Sprawdź aktualizacje")).on_press(act(Do::Look))
    };
    let again = window.loading.is_none().then_some(act(Do::Load));
    let refresh = motion::turning(REFRESH, 16.0, if window.loading.is_some() { INDIGO } else { colors().muted }, window.loading);
    let refresh = button(refresh).padding(8).style(flat(None, 8.0)).on_press_maybe(again.clone());
    let refresh = tooltip(refresh, tip_box(t("Refresh release notes", "Odśwież zmiany")), tooltip::Position::Bottom);
    let close = button(icon(X, 16.0, colors().muted)).padding(8).style(flat(None, 8.0)).on_press(Message::Cancel);
    let header = row![sign, container(names).width(Fill)]
        .push(outcome.map(|text| container(text.size(12)).max_width(220)))
        .push(look)
        .push(refresh)
        .push(close);
    let header = container(header.spacing(12).align_y(Center)).padding([16, 24]);

    let middle =
        |content: iced::widget::Column<'a, Message>| container(content.spacing(12).align_x(Center)).center(Fill).padding(24).into();
    let body: Element<'a, Message> = if !window.notes.is_empty() {
        let notes = window.notes.iter().enumerate();
        let cards = notes.map(|(index, notes)| card(notes, index == 0, window.unfolded.contains(&notes.version), client, media, revealed));
        scroll(column(cards).spacing(12).padding([16, 24])).height(Fill).into()
    } else if window.loading.is_some() {
        middle(column![text(t("Loading release notes…", "Wczytywanie informacji o wydaniu…")).font(MEDIUM).color(colors().muted)])
    } else if let Some(error) = &window.error {
        middle(column![
            text(t("Unable to load release notes", "Nie udało się wczytać informacji o wydaniu")).size(16).font(BOLD).color(colors().title),
            text(error).size(12).color(colors().muted).wrapping(WRAP),
            secondary(t("Try again", "Spróbuj ponownie")).on_press_maybe(again),
        ])
    } else {
        middle(column![text(t("No release notes available", "Brak informacji o wydaniu")).font(MEDIUM).color(colors().muted)])
    };

    let state = if !window.notes.is_empty() && window.error.is_some() {
        text(t("Unable to refresh the notes", "Nie udało się odświeżyć informacji")).color(ROSE)
    } else if window.notes.iter().any(|notes| notes.version == current) {
        text(format!("{} (v{current})", t("Notes available for the current version", "Opis bieżącej wersji jest dostępny")))
            .color(colors().online)
    } else if window.notes.is_empty() {
        text("")
    } else {
        text(format!("{} v{current}", t("No notes yet for the current version", "Nie ma jeszcze opisu bieżącej wersji")))
            .color(colors().muted)
    };
    let footer = row![container(state.size(12).font(MEDIUM)).width(Fill), secondary(t("Close", "Zamknij")).on_press(Message::Cancel)];
    let footer = container(footer.align_y(Center)).padding([12, 24]);
    let edge = || bar(Fill, 1, colors().edge, border::radius(0));
    column![header, edge(), container(body).height(Fill), edge(), footer].into()
}

fn card<'a>(
    notes: &'a Notes,
    newest: bool,
    unfolded: bool,
    client: &'a Client,
    media: &'a Media,
    revealed: &'a HashSet<String>,
) -> Element<'a, Message> {
    let pill = |label, color: Color| {
        let pill = container(text(label).size(11).font(SEMIBOLD).color(color)).padding([2, 8]);
        pill.style(move |_| {
            container::background(color.scale_alpha(0.15)).border(border::rounded(12).width(1).color(color.scale_alpha(0.2)))
        })
    };
    let is_current = notes.version == update::current();
    let arrow = if unfolded { icon(CHEVRON_DOWN, 16.0, INDIGO) } else { icon(CHEVRON_RIGHT, 16.0, colors().muted) };
    let bold = Font { weight: Weight::Bold, ..Font::MONOSPACE };
    let title = row![arrow, text(format!("v{}", notes.version)).font(bold).color(colors().title)]
        .push((!notes.official).then(|| pill("Skipahead", colors().warning)))
        .push(is_current.then(|| pill(t("Current version", "Bieżąca wersja"), colors().online)))
        .push((newest && !is_current).then(|| pill(t("Latest", "Najnowsza"), colors().link)));
    let title = button(title.spacing(12).align_y(Center)).width(Fill).padding([12, 16]).style(flat(None, 11.0));
    let mut content = column![title.on_press(Message::Changelog(Do::Unfold(notes.version.clone())))];
    if unfolded {
        let parts = notes.parts.iter().enumerate().filter_map(|(index, part)| match part {
            Part::Text(text) => Some(markdown::Writer::new(text, (&notes.version, index), None, client, None, revealed).document()),
            // Without previews the address is still there to click.
            Part::Image(address) => preview(address, media, false, client)
                .filter(|_| client.previews)
                .or_else(|| Some(chat_text(vec![link_span(true, address)], colors().body))),
        });
        content = content.push(bar(Fill, 1, colors().edge, border::radius(0))).push(container(column(parts).spacing(8)).padding(16));
    }
    container(content)
        .padding(1)
        .style(|_| container::background(colors().card).border(border::rounded(12).width(1).color(colors().edge)))
        .into()
}
