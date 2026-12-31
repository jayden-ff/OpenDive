<div align="center">
<img src="assets/logo.png" width="96" alt="">

# OpenDive

**Sag, was passieren soll. Dein Computer fängt an, während du noch sprichst.**

Eine kostenlose Open-Source-Alternative zu OpenAI Skydive, die mit der KI arbeitet, die du schon hast, zum Beispiel mit deinem Claude-Abo ohne API-Key.

[Für Windows herunterladen](https://github.com/jayden-ff/OpenDive/releases/latest) · [English](README.md) · [Änderungen](CHANGELOG.md)

<a href="https://github.com/jayden-ff/OpenDive/blob/media/opendive-0.7-promo.mp4"><img src="assets/promo.webp" width="760" alt="Animierte Vorschau des Promo-Videos: Ein Pfeil zertrümmert einen Punkt, öffnet eine Suche und zeichnet den Eiffelturm, während der Satz noch gesprochen wird"></a>

[Video mit Ton ansehen](https://github.com/jayden-ff/OpenDive/blob/media/opendive-0.7-promo.mp4) (32 Sekunden, animiert, keine Bildschirmaufnahme)
</div>

„Geh auf Chrome, such nach Infos zum Eiffelturm und öffne Paint, mal ihn und mach einen Steckbrief.“ Chrome, die Suche und Paint öffnen sich, während du das sagst. Claude malt los, sobald du „und mach“ sagst, und schreibt, wenn das Bild fertig ist.

<div align="center">
<img src="assets/home.png" width="760" alt="Das OpenDive-Fenster mit Textfeld und Einstellungen">
</div>

## Loslegen

1. `OpenDive-Setup.exe` aus der [neuesten Version](https://github.com/jayden-ff/OpenDive/releases/latest) laden und öffnen. Der Installer ist noch nicht signiert, deshalb warnt Windows.
2. **Claude verbinden:** [Claude Code](https://code.claude.com/docs) installieren, dort anmelden und in OpenDive unter **Settings → Providers** auswählen. Einen API-Key brauchst du nicht, es gelten die Limits deines Abos.
3. **Alt+Umschalt+Leertaste** drücken und sprechen. **Esc** stoppt alles.

Neue Versionen lädt OpenDive selbst herunter und installiert sie beim Beenden oder über **Settings → Updates**.

## Was ohne KI-Modell geht

Diese Befehle laufen direkt auf deinem Computer, auch locker gesprochen und mitten im Satz:

| | Zum Beispiel |
| --- | --- |
| Öffnen und suchen | „Geh mal auf YouTube“ · „Such nach Infos zum Eiffelturm“ · „Öffne die Bluetooth-Einstellungen“ |
| Schließen | „Mach bitte mal Chrome zu“ · „Schließ alle Tabs“ · „Schließ alle YouTube-Tabs“ · „Schließ alle Fenster“ |
| Fenster | „Mach das Fenster klein“ · „Schieb das Fenster nach links“ · „Zeig den Desktop“ |
| Ton und Bildschirm | „Mach mal lauter“ · „Lautstärke auf 30 Prozent“ · „Mach den Dunkelmodus an“ |
| Musik und Videos | „Spiel Musik von Coldplay“ · „Such auf YouTube nach Lofi und spiel das erste Video“ |
| Web | „Wie wird das Wetter morgen in Köln?“ · „Route nach Hamburg“ |
| Timer und Antworten | „Stell einen Timer auf 5 Minuten“ · „Was ist 15 Prozent von 80?“ |
| Diktieren | „Diktiere Wir sehen uns morgen“ |
| Zurücknehmen | „Mach das rückgängig“ · „Mach alles rückgängig“ |

Alles andere plant Claude, und zwar schon, während du sprichst. Das verbraucht mehr von deinem Limit und lässt sich unter **Settings → Model** abschalten. **Automatic** nimmt Haiku und bei schweren Aufgaben Sonnet oder Opus.

## Gut zu wissen

- Whiteboards in Excalidraw, Bilder in Paint und fertige Dokumente erscheinen in einem Schritt.
- Was einmal geklappt hat, läuft mit denselben Worten beim nächsten Mal sofort und ohne KI-Modell. Ein „Nein“ direkt danach vergisst es wieder.
- Namen, die OpenDive falsch versteht, kannst du unter **Settings → Voice** eintragen, zum Beispiel „Seta Mac = Zetamac“.
- „Mach es schöner“, „nein, das andere“ oder „versuch es nochmal“ machen mit der letzten Aufgabe weiter. Sagst du etwas Neues, lässt OpenDive die alte liegen. **New session** vergisst alles Bisherige.
- Vor dem Senden, Kaufen, Veröffentlichen und Löschen fragt OpenDive nach. **Act at once, without asking** schaltet das ab.
- Sprache wird auf deinem Computer erkannt. Dein Auftrag, sichtbare Bedienelemente und Screenshots gehen an das gewählte Modell.
- Andere APIs, lokale Modelle, Shortcuts und mehr zur Sicherheit stehen in der [englischen Beschreibung](README.md), die Messwerte zum Tempo in [docs/speed.md](docs/speed.md).

[MIT-Lizenz](LICENSE). OpenDive baut auf [BUA Dive](https://github.com/AliSharjeell/BUADive) von Ali Sharjeel auf und gehört nicht zu OpenAI oder Anthropic.
