# Luna IRC v0.3.5-20

## Nowości
- Natywna wersja Luny na Windows i Linuksa. Instaluje się razem z tą aktualizacją. Nie ma w środku przeglądarki i zajmuje dużo mniej pamięci (w teście ok. 14 MB z 300 wiadomościami na ekranie).
- Wersję zmienisz w Ustawienia → Aplikacja. Historia, prywatne rozmowy, reakcje, zakładki, serwery i ustawienia przechodzą w obie strony.
  ![Przycisk „Uruchom wersję natywną” w ustawieniach](https://raw.githubusercontent.com/M455YN/diIRC/v0.3.5-20/docs/screenshots/0.3.5-20/switch-to-native.jpg)
- Skrót Luny otwiera ostatnio wybraną wersję.
- Każda wersja aktualizuje się osobno, więc po przełączeniu okno aktualizacji może pojawić się jeszcze raz.

# Wersja natywna

## Nowości
- Wygląda prawie jak wersja Tauri i ma większość jej funkcji: odpowiedzi, reakcje, zakładki, załączniki, podglądy linków, powiadomienia, rozszerzenia.
  ![Kanał z obrazkiem, reakcjami i odpowiedzią](https://raw.githubusercontent.com/M455YN/diIRC/v0.3.5-20/docs/screenshots/0.3.5-20/native-chat.jpg)
- Możesz mieć kilka rozmów obok siebie. Przeciągnij rozmowę z listy po lewej na brzeg czatu.
  ![Trzy rozmowy obok siebie](https://raw.githubusercontent.com/M455YN/diIRC/v0.3.5-20/docs/screenshots/0.3.5-20/native-tiles.jpg)
- Ctrl+K szuka też w treści wiadomości, także starszych.
  ![Wyniki wyszukiwania słowa „spotkanie”](https://raw.githubusercontent.com/M455YN/diIRC/v0.3.5-20/docs/screenshots/0.3.5-20/native-quick-search.jpg)
- Animowane GIF-y, WebP i awatary ruszają się tylko wtedy, gdy są widoczne i okno Luny jest aktywne.
- Logowanie na konto przez SASL.
- Po połączeniu pobiera wiadomości, które Cię ominęły, jeśli serwer obsługuje `chathistory`.

## Znane braki
- Nie odtwarza filmów.
- Nie ma notatek ani surowego logu.

# Wersja Tauri

## Nowości
- Link do wpisu na X pokazuje autora, treść i zdjęcia.

## Poprawki
- Kliknięcie zakładki do starszej, niewczytanej wiadomości nic nie robiło. Teraz przenosi do niej.
