//! Planning while the user is still speaking.
//!
//! Every new piece of the sentence gets its own complete plan, up to two at a time. A harmless step runs
//! as soon as the model is sure of it whatever comes next, or two plans agree on it. The plan that fits
//! the finished sentence is used as it is.

use opendive_providers::{AgentDecision, AheadTurn, PlannedStep, StreamParseEvent, StreamingActionParser, TurnDelta, extract_decision};
use std::future::Future;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// How many plans one sentence may take.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub at_a_time: usize,
    pub speaking: usize,
    /// Kept back for the words the user stops at, which matter most.
    pub at_the_end: usize,
}

impl From<(usize, usize, usize)> for Limits {
    fn from((at_a_time, speaking, at_the_end): (usize, usize, usize)) -> Self {
        Self { at_a_time, speaking, at_the_end }
    }
}

/// Without new words for this long, the sentence may be over.
pub const SETTLED: Duration = Duration::from_millis(300);
/// Words arrive a few at a time. Without any for this long, even a sentence that seems to break off gets a plan.
const PAUSED: Duration = Duration::from_millis(1500);

/// The words alone. The final text often differs from the last partial only in punctuation.
pub fn words(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect::<Vec<_>>().join(" ")
}

/// Words that join two parts of a sentence. What comes before them is complete.
const JOINTS: &[&str] = &["und", "oder", "aber", "dann", "danach", "and", "or", "but", "then"];

/// The sentence without a joint at its end: "Öffne die Karte und dann" can be planned as "Öffne die Karte".
pub fn complete_part(text: &str) -> &str {
    let mut part = text.trim_end();
    while let Some((rest, last)) = part.rsplit_once(char::is_whitespace) {
        if !JOINTS.contains(&words(last).as_str()) { break; }
        part = rest.trim_end_matches(|c: char| c.is_whitespace() || c == ',');
    }
    part
}

/// After these the sentence always goes on.
const LEADS_ON: &[&str] = &[
    "der", "die", "das", "den", "dem", "des", "ein", "eine", "einen", "einem", "einer", "und", "oder", "aber", "dann",
    "nach", "von", "vom", "zum", "zur", "im", "ins", "am", "bei", "für", "über", "wie", "was", "wo",
    "the", "a", "and", "or", "then", "of", "for", "from", "with", "how", "what", "where",
];

/// Whether there is enough to plan with.
pub fn worth_planning(text: &str) -> bool {
    let words = words(text);
    words.split(' ').count() >= 3 && words.rsplit(' ').next().is_some_and(|last| !LEADS_ON.contains(&last))
}

/// Whether two plans mean the same step. Search words may come in another order.
pub fn same_step(a: &PlannedStep, b: &PlannedStep) -> bool {
    if a.tool != b.tool {
        return false;
    }
    match (a.args["url"].as_str(), b.args["url"].as_str()) {
        (Some(x), Some(y)) => {
            let parts = |url: &str| {
                let url = url.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.");
                let (page, query) = url.split_once('?').unwrap_or((url, ""));
                let mut query: Vec<String> = query.split(['&', '+', '=']).flat_map(|w| w.split("%20")).map(str::to_lowercase).collect();
                query.sort();
                (page.trim_end_matches('/').to_lowercase(), query)
            };
            parts(x) == parts(y)
        }
        _ => a.args == b.args,
    }
}

/// Whether `done` already did what `step` is about, for a plan that did not know of it. Two searches on the
/// same page are one when the words of one are all in the other, as in "eiffelturm" and "eiffelturm höhe".
pub fn replaces(done: &PlannedStep, step: &PlannedStep) -> bool {
    if same_step(done, step) {
        return true;
    }
    if let (Some(a), Some(b)) = (done.args["app"].as_str(), step.args["app"].as_str()) {
        let (a, b) = (a.to_lowercase(), b.to_lowercase());
        return done.tool == step.tool && (a.ends_with(&b) || b.ends_with(&a));
    }
    let query = |s: &PlannedStep| {
        let (page, query) = s.args["url"].as_str()?.trim_start_matches("https://").trim_start_matches("www.").split_once('?')?;
        let query = query.split('&').find_map(|p| p.strip_prefix("q=").or(p.strip_prefix("search=")).or(p.strip_prefix("search_query=")))?;
        Some((page.to_string(), query.to_lowercase().split('+')
            .map(|w| w.chars().take(5).collect::<String>()).collect::<Vec<_>>()))
    };
    match (query(done), query(step)) {
        (Some((a, x)), Some((b, y))) => a == b && (x.iter().all(|w| y.contains(w)) || y.iter().all(|w| x.contains(w))),
        _ => false,
    }
}

