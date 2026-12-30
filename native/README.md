# Natywna Luna – przewodnik po kodzie

Klient IRC w Rust z biblioteką [Iced](https://iced.rs), bez webview. Wygląda i działa jak wersja Tauri, a historię rozmów mają wspólną.

## Uruchamianie

W tym folderze. Na Windowsie potrzebne są Visual Studio Build Tools z kompilatorem C++. Jeśli `cargo` nie znajduje kompilatora, użyj konsoli „x64 Native Tools”.

| Co | Polecenie |
|---|---|
| Uruchomienie | `cargo run` |
| Testy | `cargo test` |
| Wersja release | `cargo build --release` |
| Formatowanie kodu | `cargo fmt` |

Przed próbami ustaw zmienną `LUNA_NATIVE_DATA` na pusty folder. Bez niej program używa prawdziwych serwerów i historii. Serwer IRC do prób uruchamia `npm run devtools:irc` w głównym folderze.

## Jak to działa

1. Kliknięcie, klawisz albo wiadomość z serwera staje się wartością `Message` (`message.rs`).
2. `App::handle` (`actions.rs`) zmienia stan programu. Stan trzymają `App` i `Session` (jeden serwer) w `main.rs`.
3. `view.rs` rysuje okno na podstawie stanu. Sam niczego nie zmienia.

Wiadomości z serwera idą tak: `connection.rs` → `online.rs` → `Model::receive` (`model/receive.rs`).

## Co zmienić, gdzie szukać

| Chcę zmienić | Zachowanie | Wygląd |
|---|---|---|
| Co robi kliknięcie lub klawisz | `actions.rs` | |
| Łączenie z serwerem | `online.rs`, `connection.rs`, `negotiation.rs` | |
| Co robi wiadomość z serwera | `model/receive.rs`, `model/catchup.rs` | |
| Wysyłanie i komendy `/` | `sending.rs`, `commands.rs` | |
| Wiadomość na czacie | `markdown.rs`, `reply.rs`, `reactions.rs` | `view/message.rs`, `view/markdown.rs`, `view/message_menu.rs` |
| Pole pisania i załączniki | `composer.rs`, `upload.rs` | `view/composer.rs` |
| Obrazki, filmy, tweety | `media.rs` i `media/`, `film.rs`, `picture.rs` | `view/preview.rs` |
| Szukanie i Ctrl+K | `finding.rs`, `search.rs`, `quick.rs` | `view/search.rs`, `view/quick.rs` |
| Kanały | `channels.rs` | `view/channels.rs` |
| Osoby | `model/people.rs`, `actions.rs` (`act`), `ignore.rs` | `view/person.rs` |
| Ustawienia programu | `settings.rs`, `servers.rs` (zapis) | `view/settings.rs`, `view/controls.rs` |
| Okno serwera | `form.rs` | `view/form.rs` |
| Powiadomienia i dźwięki | `alerts.rs`, `popup.rs`, `tone.rs` | |
| Awatary i funkcje Luny | `luna.rs`, `features.rs`, `face.rs`, `media/small.rs` | `view/features.rs` |
| Surowy log | `raw_log.rs`, `connection.rs` (`Sender`) | `view/raw_log.rs` |
| Notatki | `notes.rs` | `view/notes.rs` |
| Rozszerzenia | `extensions/` | `view/features.rs` |
| Kafelki | `tiles.rs`, `drag.rs` | `view.rs` |
| Historia na dysku | `history.rs`, `model/past.rs` | |
| Przejście między wersjami | `handover.rs` | |
| Aktualizacje i lista zmian | `update.rs`, `changelog.rs` | `view/changelog.rs` |
| Kolory | | `view/palette.rs` |
| Przyciski, ikony, pola | `motion.rs` (animacje), `on_hover.rs` (przyciski po najechaniu na wiadomość) | `view/widgets.rs` |
| Małe okna z pytaniem | | `view/dialogs.rs` |

Każdy plik zaczyna się od opisu, co w nim jest. Testy są na końcu plików albo obok, w `tests.rs`.

## Zasady

- Teksty piszemy w obu językach: `t("Send", "Wyślij")`.
- Okno musi działać płynnie, więc pliki, sieć i obrazki obsługujemy w tle (`Task::perform`).
- Pliki zapisuje też wersja Tauri. Zmiana ich formatu wymaga zmiany w obu.
- `vendor/iced_tiny_skia` to poprawiona kopia biblioteki rysującej. Nasze zmiany mają dopisek `Luna:`.

## Jak dodać nową czynność

1. Dodaj wariant do `Message` w `message.rs`.
2. Obsłuż go w `App::handle` w `actions.rs`. Jeśli to więcej niż kilka linii, zrób osobną funkcję.
3. Wyślij go z przycisku w `view`: `.on_press(Message::NowaCzynnosc)`.
