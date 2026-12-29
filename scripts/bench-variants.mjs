// Compares ways of asking Claude Code for a plan, with the login of this computer. Only asks, never touches the desktop.
//   node scripts/bench-variants.mjs [rounds]
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";

const ROUNDS = Number(process.argv[2] || 1);
const prompt = readFileSync(new URL("./bench-claude-prompt.txt", import.meta.url), "utf8");
const goals = [
  "Zeig mir Hotels in der Nähe vom Kölner Dom",
  "Ich brauche einen günstigen Flug von Köln nach Rom im März",
  "Finde heraus wie hoch der Eiffelturm ist und zeig mir dann Hotels in der Nähe",
  "Such mir ein Rezept für Pfannkuchen",
  "Schreib Hallo Welt in den Editor",
];
const cwd = mkdtempSync(join(tmpdir(), "opendive-bench-"));
const settings = join(cwd, "settings.json");
writeFileSync(settings, '{"disableAllHooks":true}');
const quiet = ["--settings", settings];
const AT_ONCE = "Begin your reply with { right away. Do not think first, the plan itself is short.\n";
const PLANNER = "You are OpenDive, a fast Windows desktop automation planner. Reply only with one raw JSON object. Never call built-in CLI tools.";
// The wording Anthropic's documentation suggests to make adaptive thinking rarer.
const DIRECT = " Thinking adds latency and should only be used when it will meaningfully improve the answer, typically for problems that need multi-step reasoning. Planning clicks, typing and pages to open does not. When in doubt, respond directly.";
const variants = {
  "current": { system: PLANNER, extra: "" },
  "asked in the message": { system: PLANNER, extra: AT_ONCE },
  "asked in the system prompt": { system: PLANNER + DIRECT, extra: "" },
};
const DRAFT = '[DRAFT]: The user may still be speaking. Plan the words above as a complete request, all steps in order. If they are not a request yet, reply {"steps":[]}. Begin a plan with "sure": how many of its first steps stay exactly right no matter how the sentence goes on, 0 if more words could still change the first one. Example: {"sure":1,"steps":[...]}.\n';
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const middle = (v) => { const s = v.filter((x) => x != null).sort((a, b) => a - b), h = s.length >> 1; return s.length ? Math.round(s.length % 2 ? s[h] : (s[h - 1] + s[h]) / 2) : "-"; };

try {
  const own = JSON.parse(readFileSync(join(homedir(), ".claude", "settings.json"), "utf8"));
  console.log("own hooks:", Object.entries(own.hooks || {}).map(([k, v]) => `${k} x${v.length}`).join(", ") || "none", "| plugins on:", Object.values(own.enabledPlugins || {}).filter(Boolean).length);
} catch { console.log("own hooks: no settings file"); }

function start({ system }) {
  const child = spawn(process.env.CLAUDE_EXE || "claude", ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
    "--include-partial-messages", "--tools", "", "--strict-mcp-config", "--disable-slash-commands", "--no-session-persistence", "--system-prompt",
    system,
    "--effort", "low", "--model", "claude-haiku-5-5", ...quiet], { cwd, env: { ...process.env, CLAUDE_CODE_DISABLE_CLAUDE_MDS: "1" }, stdio: ["pipe", "pipe", "ignore"], windowsHide: true });
  const one = { child, hear: () => {} };
  let buffer = "";
  child.stdout.on("data", (d) => {
    buffer += d;
    for (let i; (i = buffer.indexOf("\n")) >= 0; buffer = buffer.slice(i + 1)) try { one.hear(JSON.parse(buffer.slice(0, i))); } catch {}
  });
  return one;
}

const running = Object.entries(variants).map(([name, v]) => Object.assign(start(v), { name, extra: v.extra, first: true }));
await wait(6000);
const rows = [];
// One after the other and in turns, so that slow moments of the network hit all of them alike.
for (let round = 0; round < ROUNDS; round++) for (const goal of goals) for (const v of running) {
  const text = (v.first ? prompt.replace("{{GOAL}}", goal) : `USER GOAL: ${goal}\n`) + "\n" + DRAFT + v.extra + "Reply with ONE JSON object:";
  const row = { variant: v.name, warm: !v.first, goal, thought: 0, first: null, step: null, done: null, reply: "" };
  v.first = false;
  const from = performance.now(), now = () => Math.round(performance.now() - from);
  await Promise.race([wait(40000), new Promise((ok) => {
    v.hear = (e) => {
      const delta = e.event?.delta;
      if (delta?.type === "thinking_delta") row.thought = 1;
      if (delta?.type === "text_delta") {
        row.first ??= now();
        row.reply += delta.text;
        if (/"args"\s*:\s*\{[^{}]*\}\s*\}/.test(row.reply)) row.step ??= now();
      }
      if (e.type === "result") { row.done = now(); if (e.is_error) row.error = String(e.result).slice(0, 150); ok(); }
    };
    v.child.stdin.write(JSON.stringify({ type: "user", message: { role: "user", content: [{ type: "text", text }] } }) + "\n");
  })]);
  rows.push(row);
  console.log(JSON.stringify(row));
  if (row.error) { console.log("stopped, because Claude reported an error"); process.exit(1); }
}
console.log("\nvariant | first text | first step ready | complete | thought first (warm requests, median ms)");
for (const { name } of running) {
  const mine = rows.filter((r) => r.variant === name && r.warm);
  console.log([name, middle(mine.map((r) => r.first)), middle(mine.map((r) => r.step)), middle(mine.map((r) => r.done)), `${mine.filter((r) => r.thought).length}/${mine.length}`].join(" | "));
}
for (const v of running) v.child.kill();
process.exit(0);
