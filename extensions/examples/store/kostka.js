/* luna-extension
{
  "id": "kostka",
  "name": "Kostka",
  "version": "1.0.0",
  "author": "Luna IRC",
  "description": "Rzuca kośćmi: /kostka, /kostka 20 albo /kostka 2k6+3. Bez dostępu do sieci.",
  "api": 1,
  "permissions": { "network": [] },
  "settings": [
    { "key": "dice", "label": "Domyślny rzut", "type": "text", "placeholder": "1k6", "default": "1k6" },
    { "key": "details", "label": "Pokazuj wynik każdej kości", "type": "boolean", "default": true }
  ]
}
*/

// "20", "k20", "2k6+3" or "2d6-1"; null when it is not a roll.
function parse(text) {
  const found = /^(?:(\d*)[kd])?(\d+)([+-]\d+)?$/i.exec(text.replace(/\s/g, ""));
  if (!found) return null;
  const count = Number(found[1] || 1);
  const sides = Number(found[2]);
  const bonus = Number(found[3] || 0);
  if (count < 1 || count > 20 || sides < 2 || sides > 1000 || Math.abs(bonus) > 1000) return null;
  return { count, sides, bonus };
}

function roll({ count, sides, bonus }, details) {
  const dice = Array.from({ length: count }, () => 1 + Math.floor(Math.random() * sides));
  const sum = dice.reduce((all, one) => all + one, bonus);
  const sign = bonus > 0 ? "+" + bonus : bonus || "";
  const parts = details && (count > 1 || bonus) ? " (" + dice.join(" + ") + (bonus ? (bonus > 0 ? " + " : " - ") + Math.abs(bonus) : "") + ")" : "";
  return "🎲 " + count + "k" + sides + sign + ": " + sum + parts;
}

luna.commands.register("kostka", "Rzuca kośćmi, np. /kostka 2k6+3", async (args) => {
  const { dice, details } = await luna.settings.get();
  const wanted = parse(args.trim() || dice || "1k6");
  if (!wanted) {
    await luna.ui.dialog({
      title: "Nie rozumiem tego rzutu",
      text: "Wpisz np. /kostka, /kostka 20 albo /kostka 2k6+3.\nNajwyżej 20 kości, od 2 do 1000 ścianek.",
      buttons: [{ id: "ok", label: "Zamknij", primary: true }],
    });
    return;
  }
  for (;;) {
    const result = roll(wanted, details);
    const { button } = await luna.ui.dialog({
      title: result,
      sendText: result, // adds a button that sends it to the chat; nothing is sent without that click
      buttons: [
        { id: "again", label: "Rzuć ponownie" },
        { id: "ok", label: "Zamknij", primary: true },
      ],
    });
    if (button !== "again") return;
  }
});
