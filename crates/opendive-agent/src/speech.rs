//! Hands a long sentence to the agent part by part.
//!
//! As soon as the user has gone on to the next instruction, the part before it is complete. The agent then
//! works on that part as if nothing else had been said, with everything it can do. What follows is kept
//! here meanwhile, and becomes the next task once the part is done.

use crate::chain::{self, LINKS, VERBS, word};
use opendive_core::{SteerEvent, SteerSignal, SteerSource};
use tokio::sync::broadcast::{Receiver, error::{RecvError, TryRecvError}};

/// The user takes back what they just said. Nobody waits for the current part then.
const REVOKES: &[&str] = &["stop", "stopp", "stoppe", "halt", "warte", "wait", "nein", "cancel", "abbrechen", "abbruch", "vergiss", "forget"];

/// How far one utterance has been worked off.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    session: Option<u64>,
    utterance: Option<u64>,
    /// So many of its words belong to parts that are done.
    skip: usize,
    /// The word the rest began with. The recognizer sometimes joins or parts the words before it.
    begins: String,
    /// Said before this utterance and not done yet.
    lead: String,
}

pub struct Speech<'a> {
    rx: &'a mut Receiver<SteerEvent>,
    progress: Progress,
    /// The newest words of the current utterance, as the agent sees them.
    shown: usize,
    /// What is to be done after the current part.
    kept: Option<SteerEvent>,
    /// The user took something back, so everything goes straight to the agent.
    revoked: bool,
}

fn set_text(ev: &mut SteerEvent, text: String) {
    ev.word_count = text.split_whitespace().count();
    (ev.stable_prefix, ev.provisional_tail) = if ev.is_final { (text.clone(), String::new()) } else { (String::new(), text.clone()) };
    ev.text = text;
}

/// "Ja und öffne Paint" adds to what was said, "öffne Paint" is something new.
fn goes_on(text: &str) -> Option<bool> {
    let mut linked = false;
    for w in text.split_whitespace().map(word) {
        if LINKS.contains(&w.as_str()) {
            linked = true;
        } else if !crate::loose::is_idle(&w) {
            return Some(linked && VERBS.contains(&w.as_str()));
        }
    }
    None
}

impl<'a> Speech<'a> {
    pub fn new(rx: &'a mut Receiver<SteerEvent>, progress: Progress) -> Self {
        Self { rx, progress, shown: 0, kept: None, revoked: false }
    }

    pub fn progress(&self) -> Progress {
        self.progress.clone()
    }

    fn is_current(&self, ev: &SteerEvent) -> bool {
        ev.utterance.is_some() && ev.utterance == self.progress.utterance && ev.session == self.progress.session
    }

    /// The event without the parts that are done. `None` if nothing is left of it.
    pub fn trim(&mut self, mut ev: SteerEvent) -> Option<SteerEvent> {
        if !ev.is_user_intent() {
            return Some(ev);
        }
        if !self.is_current(&ev) {
            self.progress = Progress { session: ev.session, utterance: ev.utterance, ..Progress::default() };
            self.shown = ev.text.split_whitespace().count();
            return Some(ev);
        }
        let p = &self.progress;
        if p.skip > 0 || !p.lead.is_empty() {
            let words: Vec<&str> = ev.text.split_whitespace().collect();
            let near = (0..=2).flat_map(|d| [p.skip + d, p.skip.saturating_sub(d)])
                .find(|&at| at > 0 && words.get(at).is_some_and(|w| word(w) == p.begins));
            let rest = words.get(near.unwrap_or(p.skip)..).unwrap_or_default().join(" ");
            let text = [p.lead.as_str(), &rest].join(" ").trim().to_string();
            if text.is_empty() {
                return None;
            }
            ev.delta = None;
            set_text(&mut ev, text);
        }
        self.shown = ev.text.split_whitespace().count();
        Some(ev)
    }

    /// Cuts `input` down to the parts that are complete, if the model is needed for them.
    pub fn take_finished_part(&mut self, input: &mut SteerEvent, apps: Option<&opendive_cursor::AppCatalog>) -> bool {
        self.take(input, |text| chain::finished_part(text, apps))
    }

    /// The same for the words the model calls finished. It understands any wording.
    pub fn take_named_part(&mut self, input: &mut SteerEvent, finished: &str, apps: Option<&opendive_cursor::AppCatalog>) -> bool {
        self.take(input, |text| {
            let (part, rest) = chain::named_part(text, finished, apps)?;
            // "Male einen Hund, nein warte" takes it back.
            (!rest.split_whitespace().any(|w| REVOKES.contains(&word(w).as_str()))).then_some((part, rest))
        })
    }

