# Working on OpenDive

Rust workspace. The user speaks, OpenDive acts on the desktop at once. Speed comes first: whatever is said should happen before the sentence ends.

## Commands

`scripts/dev` prints only results and failures, full logs are in `/tmp/opendive`. Use it instead of raw cargo or gh.

- `scripts/dev map` lists all files with their purpose. `scripts/dev map harness.rs draft` shows matching parts of a file with line numbers. Then read only those lines.
- `scripts/dev test [FILTER]` while working, `windows` before every push (most code here only compiles on Windows).
- `scripts/dev say "Öffne Paint und …"` shows what happens when. Paint and Notepad are missing on Linux, so those steps fail there.
- To publish: raise the version in `Cargo.toml`, add to `CHANGELOG.md`, `linux`, commit, `push`, `ci --wait`, `release`. One version is tested once, by those two runs.
- New machine: `scripts/dev setup`.

## Where things are

Speech to action: `voice/capture` → `core/steer` (events) → `agent/harness` `run_with_events` → for each part of the sentence `run_part`:

1. `habits` what worked before · `chain` clear commands without a model · `loose` closing, volume, windows, music · `scout` finds what can be opened in loose words · `local` commands of the older kind · `phrases` commands in any word order · names of sites and misheard words in `core/names`
2. `harness/ahead` `think_ahead`: Claude plans while the user speaks, `foresight` holds the plans
3. `speech` cuts a long sentence: `chain::finished_part` by its words, `chain::named_part` where Claude says so
4. the model's steps: `plan_guard`, `guard`, `gate` allow them, `executor` `run_step` carries them out, `verify` and `harness/replies` check "done"
5. `agenda` decides whether new speech adds to a task, replaces it or waits

Other crates: `providers` (Claude Code in `claude_stream`), `uia` (controls), `cursor` (mouse, keyboard, pictures, arrow), `app` (window, notch, MCP, updates), `core` (settings, records, languages).

`opendive tasks` works through `scripts/tasks.json`, 30 everyday requests. `scripts/desktop-test.py` tests real programs on GitHub's Windows. `scripts/mock-claude.py` stands in for Claude there and in `say`.

## Rules

- Use Claude only through the user's own unmodified Claude Code. No Claude login in OpenDive, no tokens read.
- New wording goes into the word lists only if it is common. Claude covers the rest.
- A failed run on `main` sends a mail to the owner. Get there only through `scripts/dev release`.
- Keep the MIT notice of BUA Dive. App texts are English, tests depend on them.
- Never print or commit what a user's own records contain.
