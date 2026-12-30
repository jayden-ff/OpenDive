<div align="center">
<img src="assets/logo.png" width="96" alt="">

# OpenDive

**Control your computer by voice or text, with the AI you already have.**

A free, open-source alternative to OpenAI Skydive, written in Rust. Windows first, with macOS and Linux support.

[Deutsch](#deutsch) · [Install](#install) · [Connect Claude](#use-claude-without-an-api-key) · [Other models](#other-models-and-apis) · [Speed](#speed) · [Safety](#safety)
</div>

> **Early version.** The automated tests run on Windows, macOS and Linux, including [real programs on a Windows desktop](scripts/desktop-test.py). Few people have used the app so far, and the installer is not signed.

Say “Open YouTube and find a guitar tutorial”. OpenDive starts opening YouTube while you are still speaking, reads the controls on the screen, and clicks and types for you. Press **Esc** to stop it.

<div align="center">
<img src="assets/flying-logo.gif" width="480" alt="The OpenDive logo flies to a button, clicks it and flies on to the next one">
</div>

A small logo flies along and shows where OpenDive clicks, listens and works. Clicks go through it, and you can turn it off with **Flying logo** in the settings.

## Install

**Windows:** download `OpenDive-Setup.exe` from [Releases](https://github.com/jayden-ff/OpenDive/releases) and open it. Windows SmartScreen warns about unsigned apps. Compare the SHA-256 on the release page first if you want to be sure.

**Updates:** OpenDive looks for a new version every six hours, downloads it and checks its SHA-256. It is installed when you quit, or at once with **Install and restart** under **Settings → Updates**. You don't have to download anything again.

**From source:** install [Rust](https://rustup.rs), then run

```sh
cargo build --release --locked -p opendive-app
```

Linux needs a few system packages, listed in the [Linux guide](docs/linux.md).

Press **Alt+Shift+Space** to talk, or type in the app.

## Use Claude without an API key

You need a Claude plan that includes Claude Code. OpenDive never sees your password or token: you sign in to Anthropic's own app, and your plan's limits apply.

**1. Let Claude use your computer (recommended).** This adds OpenDive as a tool to Claude:

```sh
opendive connect claude           # Claude Code
opendive connect claude-desktop   # Claude Desktop, restart it afterwards
```

The installed program is `%LOCALAPPDATA%\Programs\OpenDive\opendive.exe`. Then ask Claude, for example, “Open the calculator and work out 57 × 8”. `opendive connect all` also covers Codex, Cursor, OpenCode and Antigravity.

**2. Let OpenDive use Claude Code.** Install and sign in to [Claude Code](https://code.claude.com/docs), then choose **Claude Code** in OpenDive under **Settings → Providers**. This gives you voice control and the notch. OpenDive starts the unmodified `claude` program on your computer.

Anthropic [does not allow](https://code.claude.com/docs/en/legal-and-compliance) other apps to offer a Claude login or to route requests through plan credentials for their users. The first way keeps Claude in charge and is the safer choice. If you build a product on top of OpenDive, use an API key.

**Which Claude model?** **Automatic** is the default: Haiku for quick tasks, Sonnet when you ask it to compare, summarize or research something, Opus for larger work such as a presentation. If a task gets stuck, the next stronger model helps. You can also choose one model under **Settings → Model**.

## Other models and APIs

Choose one under **Settings → Providers** and test it with **Test API**. You can save several API connections and switch between them.

| Type | Options |
| --- | --- |
| Your existing plan | Claude Code, ChatGPT through Codex, Antigravity, Cursor, OpenCode, Grok, Kiro, Pi |
| API key | Anthropic, OpenAI, Gemini |
| OpenAI-compatible | Groq, Cerebras, Fireworks, OpenRouter, DeepInfra, Mistral, DeepSeek, or any address you enter |
| On your computer | Ollama, LM Studio |

API keys are stored in OpenDive's local configuration file. Keep that file private.

**Your own headers and fields.** Under **Extra request options** you can add JSON for services with special needs. `null` removes a field that OpenDive would send:

```json
{"headers": {"X-Title": "OpenDive"}, "body": {"provider": {"sort": "throughput"}, "temperature": null}}
```

A key is optional for addresses you enter yourself.

## Everyday requests without a model

These run directly on your computer, in German and English, and also as parts of a longer sentence:

| | Say, for example |
| --- | --- |
| Sound and screen | “Volume to 30 percent” · „Mach den Ton aus“ · „Mach den Bildschirm heller“ · “Dark mode on” |
| Windows | „Schieb das Fenster nach links“ · „Zeig den Desktop“ · „Mach einen Screenshot“ · „Sperr den Computer“ |
| Timers | “Remind me in 10 minutes about the pizza” · „Stell einen Timer auf 5 Minuten“ |
| Web | „Spiel Bohemian Rhapsody auf YouTube“ · „Wie wird das Wetter morgen in Köln?“ · „Route nach Hamburg“ · „Übersetze Guten Morgen auf Spanisch“ |
| Start something | „Öffne die Bluetooth-Einstellungen“ · „Neues Dokument“ · „Neue Mail“ · „Öffne spiegel.de“ |
| Take back | „Mach das rückgängig“ · “Undo everything” |
| Answers | „Was ist 15 Prozent von 80?“ · „Wie spät ist es?“ |
| Dictation | „Diktiere Wir sehen uns morgen“ types into the text field you are in |

Volume, brightness, dark mode and locking work on Windows only.

## Shortcuts: do it once, repeat it without a model

When Claude has finished a task with `desktop_run`, ask it to save the steps. Parts that change become values:

```sh
opendive shortcut                              # list them
opendive shortcut order who=Ida amount=2       # run one, no model involved
opendive shortcut order --delete
```

They are stored as readable JSON in `shortcuts.json` next to the settings.

## Speed

**It acts while you are still speaking.** “Open YouTube | and search for cats | and then open the calculator” is split into parts, in English and German. A part starts as soon as the next one begins, without a model. Keys that change something, such as closing a tab, wait until you have finished. Everything OpenDive does not fully understand goes to the model, together with what is already done. You can watch the timing with a simulated voice:

```sh
opendive speak "Öffne YouTube und such nach Katzen und dann öffne den Rechner"
```

Measured on a Windows desktop at GitHub with a simulated voice (150 words per minute, 0.3 s for recognition), no model:

| “Öffne Wikipedia · und such nach Berlin · und dann scroll runter” | Started after |
| --- | ---: |
| Wikipedia opens | 1.5 s |
| The search runs | 3.5 s |
| *The speaker finishes* | *4.0 s* |
| The page scrolls | 4.5 s |

**Loose sentences work, too.** “Go to Chrome, look for facts about the Eiffel Tower and open Paint, draw it and write a profile” opens Chrome, the search and Paint while you are still speaking. Programs, sites and searches are picked out of the sentence wherever they are, with filler words, pauses and German word order (“kannst du mir mal YouTube aufmachen”). No part waits for another one, and the drawing and writing go to the model.

**Claude plans while you speak, too.** For everything else, OpenDive asks Claude for a complete plan each time a few more words arrive, up to two at a time. Claude marks the steps that stay right however the sentence goes on. Harmless ones, such as opening a page, run at once. Steps that type, change or send something wait until you have finished. The plan for the whole sentence is often on its way before OpenDive is sure that you have stopped. When the words change, only the reply is interrupted, so Claude keeps running. Hooks and `CLAUDE.md` files of your Claude Code are left out here, because they would run with every request.

Measured on Linux with a simulated voice (150 words per minute) and a stand-in for Claude that starts its reply after 0.9 s. A real reply took 0.6 to 1.8 s to start on one Windows laptop:

| | Before | Planning ahead |
| --- | ---: | ---: |
| “Finde heraus wie hoch der Eiffelturm ist · und zeig mir dann Hotels in der Nähe” (6.0 s): search opens | 5.1–6.5 s | 4.4 s |
| Same sentence: hotels open | 8.1–8.8 s | 7.7 s |
| “Ich brauche einen günstigen Flug von Köln nach Rom im März” (4.4 s): flights open | 7.0–7.1 s | 6.0 s |

On a Windows desktop at GitHub, with the same voice and stand-in, the search for the Eiffel Tower opened after 4.7 s and the hotels after 7.7 s.

The first reply of a new Claude process takes about a second longer than the later ones. So OpenDive gives two of them the instructions before you say anything, and a plan that is ready hands its process to the next one. In a test with a stand-in for Claude and a sentence of 6 s, this opened the first page after 4.4 s instead of 5.9 s and finished after 8.7 s instead of 10.0 s.

This uses more of your plan's limits, at most 9 short requests for one sentence and one for each new process. Turn it off with **Settings → Model → Plan while you speak**. It works with Claude Code only so far.

With a real German recording and the real recognizer on that computer, without a graphics card, Wikipedia opens after 1.1–1.2 s. A sentence with three parts that takes 3.3 s to say is done after 4.6–5.1 s.

Most of the waiting in computer control is model round trips, so OpenDive avoids them:

- **Local commands need no model.** “Scroll down”, “open the calculator” or “close tab” run directly. This also works in German, Russian, Arabic, Romanian and Indonesian.
- **It reads controls, not only pixels.** The accessibility tree gives the model names and positions as text. Screenshots are the fallback.
- **Claude can send up to 25 actions in one call** with `desktop_run`. Each step waits for its own control instead of a fixed delay, and the batch stops if the screen is no longer what Claude saw.

Measured with a small test window on Linux, debug build, without a model:

| 5 actions (type, 3 clicks, 1 toggle) | On the computer | Model turns |
| --- | ---: | ---: |
| One call per action | about 0.7 s | 5 |
| One `desktop_run` call | about 0.35 s | 1 |

Repeat it with [`scripts/bench-mcp.py`](scripts/bench-mcp.py). Real tasks take longer, because the model's own response time comes on top.

## Safety

OpenDive can click and type anything you can, so:

- **Esc** stops it.
- **“Undo that”** or „Mach das rückgängig“ takes back the last command: it closes what was opened, removes typed text, scrolls back and restores settings. “Undo everything” covers the last five minutes. It tells you what cannot be undone, such as a message that was sent. If OpenDive has done nothing, it presses Ctrl+Z.
- It asks before it presses buttons that send, buy, publish or delete. It recognises these in English, German, Polish and Romanian. This is based on the button's label and can miss some.
- **Settings → Controls → Act at once, without asking** turns the questions off. OpenDive then also types and clicks while you are still speaking, and can send, buy or delete without asking. In a test with a stand-in for Claude it typed after 5.4 s instead of 8.3 s, and the task was done after 9.3 s instead of 9.9 s.
- It types only into the program it has just been working in, and never into a document that was already open with content the model has not seen.
- Password fields are hidden from the model, and you can exclude apps.
- Speech is transcribed on your computer. Your request, the visible controls and screenshots go to the model you chose. With Ollama or LM Studio they stay on your computer.

Text on a web page can try to trick an AI. Watch it when it works with content you don't trust.

## Development

```sh
cargo test --locked --workspace
```

| Crate | Purpose |
| --- | --- |
| `opendive-core` | Settings, languages, task steering, traces |
| `opendive-uia` | Reads and operates controls |
| `opendive-cursor` | Mouse, keyboard, screenshots, overlays |
| `opendive-providers` | Connections to models |
| `opendive-voice` | Microphone and speech recognition |
| `opendive-agent` | The agent loop and its tools |
| `opendive-app` | The app, command line and MCP server |

## Credits and license

[MIT](LICENSE). OpenDive is based on [BUA Dive](https://github.com/AliSharjeell/BUADive) by Ali Sharjeel, which did most of the groundwork. OpenDive adds batched actions and screenshots over MCP, Claude Desktop setup, acting on sentences while they are spoken, everyday requests without a model, the flying logo, German voice commands, shortcuts and safeguards for typing.

The interface uses [Atkinson Hyperlegible Next](https://www.brailleinstitute.org/freefont/) under the [SIL Open Font License](assets/fonts/AtkinsonHyperlegibleNext-OFL.txt).

OpenDive is not affiliated with OpenAI or Anthropic. Other projects also use the name OpenDive.

---

## Deutsch

OpenDive steuert deinen Computer per Sprache oder Text, mit der KI, die du schon hast. Kostenlos und Open Source.

1. `OpenDive-Setup.exe` unter [Releases](https://github.com/jayden-ff/OpenDive/releases) laden und öffnen. Der Installer ist noch nicht signiert, deshalb warnt Windows.
2. **Claude ohne API-Key:** `opendive connect claude` für Claude Code oder `opendive connect claude-desktop` für die Claude-App ausführen. Danach kann Claude deinen PC bedienen. Es gelten die Limits deines Claude-Abos.
3. **Andere APIs:** in OpenDive unter **Settings → Providers** auswählen, Schlüssel eintragen, testen.
4. **Alt+Umschalt+Leertaste** zum Sprechen, **Esc** zum Stoppen.

OpenDive handelt schon, während du sprichst: Bei „Öffne YouTube und such nach Katzen und dann öffne den Rechner“ startet jeder Teil, sobald der nächste beginnt.

Freie Aufgaben plant Claude ebenfalls schon beim Sprechen. Harmlose Schritte wie das Öffnen einer Seite passieren sofort, alles andere wartet, bis du ausgeredet hast. Das verbraucht mehr von deinem Claude-Limit und lässt sich unter **Settings → Model** abschalten. Dort steht auch das Modell: **Automatic** nimmt Haiku und bei schweren Aufgaben Sonnet oder Opus.

Neue Versionen lädt OpenDive selbst herunter und installiert sie beim Beenden oder über **Settings → Updates**.

Ohne Modell und damit sofort gehen zum Beispiel „Öffne den Taschenrechner“, „Scroll runter“, „Tab schließen“, „Mach den Ton aus“, „Stell einen Timer auf 5 Minuten“ und „Spiel Bohemian Rhapsody auf YouTube“. Ein kleines Logo fliegt mit und zeigt, wo OpenDive gerade arbeitet.
