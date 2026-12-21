//! Hears when someone starts and stops talking, from the microphone's level
//! alone, so nobody has to press a button to say "I am done".
//!
//! It keeps a running idea of how loud the room is and calls anything well
//! above that speech. A pause of most of a second after speech ends the turn.

/// What one more slice of sound means.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Heard {
    Nothing,
    /// Speech has just begun.
    Started,
    /// The speaker has stopped: the recording is a complete request.
    Ended,
    /// A long time with no speech at all.
    Idle,
}

const START_MS: u32 = 120;
const MIN_SPEECH_MS: u32 = 250;
const END_SILENCE_MS: u32 = 850;
const IDLE_MS: u32 = 7000;
/// Nobody talks for longer than this in one go; a stuck loud noise must not hold the mic.
const MAX_SPEECH_MS: u32 = 30_000;

pub struct Vad {
    floor: f32,
    loud_ms: u32,
    quiet_ms: u32,
    speech_ms: u32,
    waited_ms: u32,
    talking: bool,
    /// How long a pause ends the turn, in milliseconds.
    pause_ms: u32,
    /// How loud the current speaker has been.
    voice: f32,
}

impl Default for Vad {
    fn default() -> Self {
        Vad { floor: 0.01, loud_ms: 0, quiet_ms: 0, speech_ms: 0, waited_ms: 0, talking: false, pause_ms: END_SILENCE_MS, voice: 0.0 }
    }
}

impl Vad {
    /// A detector that waits `pause_ms` of silence before calling a request finished.
    pub fn with_pause(pause_ms: u32) -> Self {
        Vad { pause_ms, ..Vad::default() }
    }

    /// The level above which sound counts as a voice. Once someone is
    /// talking the bar is lower, so the soft ends of words still count.
    fn threshold(&self) -> f32 {
        let bar = (self.floor * 2.6).clamp(0.025, 0.5);
        // While talking, "still talking" is judged against the voice itself:
        // a quarter of how loud it has been, so room noise after a clear
        // voice reads as silence, while a faint voice keeps its soft endings.
        if self.talking { (bar * 0.7).max(self.voice * 0.25) } else { bar }
    }

    /// Someone is talking, though they may be between words.
    pub fn talking(&self) -> bool {
        self.talking
    }

    /// How long the current speaker has been quiet, in milliseconds.
    pub fn quiet_ms(&self) -> u32 {
        if self.talking { self.quiet_ms } else { 0 }
    }

    /// How much speech this turn has held so far, in milliseconds.
    pub fn speech_ms(&self) -> u32 {
        if self.talking { self.speech_ms } else { 0 }
    }