/// Whether the plan for `planned` already looked up with `done` what `step` searches for. The model often
/// chooses other words, "eiffelturm höhe" for "wie hoch der Eiffelturm ist", and a second search adds nothing.
pub fn looked_up(planned: &str, done: &PlannedStep, step: &PlannedStep) -> bool {
    let query = |s: &PlannedStep| {
        let (page, query) = s.args["url"].as_str()?.split_once('?')?;
        let query = query.split('&').find_map(|p| p.strip_prefix("q="))?;
        page.ends_with("/search").then(|| words(&crate::loose::decode(query)))
    };
    let (Some(a), Some(b)) = (query(done), query(step)) else { return false };
    let known = b.split(' ').filter(|w| planned.split(' ').any(|p| p == *w)).count();
    // The plan knew most of these words, and both are about the same thing.
    known * 5 >= b.split(' ').count() * 3 && b.split(' ').any(|w| w.chars().count() >= 5 && a.split(' ').any(|x| x == w))
}

/// Steps that lead somewhere without looking at the screen first.
fn needs_no_screen(step: &PlannedStep) -> bool {
    matches!(step.tool.as_str(), "open_url" | "open_app" | "open_path" | "switch_tab")
}

/// How many of the first steps the model is sure of. It says so before the steps.
fn sure_steps(text: &str) -> usize {
    let Some((_, rest)) = text.split_once("\"sure\"") else { return 0 };
    rest.trim_start_matches([':', ' ']).chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)
}

/// Where the steps begin, if nothing but the word about being sure comes before them.
fn steps_begin(text: &str) -> Option<usize> {
    let at = text.find("\"steps\"")?;
    let before: String = text[..at].chars().filter(|c| !c.is_whitespace() && !c.is_ascii_digit()).collect();
    let before = before.trim_start_matches("```json").trim_start_matches("```");
    matches!(before, "{" | "{\"sure\":,").then_some(at)
}

/// The words the model calls finished, because the user has gone on to something else.
fn finished_words(text: &str) -> Option<String> {
    let (before, rest) = text.split_once("\"finished\"")?;
    if before.trim_start_matches("```json").trim_start_matches("```").trim() != "{" { return None; }
    // The first complete value, also while more is still coming.
    let words: String = serde_json::Deserializer::from_str(rest.trim_start().strip_prefix(':')?).into_iter().next()?.ok()?;
    (!words.trim().is_empty()).then_some(words)
}

/// Whether the model has seen the next instruction begin after the words it calls finished. Now and then it
/// names everything it was given, although the user is in the middle of a phrase.
fn goes_on_after(seen: &str, named: &str) -> bool {
    const HESITATES: &[&str] = &["um", "uh", "uhm", "äh", "ähm", "hm", "so", "that", "this", "with", "to", "in", "on", "mit", "dass", "zu", "auf"];
    let named = words(named);
    let more = seen.strip_prefix(&named).filter(|rest| rest.starts_with(' ')).map_or(0, |rest| rest.split_whitespace()
        .filter(|w| !JOINTS.contains(w) && !HESITATES.contains(w)).count());
    more >= 1 && named.rsplit(' ').next().is_some_and(|last| !LEADS_ON.contains(&last) && !JOINTS.contains(&last) && !HESITATES.contains(&last))
}

pub struct Draft {
    pub words: String,
    turn: AheadTurn,
    deltas: mpsc::UnboundedReceiver<TurnDelta>,
    text: String,
    read_to: usize,
    parser: StreamingActionParser,
    steps: Vec<PlannedStep>,
    /// How many of the steps done so far this plan was told about.
    knows: usize,
    finished: bool,
    asked: Instant,
    /// The screen the plan was made for. Its ids belong to that one.
    pub screen: Option<opendive_uia::UiSnapshot>,
}

impl Draft {
    pub fn new(text: &str, knows: usize, turn: AheadTurn, deltas: mpsc::UnboundedReceiver<TurnDelta>, screen: Option<opendive_uia::UiSnapshot>) -> Self {
        Self {
            words: words(text), knows, turn, deltas, text: String::new(), read_to: 0, parser: StreamingActionParser::steps_first(),
            steps: Vec::new(), finished: false, asked: Instant::now(), screen,
        }
    }

