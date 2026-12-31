# Changes

## 0.8.1

### Much more works without a model
- Over 200 sites and programs are known by name, 57 of them can be searched directly, and commands work in any word order. New are Windows settings pages, routes, videos, folders, alarms, translations and much more.
- About 170 ways to mishear common names are corrected, such as "Exe draw" or "Seta Mac". Add your own words under **Settings → Voice**.
- OpenDive remembers what worked. The same words run at once the next time, without the model. A "no" or "undo that" right after it makes OpenDive forget it. **Settings → Model** turns it off or forgets everything.
- "Open Paint, no, the calculator" opens the calculator. "No, the other one" in the middle of a task changes that task instead of starting a new one.

### More finished tools
- A document with headings, lists and tables appears in one step, in Word or in the browser.
- The newest download opens, new folders are created, files are renamed, moved and copied. Nothing is overwritten.
- YouTube can be paused, wound, sped up and shown full screen. Songs start in Spotify.

### Faster and steadier
- The window in front is read from your first word on, so a task no longer begins with waiting for the screen.
- Windows no longer saves power on OpenDive while its window is hidden, which could slow down speech recognition.
- `opendive tasks` works through 30 everyday requests and shows which ones were done and how long they took.

### For every model, not only Claude
- OpenAI, Anthropic, Gemini and local models plan while you speak. "Plan while you speak" turns it off, because it uses more requests.
- The list of models comes straight from the provider, so new models appear on their own.
- Gemini Live models can be chosen. They keep one connection open and remember the screen. Your voice is still recognized on your computer.
- The welcome screen offers a Gemini key, other API keys, and Ollama or LM Studio if one is running.
- New OpenAI models no longer refuse requests without thinking, and long answers are no longer cut off.

## 0.8.0

### Understands you better
- One continuous conversation: "no, with real information", "make it look good" or "go work on that" goes on with the work before. Until now every pause began a new task that knew little about the last one.
- Claude no longer stops with "this is not finished yet". It is sent back to work, chooses missing details itself and looks facts up.
- Misheard words are read by their sound, the conversation and the screen, such as "Exe draw" for Excalidraw.
- Noise no longer turns into words of a language you don't speak.

### Finished whiteboards and pictures
- Whiteboards in Excalidraw appear in one step, with title, cards, colors and arrows. Before, Claude drew and labelled every box by hand.
- Pictures appear in Paint in one step, in color and with text. A second attempt replaces the first one instead of covering it.

### More reliable
- A picture or whiteboard counts as done only once it can be seen. Before, OpenDive could report a picture that never arrived in Paint.
- Windows stay visible even if a script starts OpenDive hidden.
- "Here" means the window in front. OpenDive no longer looks into your other tabs and windows for it, unless you name them.
- Text is only typed on a web page if one of its fields is active. Before, a text for one tab could end up in another.
- "Automatic" takes a stronger Claude for whiteboards, drawings and research, also for your remarks about them.
- An answer meant for planning while you speak no longer costs a wasted request.

## 0.7.0

**Faster with Claude**
- When Claude's steps complete a request, it says so in the same reply. Before, almost every task ended with one more question that only confirmed it.
- A started Claude is always ready, also after several tasks in a row. Before, OpenDive ended the process after each task and could have to wait for a new one.
- OpenDive waits a moment for a page that is still empty instead of asking Claude about it too early.

**Browser tabs**
- The open tabs of today's Chrome and Edge are found again, so Claude can switch to them and does not open them twice.
- “Close all YouTube tabs” and “schließ den Tab mit Wikipedia” work without a model, in every browser window.

**More reliable**
- “What is this?” works while your mouse points at something: Claude now gets its position and what is under it.
- If the page changes while Claude answers, its steps follow the control it meant instead of using another one.
- Claude can no longer end a part of a sentence in the middle of a phrase.
- A task typed into OpenDive's window now starts with Enter. Before, it could open the program while you were still typing, and the rest went there. "Live typing" in the settings brings the early start back.
- An answer in plain words counts, also when it is not in the format OpenDive asked for.

## 0.6.0

- Claude works on each part of a long sentence as soon as you begin the next one. It types, clicks and draws while you are still speaking, no longer only after the end. How you begin the next part doesn't matter: what OpenDive does not recognize itself, Claude notices while it plans ahead.
- What you say meanwhile is kept and done afterwards, in order. “No”, “wait” and “stop” reach the current task at once.
- “Then go to Wikipedia” and “öffne danach noch YouTube” work without a model in German word order, too.

## 0.5.3

- A task typed into OpenDive's own window, such as “Open the calculator and calculate 128 times 46”, now brings the program to the front. Before, it could stay behind OpenDive and the typing gave up.

## 0.5.2

**Speaking**
- Every press of the shortcut listens again. A mistake in the code could stop the microphone after sentences such as “and, uh, close Chrome”, and only a restart helped.
- **New session** stops a running task, clears the last sentence and starts without earlier requests.

**Faster**
- Closing tabs, windows and programs, sound, window sizes and music work without a model and start while you are still speaking, in German and English and with filler words.
- “Search YouTube for … and play the first video” works without a model.
- A question that Claude has already looked up is not searched a second time in other words.

**Long conversations**
- An interrupted task no longer comes back after the next one. Only a remark in between, such as “turn it down”, leads back to it.
- “Try again” and “that didn't work” mean the last request.
- “First calculate, then type” is kept in that order in every round.

**Pages**
- Formulas go into GeoGebra and Desmos in one piece, so that `^` no longer swallows the rest.
- GeoGebra, Excalidraw, Desmos and Zetamac open by name, also when Excalidraw is heard as “Excalibur”. “Start the game” no longer opens the Game Bar.

## 0.5.1

- Programs, sites and searches are found anywhere in a loose sentence and open while you are still speaking.
- Nothing is typed into an old document while a new one is still opening.
- The logo also flies for commands that are done at once.

## 0.5.0

- Undo for the last command or the last five minutes.
- “Act at once, without asking”, for those who want no questions.
- Claude gets its instructions before you speak, and speech is recognized faster.
- New movement of the logo, with one arrow per task.

## 0.4.0

- Claude plans while you are still speaking.
- **Automatic** chooses Haiku, Sonnet or Opus by the task.
- New interface, and updates inside the app.

## 0.3.0

- The flying logo.
- Everyday requests without a model: sound, windows, timers, weather, routes, translations and sums.

## 0.2.0

- Parts of a sentence run while you are still speaking.
- Shortcuts, own API options, and a check that nothing is typed into documents the model has not seen.

## 0.1.0

- First version, based on BUA Dive 5.0.0: several actions in one call, Claude Desktop setup and German voice commands.
