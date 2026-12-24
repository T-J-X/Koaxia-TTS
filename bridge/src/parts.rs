//! What a line asks for, from SAPI's text fragments: runs of text to say (with SAPI's rate and
//! volume as they stood), silences, and bookmarks.
//!
//! Spoken Players (the addon) puts a few things in a line beyond its text, and the voicepack's
//! engine understands them; this engine must too, or it would read them out:
//! - `{sp:N}` at the start: the speaker of a multi-speaker model. Kafka has one: dropped.
//! - `spmap:<serial>:<part>:<count>:<entries>` bookmarks: which voice each group member speaks
//!   with, sent ahead of a boss fight in silent lines. Kept, never spoken.
//! - `spwho:<name>` bookmark: a line whose sender the game hid from the addon (its chat lockdown
//!   in boss fights). Said in that member's voice: muted members stay silent, members with
//!   another voice are handed to that voice's own engine (`Plan::Delegate`).
//! - lines at volume 0: the addon's warm-up lines. Nothing is said (no GPU work), but the server
//!   is woken if it is down.

use std::collections::HashMap;
use std::sync::Mutex;

/// One SAPI fragment, reduced to what the engine uses.
#[derive(Clone, Debug, PartialEq)]
pub enum Frag {
    Speak {
        text: String,
        rate: i32,
        volume: u32,
        pitch: i32,
    },
    Silence(u32),
    Bookmark(String),
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub rate: i32,
    pub volume: u32,
    pub pitch: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Say(Run),
    Silence(u32),
    Mark(String),
}

/// Fragments joined into runs that share rate, volume and pitch.
pub fn parts(frags: &[Frag]) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    for frag in frags {
        match frag {
            Frag::Speak {
                text,
                rate,
                volume,
                pitch,
            } => {
                if text.is_empty() {
                    continue;
                }
                match out.last_mut() {
                    Some(Part::Say(run)) if run.rate == *rate && run.volume == *volume && run.pitch == *pitch => {
                        run.text.push(' ');
                        run.text.push_str(text);
                    }
                    _ => out.push(Part::Say(Run {
                        text: text.clone(),
                        rate: *rate,
                        volume: *volume,
                        pitch: *pitch,
                    })),
                }
            }
            Frag::Silence(ms) => out.push(Part::Silence(*ms)),
            Frag::Bookmark(name) => out.push(Part::Mark(name.clone())),
            Frag::Other => {}
        }
    }
    out
}

/// Takes `{sp:N}` off the start of the first run with text; returns N if it was there.
pub fn take_speaker_code(parts: &mut Vec<Part>) -> Option<i32> {
    let index = parts
        .iter()
        .position(|p| matches!(p, Part::Say(run) if !run.text.trim().is_empty()))?;
    let Part::Say(run) = &mut parts[index] else { return None };
    let rest = run.text.trim_start().strip_prefix("{sp:")?;
    let end = rest.find('}')?;
    let speaker = rest[..end].trim().parse::<i32>().ok();
    run.text = rest[end + 1..].trim_start().to_string();
    if run.text.is_empty() {
        parts.remove(index);
    }
    speaker
}

/// A group member as the addon described them.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub voice: String,
    pub speaker: i32,
    pub pitch: i32,
    pub volume: u32,
    pub muted: bool,
}

#[derive(Default)]
pub struct Group {
    serial: String,
    pending: HashMap<String, Member>,
    members: HashMap<String, Member>,
}

impl Group {
    /// Takes an `spmap:` bookmark (the voicepack engine's format: entries
    /// `<name>=<voice>,<speaker>,<pitch>,<volume>,<muted 0|1>` separated by `;`; the last part
    /// replaces the group). True for any map bookmark.
    pub fn take_map(&mut self, mark: &str) -> bool {
        let Some(rest) = mark.strip_prefix("spmap:") else {
            return false;
        };
        let mut fields = rest.splitn(4, ':');
        let (Some(serial), Some(part), Some(count), Some(entries)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return true;
        };
        let (Ok(part), Ok(count)) = (part.parse::<u32>(), count.parse::<u32>()) else {
            return true;
        };
        if part <= 1 || self.serial != serial {
            self.serial = serial.to_string();
            self.pending.clear();
        }
        for entry in entries.split(';') {
            let Some((name, about)) = entry.split_once('=') else {
                continue;
            };
            let fields: Vec<&str> = about.split(',').collect();
            if fields.len() < 5 || name.trim().is_empty() {
                continue;
            }
            self.pending.insert(
                name.trim().to_lowercase(),
                Member {
                    voice: fields[0].trim().to_string(),
                    speaker: fields[1].trim().parse().unwrap_or(0),
                    pitch: fields[2].trim().parse::<i32>().unwrap_or(0).clamp(-6, 6),
                    volume: fields[3].trim().parse::<u32>().unwrap_or(100).min(100),
                    muted: fields[4].trim() == "1",
                },
            );
        }
        if part >= count {
            self.members = std::mem::take(&mut self.pending);
        }
        true
    }