    /// Reads on. Returns once there is something new.
    async fn read(&mut self) {
        match self.deltas.recv().await {
            Some(TurnDelta::Text(t)) => {
                if self.text.is_empty() {
                    tracing::info!("Plan for {} words began after {} ms", self.words.split_whitespace().count(), self.asked.elapsed().as_millis());
                }
                self.text.push_str(&t);
                // The parser wants the steps first, so it starts there.
                if self.read_to == 0 && let Some(at) = steps_begin(&self.text) {
                    self.parser.push_chunk("{");
                    self.read_to = at;
                }
                if self.read_to > 0 && !self.parser.has_failed() {
                    for event in self.parser.push_chunk(&self.text[self.read_to..]) {
                        if let StreamParseEvent::Action(action) = event {
                            self.steps.push(action.step);
                        }
                    }
                    self.read_to = self.text.len();
                }
            }
            Some(_) => {}
            None => {
                if !self.finished {
                    tracing::info!("Plan for {} words complete after {} ms ({} steps)", self.words.split_whitespace().count(),
                        self.asked.elapsed().as_millis(), self.steps.len());
                }
                self.finished = true;
            }
        }
    }

    /// The next step of this plan and its place, given what was done already.
    fn next(&self, done: &[PlannedStep]) -> Option<(usize, &PlannedStep)> {
        let unknown = &done[self.knows.min(done.len())..];
        let next = self.steps.iter().enumerate().find(|(_, s)| !unknown.iter().any(|d| replaces(d, s)))?;
        (unknown.is_empty() || needs_no_screen(next.1)).then_some(next)
    }

    /// Whether this plan can answer for the finished sentence.
    fn usable(&self) -> bool {
        finished_words(&self.text).is_none() && (!self.finished || match extract_decision(&self.text) {
            Ok(AgentDecision::Done { summary, .. }) => !summary.trim().is_empty(),
            Ok(_) => !self.steps.is_empty(),
            Err(_) => false,
        })
    }

    /// The plan without what was done already. `None` when nothing is left of it.
    pub fn rest(&self, done: &[PlannedStep]) -> Option<String> {
        let unknown = &done[self.knows.min(done.len())..];
        match extract_decision(&self.text).ok()? {
            AgentDecision::Steps { steps, .. } => {
                let steps: Vec<_> = steps.into_iter().filter(|s| !unknown.iter().any(|d| replaces(d, s))).collect();
                (!steps.is_empty()).then(|| serde_json::json!({"steps": steps}).to_string())
            }
            _ => Some(self.text.clone()),
        }
    }

    pub fn into_turn(self) -> AheadTurn {
        self.turn
    }
}

#[derive(Debug, PartialEq)]
pub enum Move {
    Wait,
    Start,
    /// Give up the older plan for a new one.
    Replace,
}

/// Whether the words heard now get a plan of their own.
pub fn next_move(limits: Limits, planned: bool, running: usize, drafts: usize, worth: bool, unchanged: Duration) -> Move {
    let settled = unchanged >= SETTLED;
    if planned || !worth && unchanged < PAUSED || drafts >= limits.speaking + limits.at_the_end || drafts >= limits.speaking && !settled {
        Move::Wait
    } else if running < limits.at_a_time {
        Move::Start
    } else if settled {
        Move::Replace
    } else {
        Move::Wait
    }
}

/// All plans for the current sentence.
pub struct Foresight {
    drafts: Vec<Draft>,
    limits: Limits,
    pub count: usize,
    pub changed: Instant,
}

impl Foresight {
    pub fn new(limits: impl Into<Limits>) -> Self {
        Self { drafts: Vec::new(), limits: limits.into(), count: 0, changed: Instant::now() }
    }

    pub fn next_move(&self, text: &str) -> Move {
        let text = complete_part(text);
        let heard = words(text);
        let running = self.drafts.iter().filter(|d| !d.finished).count();
        if heard.split(' ').count() < 3 {
            return Move::Wait;
        }
        next_move(self.limits, self.drafts.iter().any(|d| d.words == heard), running, self.count, worth_planning(text), self.changed.elapsed())
    }

    /// The sentence has gone on, so the finished plans no longer need their processes.
    pub fn lend(&self) {
        self.drafts.iter().filter(|d| d.finished).for_each(|d| d.turn.lend());
    }

    pub fn add(&mut self, draft: Draft) {
        self.count += 1;
        self.drafts.push(draft);
    }

    pub fn stop_all(&mut self) {
        self.drafts.clear();
    }