    fn take(&mut self, input: &mut SteerEvent, cut: impl for<'t> Fn(&'t str) -> Option<(&'t str, &'t str)>) -> bool {
        if input.is_final || self.kept.is_some() || !matches!(input.source, SteerSource::VoicePartial | SteerSource::VoiceFinal) || !self.is_current(input) {
            return false;
        }
        let Some((part, rest)) = cut(&input.text) else { return false };
        let (part, rest) = (part.to_string(), rest.to_string());
        let total = input.text.split_whitespace().count();
        // Words of earlier utterances may come first. They must all be part of what is done now.
        let earlier = total.saturating_sub(self.shown);
        let Some(done) = (total - rest.split_whitespace().count()).checked_sub(earlier) else { return false };
        let lead: Vec<&str> = self.progress.lead.split_whitespace().collect();
        let skip = done.saturating_sub(lead.len());
        self.progress.lead = lead.get(done..).unwrap_or_default().join(" ");
        self.progress.skip += skip;
        if skip > 0 {
            self.progress.begins = word(rest.split_whitespace().next().unwrap_or(""));
        }
        let mut kept = input.clone();
        kept.delta = None;
        set_text(&mut kept, rest);
        self.shown = kept.word_count;
        self.kept = Some(kept);
        self.revoked = false;
        input.is_final = true;
        input.source = SteerSource::VoiceFinal;
        input.delta = None;
        set_text(input, part);
        true
    }

    /// What was said after the part that is done now.
    pub fn next_part(&mut self) -> Option<SteerEvent> {
        self.kept.take().filter(|ev| !crate::loose::says_nothing(&ev.text))
    }

    /// Whether the agent should hear this now.
    fn admit(&mut self, ev: SteerEvent) -> Option<SteerEvent> {
        if !ev.is_user_intent() {
            return Some(ev);
        }
        if self.kept.is_none() {
            // Nothing is left of it, except that the user has stopped speaking.
            return if self.revoked && self.is_current(&ev) { Some(ev) } else { self.trim(ev) };
        }
        if !self.is_current(&ev) {
            match goes_on(&ev.text) {
                Some(true) => {
                    let lead = self.kept.as_ref().map(|k| k.text.clone()).unwrap_or_default();
                    self.progress = Progress { session: ev.session, utterance: ev.utterance, lead, ..Progress::default() };
                }
                // "Ja und" is not enough to tell. More words or the end will follow.
                None if !ev.is_final => return None,
                Some(false) if !crate::agenda::goes_back_after(&ev.text) => {
                    // Someone who asks for something new has moved on.
                    self.kept = None;
                    return self.trim(ev);
                }
                _ => return Some(ev),
            }
        }
        let is_end = ev.is_final || ev.signal == SteerSignal::UtteranceEnd;
        let mut ev = self.trim(ev)?;
        let writes = chain::dictates(&ev.text);
        let revoked = ev.text.split_whitespace().position(|w| !writes && REVOKES.contains(&word(w).as_str()));
        if let Some(at) = revoked {
            self.kept = None;
            self.revoked = true;
            let text = ev.text.split_whitespace().skip(at).collect::<Vec<_>>().join(" ");
            set_text(&mut ev, text);
            // Words after the end of a sentence count as a new one.
            ev.utterance = ev.utterance.map(|u| u | 1 << 63);
            self.progress.utterance = None;
            return Some(ev);
        }
        ev.is_final = is_end;
        ev.text_changed = true;
        if ev.signal == SteerSignal::UtteranceEnd { ev.signal = SteerSignal::Speech; }
        self.kept = Some(ev);
        None
    }

    pub fn try_recv(&mut self) -> Result<SteerEvent, TryRecvError> {
        loop {
            let ev = self.rx.try_recv()?;
            if let Some(ev) = self.admit(ev) { return Ok(ev); }
        }
    }

    pub async fn recv(&mut self) -> Result<SteerEvent, RecvError> {
        loop {
            let ev = self.rx.recv().await?;
            if let Some(ev) = self.admit(ev) { return Ok(ev); }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rx.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::broadcast;

    fn partial(utterance: u64, text: &str) -> SteerEvent {
        SteerEvent::voice_partial(text, "", text.split_whitespace().count()).in_session(1).in_utterance(utterance)
    }

    fn last(utterance: u64, text: &str) -> SteerEvent {
        SteerEvent::voice_final(text, text.split_whitespace().count()).in_session(1).in_utterance(utterance)
    }

    #[test]
    fn a_long_sentence_is_worked_off_part_by_part() {
        let (tx, mut rx) = broadcast::channel(16);
        let mut speech = Speech::new(&mut rx, Progress::default());
        let mut input = speech.trim(partial(1, "Male den Eiffelturm und")).unwrap();
        assert!(!speech.take_finished_part(&mut input, None), "more may follow");
        let mut input = speech.trim(partial(1, "Male den Eiffelturm und mach einen")).unwrap();
        assert!(speech.take_finished_part(&mut input, None));
        assert_eq!((input.text.as_str(), input.is_final), ("Male den Eiffelturm", true));
        // The user goes on while the first part is worked on. "Eiffelturm" became two words.
        tx.send(partial(1, "Male den Eiffel Turm und mach einen Steckbrief von ihm")).unwrap();
        assert!(speech.try_recv().is_err());
        tx.send(partial(1, "Male den Eiffelturm und mach einen Steckbrief von ihm und speicher ihn")).unwrap();
        assert!(speech.try_recv().is_err());
        let mut input = speech.next_part().unwrap();
        assert!(speech.take_finished_part(&mut input, None));
        assert_eq!(input.text, "mach einen Steckbrief von ihm");
        tx.send(last(1, "Male den Eiffelturm und mach einen Steckbrief von ihm und speicher ihn ab")).unwrap();
        assert!(speech.try_recv().is_err());
        let end = speech.next_part().unwrap();
        assert_eq!((end.text.as_str(), end.is_final), ("speicher ihn ab", true));
        assert!(speech.next_part().is_none());
        // The next run may still hear of the same sentence.
        let progress = speech.progress();
        let mut later = Speech::new(&mut rx, progress);
        assert_eq!(later.trim(last(1, "Male den Eiffelturm und mach einen Steckbrief von ihm und speicher ihn ab")).unwrap().text, "speicher ihn ab");
        assert_eq!(later.trim(last(2, "Öffne YouTube")).unwrap().text, "Öffne YouTube");
    }

    #[test]
    fn the_model_may_name_the_finished_part() {
        let (tx, mut rx) = broadcast::channel(16);
        let mut speech = Speech::new(&mut rx, Progress::default());
        let mut input = speech.trim(partial(1, "Mal den Turm ach und so nen Steckbrief")).unwrap();
        assert!(!speech.take_finished_part(&mut input, None));
        assert!(speech.take_named_part(&mut input, "Mal den Turm", None));
        assert_eq!((input.text.as_str(), input.is_final), ("Mal den Turm", true));
        tx.send(last(1, "Mal den Turm ach und so nen Steckbrief dazu wäre cool")).unwrap();
        assert!(speech.try_recv().is_err());
        assert_eq!(speech.next_part().unwrap().text, "ach und so nen Steckbrief dazu wäre cool");
        let mut input = speech.trim(partial(2, "Mal den Turm und nein warte")).unwrap();
        assert!(!speech.take_named_part(&mut input, "Mal den Turm", None));
    }

    #[test]
    fn a_pause_adds_to_the_list_and_something_new_ends_it() {
        let begin = |speech: &mut Speech| {
            let mut input = speech.trim(partial(1, "Male ein Haus und mach einen")).unwrap();
            assert!(speech.take_finished_part(&mut input, None));
        };
        let (tx, mut rx) = broadcast::channel(16);
        let mut speech = Speech::new(&mut rx, Progress::default());
        begin(&mut speech);
        for ev in [last(1, "Male ein Haus und mach einen Garten dazu"), partial(2, "ja und"), partial(2, "ja und dann öffne Paint"), last(2, "ja und dann öffne Paint nochmal")] {
            tx.send(ev).unwrap();
        }
        assert!(speech.try_recv().is_err());
        assert_eq!(speech.next_part().unwrap().text, "mach einen Garten dazu ja und dann öffne Paint nochmal");

        let mut speech = Speech::new(&mut rx, Progress::default());
        begin(&mut speech);
        tx.send(last(2, "Öffne YouTube")).unwrap();
        assert_eq!(speech.try_recv().unwrap().text, "Öffne YouTube");
        assert!(speech.next_part().is_none());

        let mut speech = Speech::new(&mut rx, Progress::default());
        begin(&mut speech);
        tx.send(partial(1, "Male ein Haus und mach einen nein warte male")).unwrap();
        tx.send(last(1, "Male ein Haus und mach einen nein warte male lieber einen Baum")).unwrap();
        let first = speech.try_recv().unwrap();
        assert_eq!(first.text, "nein warte male");
        assert!(speech.next_part().is_none());
    }
}
