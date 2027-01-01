//! How the timeline of a room is set out: which messages share a heading,
//! and which lines about the room become one.
//!
//! The model keeps every message and every happening as an entry of its
//! own. Shown like that, three short messages in a row repeat a name and a
//! time three times over, and coming into a room with four people in it
//! takes nine lines. [`rows`] is what the chat shows instead. The web page
//! does the same in its own `app.js`.

use crate::model::{Entry, EntryKind};
use flowerchat_protocol::PeerId;

/// How many minutes a heading, or a line about the room, holds for. After
/// that the next one is due, so that the time beside it stays true.
const HOLDS_FOR: u32 = 5;

/// Something that happened in the room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Happening {
    /// We came into this room, and these were there.
    WeJoined {
        room: String,
        with: Vec<String>,
    },
    /// Someone came into the room. They are not connected to us yet.
    Arrived(String),
    Connected(String),
    LostConnection(String),
    /// No connection to them could be made.
    Unreachable(String),
    Left(String),
    /// Anything else, as it is to be read.
    Other(String),
}

/// A row of the chat.
#[derive(Debug)]
pub enum Row<'a> {
    /// What happened in the room, from this time on.
    Happened { time: &'a str, text: String },
    /// Any other entry. One without a `heading` goes on under the one
    /// before it, from the same person.
    Entry { entry: &'a Entry, heading: bool },
}

/// The rows that show `timeline`, each with the place of its first entry.
pub fn rows(timeline: &[Entry]) -> Vec<(usize, Row<'_>)> {
    let mut rows = Vec::new();
    // Whose heading we are under, and since when.
    let mut under: Option<(&str, Option<PeerId>, &str)> = None;
    let mut at = 0;
    while let Some(entry) = timeline.get(at) {
        let first = at;
        at += 1;
        let author = match &entry.kind {
            EntryKind::Event(happening) => {
                let mut run = vec![happening];
                while let Some(Entry {
                    time,
                    kind: EntryKind::Event(next),
                }) = timeline.get(at)
                    && holds(&entry.time, time)
                {
                    run.push(next);
                    at += 1;
                }
                let text = told(&run);
                let time = &entry.time;
                rows.push((first, Row::Happened { time, text }));
                under = None;
                continue;
            }
            EntryKind::Notice(_) => None,
            EntryKind::Message { from, by, .. } => Some((from.as_str(), *by)),
            EntryKind::File { from, file } => Some((from.as_str(), file.owner)),
        };
        let goes_on = under.is_some_and(|(from, by, since)| {
            author == Some((from, by)) && holds(since, &entry.time)
        });
        if !goes_on {
            under = author.map(|(from, by)| (from, by, entry.time.as_str()));
        }
        let heading = !goes_on;
        rows.push((first, Row::Entry { entry, heading }));
    }
    rows
}

/// Whether what began at `since` still holds at `now`, both as `HH:MM`.
/// Past midnight the clock begins again.
fn holds(since: &str, now: &str) -> bool {
    let minutes = |time: &str| {
        let (hours, minutes) = time.split_once(':')?;
        Some(hours.parse::<u32>().ok()? * 60 + minutes.parse::<u32>().ok()?)
    };
    match (minutes(since), minutes(now)) {
        (Some(since), Some(now)) => (now + 24 * 60 - since) % (24 * 60) < HOLDS_FOR,
        _ => false,
    }
}

/// One line for all of `run`, which happened in this order.
fn told(run: &[&Happening]) -> String {
    #[derive(Clone, Copy, PartialEq)]
    enum What {
        Arrived,
        Joined,
        Connected,
        LostConnection,
        Unreachable,
        Left,
    }
    enum Piece<'a> {
        WeJoined(&'a str, &'a [String]),
        Someone(&'a str, What),
        Other(&'a str),
    }

    let mut pieces: Vec<Piece<'_>> = Vec::new();
    for happening in run {
        let piece = match happening {
            Happening::WeJoined { room, with } => Piece::WeJoined(room, with),
            Happening::Arrived(name) => Piece::Someone(name, What::Arrived),
            Happening::LostConnection(name) => Piece::Someone(name, What::LostConnection),
            Happening::Unreachable(name) => Piece::Someone(name, What::Unreachable),
            Happening::Left(name) => Piece::Someone(name, What::Left),
            Happening::Other(text) => Piece::Other(text),
            Happening::Connected(name) => {
                // That the connection came about is what one expects of
                // someone who was just said to be here.
                let last = pieces.iter_mut().rev().find(|piece| match piece {
                    Piece::WeJoined(_, with) => with.contains(name),
                    Piece::Someone(someone, _) => someone == name,
                    Piece::Other(_) => false,
                });
                match last {
                    Some(Piece::WeJoined(..)) => continue,
                    Some(Piece::Someone(_, what)) if *what == What::Arrived => {
                        *what = What::Joined;
                        continue;
                    }
                    _ => Piece::Someone(name, What::Connected),
                }
            }
        };
        pieces.push(piece);
    }

    let mut told: Vec<String> = Vec::new();
    let mut at = 0;
    while let Some(piece) = pieces.get(at) {
        at += 1;
        told.push(match piece {
            Piece::WeJoined(room, []) => format!("You joined {room}"),
            Piece::WeJoined(room, with) => {
                let with: Vec<&str> = with.iter().map(String::as_str).collect();
                format!("You joined {room}, with {}", names(&with))
            }
            Piece::Other(text) => (*text).to_owned(),
            Piece::Someone(name, what) => {
                let mut who = vec![*name];
                while let Some(Piece::Someone(name, same)) = pieces.get(at)
                    && same == what
                {
                    who.push(name);
                    at += 1;
                }
                let what = match what {
                    What::Arrived => "joined, connecting",
                    What::Joined => "joined",
                    What::Connected => "connected",
                    What::LostConnection => "lost connection",
                    What::Unreachable => "could not be reached",
                    What::Left => "left",
                };
                format!("{} {what}", names(&who))
            }
        });
    }
    told.join(" · ")
}

/// "alex", "alex and sam", "alex, sam and jo".
fn names(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [before @ .., last] => format!("{} and {last}", before.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::Happening::*;
    use super::*;

    fn joined(with: &[&str]) -> Happening {
        WeJoined {
            room: "lounge".into(),
            with: with.iter().map(|name| (*name).into()).collect(),
        }
    }

    fn event(time: &str, happening: Happening) -> Entry {
        Entry {
            time: time.into(),
            kind: EntryKind::Event(happening),
        }
    }

    fn message(time: &str, from: &str, by: Option<PeerId>) -> Entry {
        Entry {
            time: time.into(),
            kind: EntryKind::Message {
                from: from.into(),
                by,
                text: "hi".into(),
            },
        }
    }

    /// The lines about the room, and for every other entry whether it has
    /// a heading.
    fn shown(timeline: &[Entry]) -> Vec<String> {
        rows(timeline)
            .into_iter()
            .map(|(_, row)| match row {
                Row::Happened { time, text } => format!("{time} {text}"),
                Row::Entry { heading: true, .. } => "heading".into(),
                Row::Entry { heading: false, .. } => "goes on".into(),
            })
            .collect()
    }

    #[test]
    fn what_happens_together_is_told_together() {
        for (run, line) in [
            (vec![joined(&[])], "You joined lounge"),
            (
                vec![
                    joined(&["alex", "sam"]),
                    Connected("sam".into()),
                    Connected("alex".into()),
                ],
                "You joined lounge, with alex and sam",
            ),
            (
                vec![joined(&["alex", "sam"]), Unreachable("sam".into())],
                "You joined lounge, with alex and sam · sam could not be reached",
            ),
            (vec![Arrived("jo".into())], "jo joined, connecting"),
            (
                vec![Arrived("jo".into()), Connected("jo".into())],
                "jo joined",
            ),
            (
                vec![
                    Arrived("jo".into()),
                    Arrived("kim".into()),
                    Arrived("mika".into()),
                    Connected("kim".into()),
                    Connected("jo".into()),
                ],
                "jo and kim joined · mika joined, connecting",
            ),
            // The connection that is news is told of.
            (vec![Connected("jo".into())], "jo connected"),
            (
                vec![
                    Arrived("jo".into()),
                    Connected("jo".into()),
                    LostConnection("jo".into()),
                    Connected("jo".into()),
                ],
                "jo joined · jo lost connection · jo connected",
            ),
            (
                vec![
                    Left("jo".into()),
                    Left("kim".into()),
                    Left("sam".into()),
                    Other("alex started sharing a screen".into()),
                ],
                "jo, kim and sam left · alex started sharing a screen",
            ),
        ] {
            assert_eq!(told(&run.iter().collect::<Vec<_>>()), line);
        }
    }

    #[test]
    fn a_line_ends_with_a_message_and_after_a_while() {
        let left = |time: &str, name: &str| event(time, Left(name.into()));
        assert_eq!(
            shown(&[
                left("20:58", "alex"),
                left("21:02", "sam"),
                left("21:03", "kim"),
                message("21:03", "jo", Some(5)),
                left("21:03", "mika"),
            ]),
            [
                "20:58 alex and sam left",
                "21:03 kim left",
                "heading",
                "21:03 mika left"
            ]
        );
    }

    #[test]
    fn a_heading_holds_for_one_person_and_a_while() {
        let jo = |time| message(time, "jo", Some(5));
        assert_eq!(
            shown(&[jo("23:58"), jo("23:59"), jo("00:02"), jo("00:03")]),
            ["heading", "goes on", "goes on", "heading"]
        );
        // Two people may go by one name.
        let other = message("23:59", "jo", Some(6));
        assert_eq!(
            shown(&[jo("23:58"), other, jo("23:59")]),
            ["heading", "heading", "heading"]
        );
        // What happened in between is not theirs.
        let between = event("23:58", Left("sam".into()));
        assert_eq!(
            shown(&[jo("23:58"), between, jo("23:58")]),
            ["heading", "23:58 sam left", "heading"]
        );
    }

    #[test]
    fn a_notice_stands_alone() {
        let notice = || Entry {
            time: "21:00".into(),
            kind: EntryKind::Notice("it did not work".into()),
        };
        assert_eq!(
            shown(&[notice(), notice(), event("21:00", Left("sam".into()))]),
            ["heading", "heading", "21:00 sam left"]
        );
    }
}