    /// Stops the plan that is furthest behind.
    pub fn stop_oldest(&mut self) {
        if let Some(at) = self.drafts.iter().position(|d| !d.finished) {
            self.drafts.remove(at);
        }
    }

    /// What the newest plan starts with, to keep the wording of the next one.
    pub fn latest_step(&self) -> Option<&PlannedStep> {
        self.drafts.iter().rev().find_map(|d| d.steps.first())
    }

    /// The part of the sentence the newest answer calls finished.
    pub fn finished_part(&self) -> Option<String> {
        self.drafts.iter().rev().find_map(|d| finished_words(&d.text).filter(|named| goes_on_after(&d.words, named)))
    }

    /// The screen of the plan this step is from.
    pub fn screen_for(&self, step: &PlannedStep) -> Option<&opendive_uia::UiSnapshot> {
        self.drafts.iter().rev().find(|d| d.steps.contains(step))?.screen.as_ref()
    }

    /// The words of the newest plan that has steps.
    pub fn planned_words(&self) -> &str {
        self.drafts.iter().rev().find(|d| !d.steps.is_empty()).map_or("", |d| &d.words)
    }

    /// The step that is certain enough to be done before the sentence is over.
    pub fn agreed(&self, heard: &str, done: &[PlannedStep]) -> Option<PlannedStep> {
        let (at, newest) = self.drafts.iter().enumerate().rev().find(|(_, d)| !d.steps.is_empty())?;
        // A newer plan that has nothing to do speaks against it.
        if self.drafts[at + 1..].iter().any(|d| d.finished) {
            return None;
        }
        let (place, step) = newest.next(done)?;
        // The user has gone on to the next part, so nothing can be added to this one.
        let closed = || words(heard).strip_prefix(&newest.words).and_then(|rest| rest.trim_start().split(' ').next().map(|next| JOINTS.contains(&next))) == Some(true);
        let sure = place < sure_steps(&newest.text) && (!crate::plan_guard::grows_with_the_sentence(step) || closed());
        let confirmed = || self.drafts.iter().any(|d| d.words != newest.words && d.steps.iter().any(|other| same_step(other, step)));
        (sure || confirmed()).then(|| step.clone())
    }

    /// Once the sentence is over: its plan alone. All others stop. False if there is none.
    pub fn settle_on(&mut self, text: &str) -> bool {
        let heard = words(text);
        let plan = self.drafts.iter().rposition(|d| d.words == heard && d.usable()).map(|at| self.drafts.swap_remove(at));
        self.drafts.clear();
        self.drafts.extend(plan);
        !self.drafts.is_empty()
    }

    /// The next step of the plan for the finished sentence.
    pub fn next_step(&self, done: &[PlannedStep]) -> Option<PlannedStep> {
        Some(self.drafts.first()?.next(done)?.1.clone())
    }

    pub fn finished(&self) -> bool {
        self.drafts.iter().all(|d| d.finished)
    }

    /// Reads on in all plans at once.
    pub async fn read(&mut self) {
        let mut reading: Vec<_> = self.drafts.iter_mut().filter(|d| !d.finished).map(|d| Box::pin(d.read())).collect();
        std::future::poll_fn(|cx| {
            // Without a plan this never ends, so it can wait next to other things.
            if reading.iter_mut().any(|r| r.as_mut().poll(cx).is_ready()) { std::task::Poll::Ready(()) } else { std::task::Poll::Pending }
        }).await;
    }