    /// A hidden line's sender: by full name ("name-realm"), else by the name alone when only one
    /// member has it.
    pub fn member(&self, name: &str) -> Option<Member> {
        let name = name.trim().to_lowercase();
        if let Some(member) = self.members.get(&name) {
            return Some(member.clone());
        }
        let short = name.split('-').next().unwrap_or(&name);
        let mut alike = self
            .members
            .iter()
            .filter(|(key, _)| key.split('-').next() == Some(short));
        let (_, member) = alike.next()?;
        if alike.next().is_some() {
            return None;
        }
        Some(member.clone())
    }

    pub fn len(&self) -> usize {
        self.members.len()
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }
}

/// What to do with a line.
#[derive(Debug, PartialEq)]
pub enum Plan {
    /// Say nothing: a group map, a muted member, nothing sayable.
    Silent,
    /// A warm-up line (volume 0): say nothing, but make sure the server is up.
    WarmUp,
    /// Say these parts with this voice. `volume` (0-100) scales the line.
    Speak { parts: Vec<Part>, volume: u32 },
    /// A hidden line from a member who speaks with another voice: hand it to that voice's engine.
    Delegate {
        voice: String,
        speaker: i32,
        pitch: i32,
        volume: u32,
        parts: Vec<Part>,
    },
}

fn sayable(parts: &[Part]) -> bool {
    parts
        .iter()
        .any(|p| matches!(p, Part::Say(run) if !run.text.trim().is_empty()))
}

