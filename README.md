<div align="center">
<img src="assets/logo.png" width="96" alt="">

# OpenDive

**Control your computer by voice or text, with the AI you already have.**

A free, open-source alternative to OpenAI Skydive, written in Rust. Windows first, with macOS and Linux support.

[Deutsch](#deutsch) · [Install](#install) · [Connect Claude](#use-claude-without-an-api-key) · [Other models](#other-models-and-apis) · [Speed](#speed) · [Safety](#safety)
</div>

> **Early version.** The automated tests run on Windows, macOS and Linux. The app has not yet been tested widely on real desktops, and the installer is not signed.

Say “Open YouTube and find a guitar tutorial”. OpenDive starts opening YouTube while you are still speaking, reads the controls on the screen, and clicks and types for you. Press **Esc** to stop it.

## Install

**Windows:** download `OpenDive-Setup.exe` from [Releases](https://github.com/jayden-ff/OpenDive/releases) and open it. Windows SmartScreen warns about unsigned apps. Compare the SHA-256 on the release page first if you want to be sure.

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

## Other models and APIs

Choose one under **Settings → Providers** and test it with **Test API**. You can save several API connections and switch between them.

| Type | Options |
| --- | --- |
| Your existing plan | Claude Code, ChatGPT through Codex, Antigravity, Cursor, OpenCode, Grok, Kiro, Pi |
| API key | Anthropic, OpenAI, Gemini |
| OpenAI-compatible | Groq, Cerebras, Fireworks, OpenRouter, DeepInfra, Mistral, DeepSeek, or any address you enter |
| On your computer | Ollama, LM Studio |

API keys are stored in OpenDive's local configuration file. Keep that file private.

## Speed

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
- It asks before it presses buttons that send, buy, publish or delete. It recognises these in English, German, Polish and Romanian. This is based on the button's label and can miss some.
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

[MIT](LICENSE). OpenDive is based on [BUA Dive](https://github.com/AliSharjeell/BUADive) by Ali Sharjeel, which did most of the groundwork. OpenDive adds batched actions and screenshots over MCP, Claude Desktop setup, German voice commands and German button protection.

OpenDive is not affiliated with OpenAI or Anthropic. Other projects also use the name OpenDive.

---

## Deutsch

OpenDive steuert deinen Computer per Sprache oder Text, mit der KI, die du schon hast. Kostenlos und Open Source.

1. `OpenDive-Setup.exe` unter [Releases](https://github.com/jayden-ff/OpenDive/releases) laden und öffnen. Der Installer ist noch nicht signiert, deshalb warnt Windows.
2. **Claude ohne API-Key:** `opendive connect claude` für Claude Code oder `opendive connect claude-desktop` für die Claude-App ausführen. Danach kann Claude deinen PC bedienen. Es gelten die Limits deines Claude-Abos.
3. **Andere APIs:** in OpenDive unter **Settings → Providers** auswählen, Schlüssel eintragen, testen.
4. **Alt+Umschalt+Leertaste** zum Sprechen, **Esc** zum Stoppen.

Ohne Modell und damit sofort gehen zum Beispiel „Öffne den Taschenrechner“, „Scroll runter“, „Tab schließen“ und „Mach YouTube auf“.
