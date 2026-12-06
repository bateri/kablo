//! What the relay says of the program's status: the records and counters the screen keeps,
//! with the times and the owner the relay stamps on the records.
//!
//! The screen reads no clock (its records carry the order in which they were reported, not
//! when); the relay stamps them when it sees a record is new or was reported again: at the
//! moment it feeds the screen when nobody is attached, and at the next look when the screen's
//! thread is the one that read it (at most [`crate::relay`]'s look interval later). A record
//! that was there when this relay began (it took the place of another, and the status came
//! with the marks) has no time and no owner: the relay does not know them, and says so by
//! leaving them out.

use std::collections::HashMap;

use kablo_proto::v1::{Activity, Notice, StatusRecord};
use kablo_screen::{Screen, Status};

/// The longest title the relay says, in bytes. The program that sets it sets what it likes.
const MAX_TITLE_BYTES: usize = 1024;

/// What the relay knows of when a record was reported, and by whom.
#[derive(Default)]
pub(crate) struct Stamps {
    by_id: HashMap<String, Stamp>,
}

struct Stamp {
    /// The record's `updated` and `entered` when they were stamped: the record is new, or
    /// was reported again, or came into another state, when they are not what the screen
    /// says now.
    updated: u64,
    entered: u64,
    updated_at: Option<u64>,
    since: Option<u64>,
    owner: Option<Vec<u8>>,
}

impl Stamps {
    /// Takes the records the screen has as they are, with no time and no owner: they were
    /// reported before the relay that stamps began.
    pub(crate) fn baseline(&mut self, status: &Status) {
        self.by_id.clear();
        for record in status.records().iter() {
            self.by_id.insert(
                record.id.clone(),
                Stamp {
                    updated: record.updated,
                    entered: record.entered,
                    updated_at: None,
                    since: None,
                    owner: None,
                },
            );
        }
    }

    /// Brings the stamps up to the records the screen has: a record that is new or was
    /// reported again since is stamped `now` and with `owner`, which is asked for once and
    /// only if something needs it; one that came into another state has its `since` at `now`;
    /// one that is gone is forgotten.
    pub(crate) fn stamp(
        &mut self,
        status: &Status,
        now: Option<u64>,
        owner: &mut dyn FnMut() -> Option<Vec<u8>>,
    ) {
        let mut asked: Option<Option<Vec<u8>>> = None;
        for record in status.records().iter() {
            let stamp = self
                .by_id
                .entry(record.id.clone())
                .or_insert_with(|| Stamp {
                    updated: record.updated.wrapping_sub(1),
                    entered: record.entered.wrapping_sub(1),
                    updated_at: None,
                    since: None,
                    owner: None,
                });
            if stamp.updated != record.updated {
                stamp.updated = record.updated;
                stamp.updated_at = now;
                stamp.owner = asked.get_or_insert_with(&mut *owner).clone();
            }
            if stamp.entered != record.entered {
                stamp.entered = record.entered;
                stamp.since = now;
            }
        }
        self.by_id
            .retain(|id, _| status.records().get(id).is_some());
    }

    /// What the relay says of the screen's status and title, with the stamps.
    pub(crate) fn activity(&self, screen: &Screen) -> Activity {
        let status = screen.status();
        let mut activity = Activity::default();
        if status.known() {
            let records = status.records();
            activity.records = Some(
                records
                    .iter()
                    .map(|record| {
                        let mut said = StatusRecord::new(&record.id, record.state.as_str());
                        said.kind = record.kind.map(|kind| kind.as_str().to_owned());
                        said.progress = record.progress;
                        said.app.clone_from(&record.app);
                        said.effective_app = records.effective_app(&record.id).map(str::to_owned);
                        said.title.clone_from(&record.title);
                        said.msg.clone_from(&record.msg);
                        if let Some(stamp) = self.by_id.get(&record.id) {
                            said.updated_at = stamp.updated_at;
                            said.since = stamp.since;
                            said.owner.clone_from(&stamp.owner);
                        }
                        said
                    })
                    .collect(),
            );
        }
        activity.title = screen.title().map(|title| clip(title, MAX_TITLE_BYTES));
        activity.command_running = status.running();
        activity.bells = status.bells();
        activity.notices = status.notices();
        activity.notice = status
            .notice()
            .map(|notice| Notice::new(notice.title.as_deref(), &notice.body));
        activity.ended = status.ended();
        activity.exit = status.exit();
        activity
    }
}

