<div align="center">
<img src="assets/logo.png" width="96" alt="">

# OpenDive

**Say what you want done. Your computer starts while you are still speaking.**

A free, open-source alternative to OpenAI Skydive that works with the AI you already have, such as your Claude plan without an API key.

[Download for Windows](https://github.com/jayden-ff/OpenDive/releases/latest) · [Deutsch](README.de.md) · [Connect Claude](#use-claude-without-an-api-key) · [What it understands](#what-it-understands) · [Safety](#safety) · [Changes](CHANGELOG.md)

<a href="https://github.com/jayden-ff/OpenDive/blob/media/opendive-0.7-promo.mp4"><img src="assets/promo.webp" width="760" alt="Animated preview of the promo video: an arrow shatters a full stop, then opens a search, draws the Eiffel Tower and goes on while the sentence is still being spoken"></a>

[Watch the video with sound](https://github.com/jayden-ff/OpenDive/blob/media/opendive-0.7-promo.mp4) (32 seconds, animated, not a screen recording)
</div>

“Go to Chrome, look for facts about the Eiffel Tower and open Paint, draw it and write a profile.” Chrome, the search and Paint open while you say it. Claude starts to draw as soon as you say “and write”, and writes when the drawing is done.

- **It does not wait for you to finish.** Each part of a sentence starts as soon as it is clear, with or without Claude, with filler words, pauses and German word order. [How that works, with measured times](docs/speed.md)
- **Everyday requests need no model.** Opening, closing, searching, sound, windows, timers and music run directly on your computer.
- **It learns what worked.** The same words run at once the next time, without the model.
- **Claude without an API key.** It uses the Claude Code you are signed in to. Or choose OpenAI, Gemini, a local model or any compatible address.
- **You can always step in.** Speak again to correct it, say “undo that”, or press **Esc**.

> **Early version.** The tests run on Windows, macOS and Linux, including [real programs on a Windows desktop](scripts/desktop-test.py). Few people have used the app so far, and the installer is not signed.

<div align="center">
<img src="assets/home.png" width="760" alt="The OpenDive window with the words Say what you want done, a text field and the settings on the left">
</div>

## Install

**Windows:** download `OpenDive-Setup.exe` from the [latest release](https://github.com/jayden-ff/OpenDive/releases/latest) and open it. Windows SmartScreen warns about unsigned apps. Compare the SHA-256 on the release page first if you want to be sure.

Then press **Alt+Shift+Space** and speak, or type in the app. Speech is recognized on your computer. The recognizer (319 MB, 14 languages) is downloaded once.

**Updates** come by themselves. OpenDive looks for a new version every six hours, checks it and installs it when you quit, or at once with **Install and restart** under **Settings → Updates**.

**macOS and Linux** have no installer yet. Install [Rust](https://rustup.rs) and build it. Linux needs a few system packages, listed in the [Linux guide](docs/linux.md).

```sh
cargo build --release --locked -p opendive-app
```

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

**Which Claude model?** **Automatic** is the default: Haiku for quick tasks, Sonnet when you ask it to compare, research, draw or make a whiteboard, Opus for larger work such as a presentation. If a task gets stuck, the next stronger model helps. You can also choose one model under **Settings → Model**.

## What it understands

These run directly on your computer, in German and English, also loosely worded and as parts of a longer sentence:

| | Say, for example |
| --- | --- |
| Open and search | “Go on GeoGebra” · „Such mal nach Infos zum Eiffelturm“ · „Öffne die Bluetooth-Einstellungen“ · „Öffne spiegel.de“ |
| Close | “Close all the tabs and close Chrome” · “Close all YouTube tabs” · „Mach bitte mal Paint zu“ · „Schließ alle Fenster“ |
| Windows | „Mach das Fenster klein“ · „Schieb das Fenster nach links“ · „Zeig den Desktop“ · „Sperr den Computer“ |
| Sound and screen | „Mach mal lauter“ · “Volume to 30 percent” · „Mach den Bildschirm heller“ · “Dark mode on” |
| Music and video | „Spiel Musik von Coldplay“ · “Search YouTube for lofi and play the first video” |
| Web | „Wie wird das Wetter morgen in Köln?“ · „Route nach Hamburg“ · „Übersetze Guten Morgen auf Spanisch“ |
| Timers and answers | “Remind me in 10 minutes about the pizza” · „Was ist 15 Prozent von 80?“ |
| Dictation | „Diktiere Wir sehen uns morgen“ types into the text field you are in |
| Take back | „Mach das rückgängig“ · “Undo everything” |

Volume, brightness, dark mode and locking work on Windows only. Everything else goes to the model you chose, together with what is already done: filling in forms, writing texts, drawing in Paint, working with web pages.

**Whiteboards and pictures** appear in one step: “Make a whiteboard in Excalidraw about the history of Rome” · “Open Paint and draw a lighthouse”.

**Longer conversations:** “Make it look nicer”, “no, the other one” or “try again” go on with the last request. When you ask for something new, OpenDive leaves the old task behind. If you only turn the sound down in between, it goes on. **New session** starts with an empty memory of earlier requests.

<div align="center">
<img src="assets/flying-logo.gif" width="480" alt="The OpenDive logo flies to a button, clicks it and flies on to the next one">
</div>

A small logo shows where OpenDive clicks and works. Your own clicks go through it, and **Flying logo** in the settings turns it off.

## Other models and APIs

Choose one under **Settings → Providers** and test it with **Test API**. You can save several API connections and switch between them. OpenDive reads the list of models from the provider, and these models also plan while you speak.

| Type | Options |
| --- | --- |
| Your existing plan | Claude Code, ChatGPT through Codex, Antigravity, Cursor, OpenCode, Grok, Kiro, Pi |
| API key | Anthropic, OpenAI, Gemini, Gemini Live |
| OpenAI-compatible | Groq, Cerebras, Fireworks, OpenRouter, DeepInfra, Mistral, DeepSeek, or any address you enter |
| On your computer | Ollama, LM Studio |

API keys are stored in OpenDive's local configuration file. Keep that file private.

**Your own headers and fields.** Under **Extra request options** you can add JSON for services with special needs. `null` removes a field that OpenDive would send:

```json
{"headers": {"X-Title": "OpenDive"}, "body": {"provider": {"sort": "throughput"}, "temperature": null}}
```

A key is optional for addresses you enter yourself.

## Shortcuts: do it once, repeat it without a model

When Claude has finished a task with `desktop_run`, ask it to save the steps. Parts that change become values:

```sh
opendive shortcut                              # list them
opendive shortcut order who=Ida amount=2       # run one, no model involved
opendive shortcut order --delete
```

They are stored as readable JSON in `shortcuts.json` next to the settings.

## Safety

OpenDive can click and type anything you can, so:

- **Esc** stops it.
- **“Undo that”** or „Mach das rückgängig“ takes back the last command: it closes what was opened, removes typed text, scrolls back and restores settings. “Undo everything” covers the last five minutes. It tells you what cannot be undone, such as a message that was sent. If OpenDive has done nothing, it presses Ctrl+Z.
- It asks before it presses buttons that send, buy, publish or delete. It recognises these in English, German, Polish and Romanian. This is based on the button's label and can miss some.
- **Settings → Controls → Act at once, without asking** turns the questions off. OpenDive then also types and clicks while you are still speaking, and can send, buy or delete without asking.
- It types only into the program it has just been working in, and never into a document that was already open with content the model has not seen.
- Password fields are hidden from the model, and you can exclude apps.
- Speech is transcribed on your computer. Your request, the visible controls and screenshots go to the model you chose. With Ollama or LM Studio they stay on your computer.

Text on a web page can try to trick an AI. Watch it when it works with content you don't trust.

## Development

```sh
cargo test --locked --workspace
opendive speak "Öffne YouTube und such nach Katzen"   # a simulated voice, prints when each action starts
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

Something does not work? [Open an issue](https://github.com/jayden-ff/OpenDive/issues) with the sentence you said and what happened. Logs and traces can hold what was on your screen, so read them before you share them.

## Credits and license

[MIT](LICENSE). OpenDive is based on [BUA Dive](https://github.com/AliSharjeell/BUADive) by Ali Sharjeel, which did most of the groundwork. OpenDive adds acting on sentences while they are spoken, planning ahead with Claude, everyday requests without a model, undo, a new interface with the flying logo, German voice commands, shortcuts, batched actions over MCP, Claude Desktop setup and safeguards for typing.

The interface uses [Atkinson Hyperlegible Next](https://www.brailleinstitute.org/freefont/) under the [SIL Open Font License](assets/fonts/AtkinsonHyperlegibleNext-OFL.txt).

OpenDive is not affiliated with OpenAI or Anthropic. Other projects also use the name OpenDive.