    /// The plan for the finished sentence, if it is of use.
    pub fn take(self) -> Option<Draft> {
        self.drafts.into_iter().next().filter(Draft::usable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn open(url: &str) -> PlannedStep {
        serde_json::from_value(json!({"tool": "open_url", "args": {"url": url}})).unwrap()
    }

    #[test]
    fn a_part_is_finished_only_once_the_next_one_begins() {
        let seen = words("search for a video that, um, explains cats");
        assert!(!goes_on_after(&seen, "search for a video that, um, explains cats"));
        assert!(!goes_on_after(&seen, "search for a video that, um"));
        assert!(!goes_on_after(&words("write a letter um"), "write a letter"));
        assert!(goes_on_after(&words("write a letter and I'd also like a poem"), "Write a letter"));
        assert!(goes_on_after(&words("male ihn ach und so nen Steckbrief"), "male ihn"));
    }

    #[test]
    fn a_plan_and_the_words_do_not_search_twice() {
        let search = |q: &str| open(&format!("https://www.google.com/search?q={q}"));
        let height = search("eiffelturm+h%C3%B6he");
        assert!(looked_up("finde heraus wie hoch der eiffelturm", &height, &search("wie+hoch+der+Eiffelturm+ist")));
        // Another question about the same thing, and the same thing in a part the plan did not know.
        assert!(!looked_up("finde heraus wie hoch der eiffelturm", &height, &search("wer+hat+den+Eiffelturm+gebaut")));
        assert!(!looked_up("such flüge nach lissabon", &search("fl%C3%BCge+lissabon"), &search("hotels+in+Lissabon")));
        assert!(!looked_up("such flüge nach lissabon", &open("https://www.google.com/travel/flights?q=Lissabon"), &search("Lissabon")));
    }

    #[test]
    fn plans_only_what_makes_sense_on_its_own() {
        assert!(!worth_planning("Finde heraus"));
        assert!(!worth_planning("Finde heraus wie"));
        assert!(!worth_planning("Zeig mir Flüge nach"));
        assert!(worth_planning("Zeig mir Flüge nach Rom"));
        assert!(worth_planning("Erklär mir was ein Primzahlzwilling ist"));
        assert_eq!(words("Zeig mir Flüge, nach Rom."), words("zeig mir flüge nach rom"));
    }

    #[test]
    fn a_joint_at_the_end_closes_what_comes_before() {
        assert_eq!(complete_part("Öffne die Karte, und dann"), "Öffne die Karte");
        assert_eq!(complete_part("Öffne die Karte und zeig"), "Öffne die Karte und zeig");
        assert!(worth_planning(complete_part("Schreib der Welt im Editor und")));
        assert_eq!(complete_part("und"), "und");
    }

    #[test]
    fn search_words_may_change_places_but_not_meaning() {
        let a = open("https://www.google.com/search?q=eiffelturm+höhe");
        assert!(same_step(&a, &open("https://google.com/search?q=Höhe+Eiffelturm")));
        assert!(!same_step(&a, &open("https://www.google.com/search?q=eiffelturm+hotels")));
        assert!(!same_step(&a, &open("https://www.google.com/maps?q=eiffelturm+höhe")));
    }

    #[test]
    fn two_plans_at_a_time_and_a_limited_number() {
        let (new, old) = (Duration::ZERO, SETTLED);
        let limits = Limits::from((2, 6, 3));
        assert_eq!(next_move(limits, false, 0, 0, true, new), Move::Start);
        assert_eq!(next_move(limits, false, 1, 1, true, new), Move::Start);
        assert_eq!(next_move(limits, false, 2, 2, true, new), Move::Wait);
        assert_eq!(next_move(limits, false, 2, 2, true, old), Move::Replace);
        assert_eq!(next_move(limits, true, 0, 2, true, old), Move::Wait);
        assert_eq!(next_move(limits, false, 0, 2, false, new), Move::Wait);
        assert_eq!(next_move(limits, false, 0, 2, false, old), Move::Wait);
        assert_eq!(next_move(limits, false, 0, 2, false, PAUSED), Move::Start);
        assert_eq!(next_move(limits, false, 0, 6, true, new), Move::Wait);
        assert_eq!(next_move(limits, false, 0, 6, true, old), Move::Start);
        assert_eq!(next_move(limits, false, 0, 9, true, old), Move::Wait);
    }

    #[test]
    fn hears_which_part_is_finished() {
        assert_eq!(finished_words(r#"{"finished": "Male einen Hund""#).as_deref(), Some("Male einen Hund"));
        assert_eq!(finished_words(r#"{"finished":"\u00d6ffne es"}"#).as_deref(), Some("Öffne es"));
        assert_eq!(finished_words(r#"{"finished":"Male ein"#), None);
        assert_eq!(finished_words(r#"{"finished":""}"#), None);
        assert_eq!(finished_words(r#"{"sure":1,"steps":[{"tool":"type_text","args":{"text":"\"finished\": \"x\""}}]}"#), None);
    }

    #[test]
    fn hears_how_sure_the_model_is() {
        assert_eq!(sure_steps(r#"{"sure": 2, "steps""#), 2);
        assert_eq!(sure_steps(r#"{"sure":0,"steps""#), 0);
        assert_eq!(sure_steps(r#"{"steps":[]}"#), 0);
        assert_eq!(steps_begin(r#"{"sure": 1, "steps":["#), Some(12));
        assert_eq!(steps_begin("```json\n{\"steps\":["), Some(9));
        assert_eq!(steps_begin(r#"{"thought":"the \"steps\"","steps":["#), None);
    }
}
