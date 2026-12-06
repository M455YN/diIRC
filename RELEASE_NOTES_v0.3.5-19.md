# Luna IRC v0.3.5-19

## Nowości
- **Ignorowani użytkownicy: ukryta wiadomość z opcją „Pokaż mimo to”.** Zamiast znikać bez śladu, wiadomość od ignorowanej osoby zamienia się w jedną dyskretną linię z przyciskiem, którym odsłonisz ją pojedynczo. Odsłonięta wiadomość dostaje własny nagłówek, żeby nie wyglądała na część poprzedniej.
- **Ignorowane wiadomości nie przeszkadzają.** Nie powiadamiają, nie liczą się jako nieprzeczytane i nie otwierają prywatnych czatów. Powiadomienia (NOTICE), CTCP i informacje o pisaniu od ignorowanych nadal są odrzucane.
- **Ignorowanie z menu kontekstowego.** Nowa pozycja „Add to ignored” / „Remove from ignored” przy użytkowniku dodaje lub usuwa jego nick z listy ignorowanych.
- **Spójne maski.** Frontend i backend używają teraz tych samych reguł dopasowania masek (`nick`, `nick!user@host`, `user@host`, `@host`, `*`, `?`).
