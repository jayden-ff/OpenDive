// How fast the Claude models answer OpenDive's own request, with the Claude Code login of this computer.
// Only asks questions. It never touches the desktop.   node scripts/bench-claude.mjs [runs]
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const RUNS = Number(process.argv[2] || 2);
const prompt = readFileSync(new URL("./bench-claude-prompt.txt", import.meta.url), "utf8");
const goals = [
  "Finde heraus wie hoch der Eiffelturm ist",
  "Ich brauche einen günstigen Flug von Köln nach Rom im März",
  "Zeig mir Hotels in der Nähe vom Kölner Dom",
  "Erklär mir kurz was ein Primzahlzwilling ist",
];
const models = [["claude-haiku-5-5", "low"], ["claude-sonnet-5-6", "low"], ["claude-opus-5-6", "low"]];
const cwd = mkdtempSync(join(tmpdir(), "opendive-bench-"));
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const median = (v) => { const s = v.filter((x) => x != null).sort((a, b) => a - b); return s.length ? Math.round(s[s.length >> 1]) : "-"; };

async function measure(model, effort) {
  const args = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages",
    "--tools", "", "--strict-mcp-config", "--disable-slash-commands", "--no-session-persistence", "--system-prompt",
    "You are OpenDive, a fast Windows desktop automation planner. Reply only with one raw JSON object. Never call built-in CLI tools.",
    "--effort", effort, "--model", model];
  const exe = process.env.CLAUDE_EXE || "claude";
  const child = spawn(exe, args, { cwd, stdio: ["pipe", "pipe", "ignore"], windowsHide: true });
  let buffer = "", hear = () => {};
  child.stdout.on("data", (d) => {
    buffer += d;
    for (let i; (i = buffer.indexOf("\n")) >= 0; buffer = buffer.slice(i + 1)) {
      try { hear(JSON.parse(buffer.slice(0, i))); } catch {}
    }
  });
  await wait(5000); // OpenDive starts Claude before anyone speaks, too.
  const rows = [];
  for (const [n, goal] of goals.entries()) {
    const text = n === 0 ? prompt.replace("{{GOAL}}", goal) : `USER GOAL: ${goal}\nThis is a new request. Reply with ONE JSON object for the next action:`;
    const row = { model, effort, goal, thinking: null, first: null, step: null, done: null, reply: "", tokens: null };
    const from = performance.now(), now = () => performance.now() - from;
    const finished = new Promise((ok) => {
      hear = (e) => {
        const delta = e.event?.delta;
        if (delta?.type === "thinking_delta") row.thinking ??= now();
        if (delta?.type === "text_delta") {
          row.first ??= now();
          row.reply += delta.text;
          if (/"args"\s*:\s*\{[^{}]*\}\s*\}/.test(row.reply) || /"done"\s*:\s*"[^"]+"/.test(row.reply)) row.step ??= now();
        }
        if (e.type === "result") { row.done = now(); row.tokens = e.usage?.output_tokens; row.error = e.is_error ? String(e.result).slice(0, 200) : undefined; ok(); }
      };
    });
    child.stdin.write(JSON.stringify({ type: "user", message: { role: "user", content: [{ type: "text", text }] } }) + "\n");
    await Promise.race([finished, wait(60000)]);
    rows.push(row);
    console.log(JSON.stringify(row));
  }
  child.kill();
  return rows;
}

const all = [];
for (let run = 0; run < RUNS; run++) for (const [model, effort] of models) all.push(...await measure(model, effort));
console.log("\nmodel | first request: text after ms | next requests: text after ms (median) | first step ready ms | reply complete ms");
for (const [model] of models) {
  const mine = all.filter((r) => r.model === model), next = mine.filter((r) => r.goal !== goals[0]);
  console.log([model, median(mine.filter((r) => r.goal === goals[0]).map((r) => r.first)), median(next.map((r) => r.first)), median(next.map((r) => r.step)), median(next.map((r) => r.done))].join(" | "));
}
process.exit(0);
