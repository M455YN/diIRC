# Luna IRC v0.3.5-20

## Nowości

### Natywna wersja dla Windows i Linuksa

Wprowadzono natywną wersję Luny, która jest instalowana razem z aktualizacją. W przeciwieństwie do wersji Tauri nie korzysta z wbudowanej przeglądarki, dzięki czemu zużywa znacznie mniej pamięci. W testach wykorzystanie pamięci wynosiło około 14 MB przy 300 wiadomościach wyświetlonych na ekranie.

Po aktualizacji Luna jednorazowo zapyta o możliwość przejścia na wersję natywną. Możliwe jest również pozostanie przy dotychczasowej wersji i zmiana decyzji w dowolnym momencie w sekcji Ustawienia → Aplikacja.

![Okno „Wypróbuj lżejszą Lunę” z porównaniem zużycia RAM-u](https://raw.githubusercontent.com/M455YN/diIRC/v0.3.5-20/docs/screenshots/0.3.5-20/native-offer.jpg)

Przełączanie między wersjami nie wymaga ręcznego przenoszenia danych. Obie wersje współdzielą historię wiadomości, prywatne rozmowy, reakcje, zakładki, listę serwerów i ustawienia.

![Przycisk „Uruchom wersję natywną” w ustawieniach](https://raw.githubusercontent.com/M455YN/diIRC/v0.3.5-20/docs/screenshots/0.3.5-20/switch-to-native.jpg)

Skrót Luny automatycznie uruchamia ostatnio używaną wersję. Należy pamiętać, że każda wersja aktualizuje się niezależnie, dlatego po przełączeniu może ponownie pojawić się okno aktualizacji.

# Wersja natywna

## Nowości

- Wielokrotne widoki rozmów - umożliwiono wyświetlanie kilku rozmów obok siebie. Aby otworzyć dodatkowy widok, wystarczy przeciągnąć wybraną rozmowę z listy po lewej stronie na krawędź czatu.
  ![Trzy rozmowy obok siebie](https://raw.githubusercontent.com/M455YN/diIRC/v0.3.5-20/docs/screenshots/0.3.5-20/native-tiles.jpg)
- Rozszerzone wyszukiwanie - skrót `Ctrl+K` umożliwia teraz przeszukiwanie również treści wiadomości, w tym starszych wpisów.
  ![Wyniki wyszukiwania słowa „spotkanie”](https://raw.githubusercontent.com/M455YN/diIRC/v0.3.5-20/docs/screenshots/0.3.5-20/native-quick-search.jpg)
- Optymalizacja animacji - GIF-y, WebP i animowane awatary odtwarzają się wyłącznie wtedy, gdy są widoczne na ekranie, a okno Luny pozostaje aktywne. Ogranicza to niepotrzebne zużycie zasobów.
- Logowanie przez SASL - dodano możliwość uwierzytelniania na konto IRC za pomocą mechanizmu SASL.
- Historia wiadomości - po połączeniu z serwerem Luna automatycznie pobiera wiadomości wysłane podczas nieobecności użytkownika, jeśli serwer obsługuje rozszerzenie `chathistory`.

Wersja natywna oferuje już większość funkcji znanych z wersji Tauri, w tym odpowiedzi, reakcje, zakładki, notatki, załączniki, podglądy linków, powiadomienia i rozszerzenia.

![Kanał z obrazkiem, reakcjami i odpowiedzią](https://raw.githubusercontent.com/M455YN/diIRC/v0.3.5-20/docs/screenshots/0.3.5-20/native-chat.jpg)

## Znane ograniczenia

- Brak obsługi odtwarzania filmów.

# Wersja Tauri

## Nowości

- Rozszerzone podglądy X - linki do wpisów na platformie X wyświetlają teraz autora, treść wpisu oraz dołączone zdjęcia.
  ![Podgląd wpisu z X na czacie](https://raw.githubusercontent.com/M455YN/diIRC/v0.3.5-20/docs/screenshots/0.3.5-20/tauri-x-preview.jpg)

## Poprawki

- Nawigacja po zakładkach - naprawiono problem, przez który kliknięcie zakładki prowadzącej do starszej, jeszcze niewczytanej wiadomości nie powodowało żadnej reakcji. Teraz Luna prawidłowo przechodzi do wskazanej wiadomości.