/// `text` cut to at most `max` bytes, at a character.
fn clip(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    // A report in the words the programs write them (the screen's tests have the rest).
    fn screen_after(stream: &[u8]) -> Screen {
        let mut screen = Screen::new(80, 24, 10);
        screen.feed(stream);
        screen
    }

    fn report(id: &str, state: &str) -> Vec<u8> {
        format!("\x1b]7501;id={id}:state={state}\x07").into_bytes()
    }

    #[test]
    fn a_record_is_stamped_when_it_is_new_or_reported_again_and_its_since_moves_with_its_state() {
        let mut screen = screen_after(&report("a", "working"));
        let mut stamps = Stamps::default();
        let mut asked = 0;
        let mut owner = || {
            asked += 1;
            Some(b"claude".to_vec())
        };
        stamps.stamp(screen.status(), Some(100), &mut owner);
        let said = stamps.activity(&screen).records.unwrap();
        assert_eq!(said.len(), 1);
        assert_eq!((said[0].updated_at, said[0].since), (Some(100), Some(100)));
        assert_eq!(said[0].owner.as_deref(), Some(b"claude".as_slice()));

        // The same state again: reported again, not entered again.
        screen.feed(&report("a", "working"));
        stamps.stamp(screen.status(), Some(150), &mut owner);
        let said = stamps.activity(&screen).records.unwrap();
        assert_eq!((said[0].updated_at, said[0].since), (Some(150), Some(100)));

        // Another state: both move. A stamp with nothing changed leaves them alone and asks
        // nobody.
        screen.feed(&report("a", "done"));
        stamps.stamp(screen.status(), Some(200), &mut owner);
        stamps.stamp(screen.status(), Some(999), &mut owner);
        let said = stamps.activity(&screen).records.unwrap();
        assert_eq!((said[0].updated_at, said[0].since), (Some(200), Some(200)));
        assert_eq!(said[0].state, "done");
        assert_eq!(asked, 3);
    }

    #[test]
    fn what_was_there_before_the_relay_has_no_time_and_one_that_is_gone_is_forgotten() {
        let mut screen = screen_after(&report("old", "working"));
        let mut stamps = Stamps::default();
        stamps.baseline(screen.status());
        let said = stamps.activity(&screen).records.unwrap();
        assert_eq!(said.len(), 1);
        assert_eq!(
            (said[0].updated_at, said[0].since, said[0].owner.clone()),
            (None, None, None)
        );

        screen.feed(&report("new", "blocked"));
        let mut owner = || None;
        stamps.stamp(screen.status(), Some(7), &mut owner);
        let said = stamps.activity(&screen).records.unwrap();
        let old = said.iter().find(|r| r.id == "old").unwrap();
        let new = said.iter().find(|r| r.id == "new").unwrap();
        assert_eq!(old.updated_at, None);
        assert_eq!(new.updated_at, Some(7));

        screen.feed(b"\x1b]7501;id=old:state=clear\x07");
        stamps.stamp(screen.status(), Some(8), &mut owner);
        assert_eq!(stamps.by_id.len(), 1);
    }

    #[test]
    fn records_are_not_known_when_the_screen_does_not_know_them() {
        let mut screen = Screen::new(80, 24, 10);
        let stamps = Stamps::default();
        assert_eq!(stamps.activity(&screen).records, Some(Vec::new()));
        screen.status_unknown();
        assert_eq!(stamps.activity(&screen).records, None);
    }

    #[test]
    fn the_title_is_cut_at_a_character() {
        assert_eq!(clip("abc".into(), 2), "ab");
        assert_eq!(clip("aéb".into(), 2), "a");
        assert_eq!(clip("ab".into(), 2), "ab");
        let screen = screen_after(format!("\x1b]2;{}\x07", "é".repeat(2000)).as_bytes());
        let title = Stamps::default().activity(&screen).title.unwrap();
        assert!(title.len() <= MAX_TITLE_BYTES && title.starts_with('é'));
    }
}
