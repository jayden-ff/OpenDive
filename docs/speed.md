# How OpenDive gets fast

[Back to the README](../README.md)

## Part by part

“Open YouTube | and search for cats | and then open the calculator” is split into parts, in English and German. A part starts as soon as the next one begins, without a model. Closing a tab or a window starts as soon as its part of the sentence is over. Keys that edit or save something wait until you have finished. Everything OpenDive does not fully understand goes to the model, together with what is already done. You can watch the timing with a simulated voice:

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

## Loose sentences

“Go to Chrome, look for facts about the Eiffel Tower and open Paint, draw it and write a profile” opens Chrome, the search and Paint while you are still speaking. Programs, sites and searches are picked out of the sentence wherever they are, with filler words, pauses and German word order (“kannst du mir mal YouTube aufmachen”). No part waits for another one, and the drawing and writing go to the model.

## Claude works while you speak

A part is over once you begin the next instruction. With “draw it **and write** a …”, “draw it” is complete, so Claude draws while you go on speaking. OpenDive keeps what you say meanwhile and gives it to Claude when the drawing is done. “No”, “wait” or “stop” reach the current task at once. The last part begins after the short pause that tells OpenDive you have finished.

OpenDive finds the common ways to begin the next instruction itself, at once. People have a thousand others, so Claude decides about the rest: while it plans ahead, it also says which part is finished. With “öffne Paint und male ihn · ach und so nen Steckbrief im Editor fände ich auch ziemlich cool …” (9.6 s) the drawing began after 4.6 s. This costs one reply from Claude, about a second.

Measured on Linux with a simulated voice (150 words per minute) and a stand-in for Claude: in “Geh auf Chrome, suche nach Infos zum Eiffelturm und öffne Paint, male ihn · und mache einen Steckbrief im Editor von ihm · und geh dann auf Wikipedia · und such nach Paris” the drawing began after 7.2 s, 0.3 s after “und mache einen” was recognized. The sentence took 12 s. Before, it waited for the end.

## Claude plans while you speak

For everything else, OpenDive asks Claude for a complete plan each time a few more words arrive, up to two at a time. Claude marks the steps that stay right however the sentence goes on. Harmless ones, such as opening a page, run at once. Steps that type, click or draw wait until their part of the sentence is over (see below). The plan for the whole sentence is often on its way before OpenDive is sure that you have stopped. When the words change, only the reply is interrupted, so Claude keeps running. Hooks and `CLAUDE.md` files of your Claude Code are left out here, because they would run with every request.

Measured on Linux with a simulated voice (150 words per minute) and a stand-in for Claude that starts its reply after 0.9 s. A real reply took 0.6 to 1.8 s to start on one Windows laptop:

| | Before | Planning ahead |
| --- | ---: | ---: |
| “Finde heraus wie hoch der Eiffelturm ist · und zeig mir dann Hotels in der Nähe” (6.0 s): search opens | 5.1–6.5 s | 4.4 s |
| Same sentence: hotels open | 8.1–8.8 s | 7.7 s |
| “Ich brauche einen günstigen Flug von Köln nach Rom im März” (4.4 s): flights open | 7.0–7.1 s | 6.0 s |

On a Windows desktop at GitHub, with the same voice and stand-in, the search for the Eiffel Tower opened after 4.7 s and the hotels after 7.7 s.

## Little thinking

Claude Code cannot turn thinking off for the current models. OpenDive asks for the lowest effort, keeps its request short and wants the steps first, without a text around them.

Every question to Claude takes a second or more, so the best one is the one that is not asked. Steps that complete a request end with “done” in the same reply, and a step that fails stops them before that. OpenDive also waits up to about two seconds for an empty page instead of asking about it, and lets the process of a finished task go on with the next one.

What remains is the time Claude itself takes. OpenDive and Claude Code together add about 0.02–0.04 s to a request, measured on Linux with Claude Code and a stand-in for Anthropic's servers. The reply itself took 0.6 to 1.8 s to start on one Windows laptop. That is why the plans are asked for while you speak.

## Whole results in one step

Drawing a whiteboard or a picture by hand takes a model dozens of clicks and strokes, and one slip spoils it. OpenDive has two tools for this. Claude writes only the content of a whiteboard (title, cards, arrows), OpenDive lays it out and pastes it into Excalidraw at once. A picture for Paint is written as SVG and pasted the same way. A new attempt replaces the last one.

“Automatic” uses a stronger and somewhat slower Claude for such tasks and for your remarks about them, because one good reply is faster than five quick ones.

A document works the same way: Claude writes headings, text, lists and tables, OpenDive makes the file and opens it.

## Once with the model, then without

When a request worked, OpenDive keeps its steps, as long as they can be repeated blindly: opening something, clicking a control by its name, typing what you said. The same words then run without the model. Requests about “this”, “today” or “the newest”, questions, and everything that writes, draws or sends are never kept. If a control is missing this time, the model takes over and the steps are forgotten.

## Ready before you speak

From your first word on, OpenDive reads the window in front again and again, until the task begins.

The first reply of a new Claude process takes about a second longer than the later ones. So OpenDive gives two of them the instructions before you say anything, and a plan that is ready hands its process to the next one. In a test with a stand-in for Claude and a sentence of 6 s, this opened the first page after 4.4 s instead of 5.9 s and finished after 8.7 s instead of 10.0 s.

This uses more of your plan's limits, at most 9 short requests for one part of a sentence and one for each new process. Turn it off with **Settings → Model → Plan while you speak**. It works with Claude Code only so far.

With a real German recording and the real recognizer on that computer, without a graphics card, Wikipedia opens after 1.1–1.2 s. A sentence with three parts that takes 3.3 s to say is done after 4.6–5.1 s.

## Fewer round trips

Most of the waiting in computer control is model round trips, so OpenDive avoids them:

- **Local commands need no model.** “Scroll down”, “open the calculator” or “close tab” run directly. This also works in German, Russian, Arabic, Romanian and Indonesian.
- **It reads controls, not only pixels.** The accessibility tree gives the model names and positions as text. Screenshots are the fallback.
- **Claude can send up to 25 actions in one call** with `desktop_run`. Each step waits for its own control instead of a fixed delay, and the batch stops if the screen is no longer what Claude saw.

Measured with a small test window on Linux, debug build, without a model:

| 5 actions (type, 3 clicks, 1 toggle) | On the computer | Model turns |
| --- | ---: | ---: |
| One call per action | about 0.7 s | 5 |
| One `desktop_run` call | about 0.35 s | 1 |

Repeat it with [`scripts/bench-mcp.py`](../scripts/bench-mcp.py). Real tasks take longer, because the model's own response time comes on top.