    /// Takes the peak level (0 to 1) of the last `ms` milliseconds.
    pub fn feed(&mut self, level: f32, ms: u32) -> Heard {
        let loud = level > self.threshold();
        // The room's own noise: follow it down at once, up only slowly, and
        // not at all while someone is talking. A quiet voice must not be
        // mistaken for the room getting louder.
        if level < self.floor {
            self.floor += (level - self.floor) * 0.3;
        } else if !loud && !self.talking {
            self.floor += (level - self.floor) * 0.04;
        } else {
            // A steady noise that was taken for a voice becomes the room's
            // level after a few seconds. A real voice dips between words,
            // which pulls this straight back down.
            self.floor += (level - self.floor) * 0.004;
        }
        self.floor = self.floor.clamp(0.002, 0.2);
        if !self.talking {
            self.loud_ms = if loud { self.loud_ms + ms } else { 0 };
            self.waited_ms += ms;
            if self.loud_ms >= START_MS {
                self.talking = true;
                self.voice = level;
                self.speech_ms = self.loud_ms;
                self.quiet_ms = 0;
                return Heard::Started;
            }
            if self.waited_ms >= IDLE_MS {
                self.waited_ms = 0;
                return Heard::Idle;
            }
            return Heard::Nothing;
        }
        if loud {
            self.voice = self.voice.max(level);
            self.speech_ms += ms;
            self.quiet_ms = 0;
        } else {
            self.quiet_ms += ms;
        }
        let finished = self.quiet_ms >= self.pause_ms && self.speech_ms >= MIN_SPEECH_MS;
        let blip = self.quiet_ms >= self.pause_ms && self.speech_ms < MIN_SPEECH_MS;
        if finished || self.speech_ms + self.quiet_ms >= MAX_SPEECH_MS {
            *self = Vad { floor: self.floor, pause_ms: self.pause_ms, ..Vad::default() };
            return Heard::Ended;
        }
        if blip {
            // A cough or a door: not a request. Go back to waiting.
            *self = Vad { floor: self.floor, pause_ms: self.pause_ms, ..Vad::default() };
        }
        Heard::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(vad: &mut Vad, level: f32, ms: u32) -> Vec<Heard> {
        (0..ms / 50).map(|_| vad.feed(level, 50)).filter(|h| *h != Heard::Nothing).collect()
    }

    #[test]
    fn a_sentence_then_a_pause_ends_the_turn() {
        let mut vad = Vad::default();
        assert!(run(&mut vad, 0.01, 600).is_empty(), "a quiet room is nothing");
        assert_eq!(run(&mut vad, 0.4, 1500), vec![Heard::Started]);
        assert!(run(&mut vad, 0.01, 400).is_empty(), "a breath between words does not end it");
        assert!(run(&mut vad, 0.35, 800).is_empty());
        assert_eq!(run(&mut vad, 0.01, 1000), vec![Heard::Ended]);
        // And it is ready for the next sentence.
        assert_eq!(run(&mut vad, 0.4, 600), vec![Heard::Started]);
    }

    #[test]
    fn a_short_noise_is_not_a_request() {
        let mut vad = Vad::default();
        assert_eq!(run(&mut vad, 0.5, 150), vec![Heard::Started]);
        assert!(run(&mut vad, 0.01, 1200).is_empty(), "a cough ends in nothing");
    }

    #[test]
    fn a_noisy_room_raises_the_bar() {
        let mut vad = Vad::default();
        assert!(run(&mut vad, 0.025, 3000).is_empty(), "steady fan noise");
        assert!(run(&mut vad, 0.05, 600).is_empty(), "a little above the fan is still not speech");
        assert_eq!(run(&mut vad, 0.4, 600), vec![Heard::Started]);
    }

    #[test]
    fn a_quiet_voice_is_not_chopped() {
        // A faint voice over a room that is not silent: words at 0.09 to 0.13
        // with dips to 0.05 between them, room noise around 0.02 to 0.03.
        let mut vad = Vad::default();
        assert!(run(&mut vad, 0.02, 2000).is_empty());
        let mut events = Vec::new();
        for _ in 0..6 {
            events.extend(run(&mut vad, 0.11, 300));
            events.extend(run(&mut vad, 0.05, 150));
        }
        assert_eq!(events, vec![Heard::Started], "one sentence, not several");
        assert_eq!(run(&mut vad, 0.02, 1200), vec![Heard::Ended]);
    }

    #[test]
    fn room_noise_after_a_clear_voice_is_silence() {
        let mut vad = Vad::default();
        run(&mut vad, 0.02, 1500);
        assert_eq!(run(&mut vad, 0.4, 1200), vec![Heard::Started]);
        assert_eq!(run(&mut vad, 0.035, 1200), vec![Heard::Ended], "0.035 is noise next to a voice at 0.4");
    }

    #[test]
    fn a_steady_hum_does_not_hold_the_microphone() {
        let mut vad = Vad::default();
        run(&mut vad, 0.01, 1000);
        // A fan switches on: louder than the room was, and it never stops.
        let events = run(&mut vad, 0.08, 20_000);
        assert_eq!(events.iter().filter(|e| **e == Heard::Ended).count(), 1, "{events:?}");
        assert!(run(&mut vad, 0.08, 5_000).iter().all(|e| *e == Heard::Idle), "after that the hum is just the room");
    }

    #[test]
    fn silence_goes_idle() {
        let mut vad = Vad::default();
        assert_eq!(run(&mut vad, 0.005, 7000), vec![Heard::Idle]);
    }
}