/// Decides what a line is. `base_volume`: SAPI's volume for the voice (0-100).
pub fn plan(mut parts: Vec<Part>, base_volume: u32, group: &Mutex<Group>, own_voice: &str) -> Plan {
    take_speaker_code(&mut parts);
    let maps = parts
        .iter()
        .filter(|p| matches!(p, Part::Mark(m) if m.starts_with("spmap:")))
        .count();
    if maps > 0 {
        if let Ok(mut group) = group.lock() {
            for part in &parts {
                if let Part::Mark(mark) = part {
                    group.take_map(mark);
                }
            }
        }
        return Plan::Silent;
    }
    if !sayable(&parts) {
        return Plan::Silent;
    }
    let all_quiet = parts
        .iter()
        .all(|p| !matches!(p, Part::Say(run) if run.volume > 0 && !run.text.trim().is_empty()));
    if base_volume == 0 || all_quiet {
        return Plan::WarmUp;
    }
    let who = parts.iter().find_map(|p| match p {
        Part::Mark(mark) => mark.strip_prefix("spwho:").map(str::to_string),
        _ => None,
    });
    parts.retain(|p| !matches!(p, Part::Mark(_)));
    let Some(who) = who else {
        return Plan::Speak { parts, volume: 100 };
    };
    let member = group.lock().ok().and_then(|g| g.member(&who));
    match member {
        None => Plan::Speak { parts, volume: 100 },
        Some(m) if m.muted => Plan::Silent,
        Some(m) if !m.voice.is_empty() && !m.voice.eq_ignore_ascii_case(own_voice) => Plan::Delegate {
            voice: m.voice,
            speaker: m.speaker,
            pitch: m.pitch,
            volume: m.volume,
            parts,
        },
        Some(m) => Plan::Speak {
            parts,
            volume: m.volume,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn say(text: &str) -> Frag {
        Frag::Speak {
            text: text.into(),
            rate: 0,
            volume: 100,
            pitch: 0,
        }
    }

    fn texts(plan: &Plan) -> Vec<String> {
        let parts = match plan {
            Plan::Speak { parts, .. } | Plan::Delegate { parts, .. } => parts,
            _ => return vec![],
        };
        parts
            .iter()
            .filter_map(|p| {
                if let Part::Say(r) = p {
                    Some(r.text.clone())
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn joins_runs_with_the_same_settings() {
        let frags = vec![
            say("Hello"),
            say("there"),
            Frag::Speak {
                text: "fast".into(),
                rate: 5,
                volume: 100,
                pitch: 0,
            },
            Frag::Silence(200),
            Frag::Other,
            say(""),
        ];
        assert_eq!(
            parts(&frags),
            vec![
                Part::Say(Run {
                    text: "Hello there".into(),
                    rate: 0,
                    volume: 100,
                    pitch: 0
                }),
                Part::Say(Run {
                    text: "fast".into(),
                    rate: 5,
                    volume: 100,
                    pitch: 0
                }),
                Part::Silence(200),
            ]
        );
    }

    #[test]
    fn speaker_code_is_removed() {
        let mut p = parts(&[say("{sp:3} Hi Yourname")]);
        assert_eq!(take_speaker_code(&mut p), Some(3));
        assert_eq!(
            p,
            vec![Part::Say(Run {
                text: "Hi Yourname".into(),
                rate: 0,
                volume: 100,
                pitch: 0
            })]
        );
        let mut only = parts(&[say("{sp:0}"), Frag::Silence(5)]);
        take_speaker_code(&mut only);
        assert_eq!(only, vec![Part::Silence(5)]);
        let mut none = parts(&[say("{spx} text")]);
        assert_eq!(take_speaker_code(&mut none), None);
    }

    #[test]
    fn group_map_lines_are_silent_and_kept() {
        let group = Mutex::new(Group::default());
        let first = vec![
            Frag::Bookmark("spmap:7:1:2:Anna-Realm=Spoken Players Orc Male,2,1,80,0".into()),
            say(" "),
        ];
        assert_eq!(plan(parts(&first), 100, &group, "Spoken Players Kafka"), Plan::Silent);
        assert!(group.lock().unwrap().is_empty()); // not complete until part 2 of 2
        let second = vec![Frag::Bookmark(
            "spmap:7:2:2:Bob=Spoken Players Kafka,0,0,50,0;Mute=x,0,0,100,1".into(),
        )];
        assert_eq!(plan(parts(&second), 100, &group, "Spoken Players Kafka"), Plan::Silent);
        let g = group.lock().unwrap();
        assert_eq!(g.len(), 3);
        assert_eq!(g.member("anna").unwrap().speaker, 2);
        assert_eq!(g.member("ANNA-realm").unwrap().volume, 80);
    }

    #[test]
    fn hidden_lines_follow_the_member() {
        let group = Mutex::new(Group::default());
        group.lock().unwrap().take_map(
            "spmap:1:1:1:Anna-A=Spoken Players Orc Male,2,1,80,0;Bob-B=Spoken Players Kafka,0,0,50,0;Mute-C=Spoken Players Kafka,0,0,100,1");
        let own = "Spoken Players Kafka";
        let line = |who: &str| parts(&[Frag::Bookmark(format!("spwho:{who}")), say("pull now")]);
        assert_eq!(plan(line("Mute-C"), 100, &group, own), Plan::Silent);
        match plan(line("Bob-B"), 100, &group, own) {
            Plan::Speak { volume, ref parts } => {
                assert_eq!(volume, 50);
                assert!(parts.iter().all(|p| !matches!(p, Part::Mark(_))));
            }
            other => panic!("{other:?}"),
        }
        let delegated = plan(line("anna"), 100, &group, own);
        assert!(
            matches!(delegated, Plan::Delegate { ref voice, speaker: 2, pitch: 1, volume: 80, .. } if voice == "Spoken Players Orc Male")
        );
        assert_eq!(texts(&delegated), vec!["pull now"]);
        assert_eq!(texts(&plan(line("Stranger"), 100, &group, own)), vec!["pull now"]);
    }

    #[test]
    fn ambiguous_short_names_are_not_guessed() {
        let mut group = Group::default();
        group.take_map("spmap:1:1:1:Anna-A=v1,0,0,100,0;Anna-B=v2,0,0,100,0");
        assert!(group.member("anna").is_none());
        assert_eq!(group.member("anna-b").unwrap().voice, "v2");
    }

    #[test]
    fn warm_up_and_empty_lines() {
        let group = Mutex::new(Group::default());
        let own = "Kafka";
        assert_eq!(plan(parts(&[say("hello")]), 0, &group, own), Plan::WarmUp);
        let quiet = vec![Frag::Speak {
            text: "hello".into(),
            rate: 0,
            volume: 0,
            pitch: 0,
        }];
        assert_eq!(plan(parts(&quiet), 100, &group, own), Plan::WarmUp);
        assert_eq!(
            plan(parts(&[say("  "), Frag::Silence(100)]), 100, &group, own),
            Plan::Silent
        );
        assert_eq!(plan(parts(&[say("{sp:2}")]), 100, &group, own), Plan::Silent);
        assert_eq!(
            texts(&plan(
                parts(&[Frag::Bookmark("Start".into()), say("{sp:1} hi")]),
                100,
                &group,
                own
            )),
            vec!["hi"]
        );
    }

    #[test]
    fn malformed_maps_are_still_silent() {
        let group = Mutex::new(Group::default());
        for mark in ["spmap:", "spmap:1:x:1:a=b", "spmap:1:1:1:noequals;=x,0,0,0,0;a=short"] {
            assert_eq!(
                plan(parts(&[Frag::Bookmark(mark.into())]), 100, &group, "K"),
                Plan::Silent
            );
        }
        assert!(group.lock().unwrap().is_empty());
    }
}
