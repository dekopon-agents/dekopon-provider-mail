//! What every mail store must do, seen the way an agent sees it: through the `mail` command.
//! It knows no store, so a store passes it by being behind the command.

use std::{
    thread::sleep,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Printed {
    pub status: u8,
    pub stdout: String,
    pub stderr: String,
}

/// Runs `mail` with these words as this agent of this person.
pub type Mail<'a> = &'a dyn Fn((&str, &str), &[&str]) -> Printed;

pub const PLANNER: (&str, &str) = ("planner", "alice");
pub const REVIEWER: (&str, &str) = ("reviewer", "alice");
pub const BOBS: (&str, &str) = ("reviewer", "bob");

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Listed {
    pub id: String,
    pub from: String,
    pub sent: String,
    pub subject: String,
}

pub fn done(printed: Printed) -> String {
    assert_eq!((printed.status, &*printed.stderr), (0, ""), "{printed:?}");
    printed.stdout
}

/// The reason a command gave for doing nothing.
pub fn refused(printed: Printed) -> String {
    assert_ne!(printed.status, 0, "{printed:?}");
    assert_eq!(printed.stdout, "", "{printed:?}");
    printed.stderr
}

pub fn list(mail: Mail, who: (&str, &str)) -> Vec<Listed> {
    let listing = done(mail(who, &["list"]));
    if listing == "no unread mail\n" {
        return Vec::new();
    }
    listing
        .lines()
        .map(|line| {
            let mut fields = line.splitn(4, "  ").map(str::to_owned);
            let mut field = || fields.next().expect("four fields");
            Listed {
                id: field(),
                from: field(),
                sent: field(),
                subject: field(),
            }
        })
        .collect()
}

/// The listing once this many mails are in it: a store may deliver a moment after it takes a mail.
pub fn arrived(mail: Mail, who: (&str, &str), count: usize) -> Vec<Listed> {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let listed = list(mail, who);
        if listed.len() >= count || Instant::now() > until {
            assert_eq!(listed.len(), count, "{listed:?}");
            return listed;
        }
        sleep(Duration::from_millis(50));
    }
}

/// What `mail list --count` prints, for the gateway to read.
fn count(mail: Mail, who: (&str, &str)) -> String {
    done(mail(who, &["list", "--count"]))
}

/// Four mailboxes' worth of behaviour. Each agent here has an empty mailbox, and the store's policy
/// lets it write to every other.
pub fn conforms(mail: Mail) {
    for reader in [PLANNER, REVIEWER, BOBS] {
        assert_eq!(list(mail, reader), []);
        assert_eq!(count(mail, reader), "0\n");
    }

    let bodies = [
        "Which release?\n\nThe notes name two.".to_owned(),
        "From now on: été ✓\n.\n..two dots\n\ttabbed  \nno newline at the end".to_owned(),
        "- a list, not an option".to_owned(),
        "\"".repeat(8 * 1024 / 2 - 1),
    ];
    for body in &bodies {
        done(mail(PLANNER, &["send", "reviewer", body]));
    }

    let unread = arrived(mail, REVIEWER, bodies.len());
    assert_eq!(count(mail, REVIEWER), "4\n");
    assert!(unread.iter().all(|listed| listed.from == "planner"));
    assert_eq!(unread[0].subject, "Which release?");
    assert_eq!(unread[1].subject, "From now on: été ✓");

    for other in [BOBS, PLANNER] {
        assert_eq!(list(mail, other), []);
        let reason = refused(mail(other, &["read", &unread[0].id]));
        assert!(reason.contains("`mail list`"), "{reason}");
    }
    assert_eq!(list(mail, REVIEWER), unread, "a refused read marks nothing");

    for (index, (listed, body)) in unread.iter().zip(&bodies).enumerate() {
        let read = done(mail(REVIEWER, &["read", &listed.id]));
        assert_eq!(
            read,
            format!(
                "from planner, sent {}\n\n{body}\n\nTo answer: mail send planner \"...\" (`mail who` shows whether you can)\n",
                listed.sent
            )
        );
        let rest = &unread[index + 1..];
        assert_eq!(list(mail, REVIEWER), rest);
        assert_eq!(count(mail, REVIEWER), format!("{}\n", rest.len()));
        assert_eq!(done(mail(REVIEWER, &["read", &listed.id])), read);
    }
    refused(mail(REVIEWER, &["read", "9999999"]));

    done(mail(PLANNER, &["send", "reviewer@bob", "Across."]));
    let across = arrived(mail, BOBS, 1);
    assert_eq!(across[0].from, "planner@alice");
    done(mail(BOBS, &["send", &across[0].from, "Back."]));
    assert_eq!(arrived(mail, PLANNER, 1)[0].from, "reviewer@bob");

    for nobody in ["nobody", "nobody@bob", "planner@nobody"] {
        let reason = refused(mail(PLANNER, &["send", nobody, "hello"]));
        assert!(reason.contains("nothing was sent"), "{reason}");
        assert!(reason.contains("`mail who`"), "{reason}");
    }

    let who = done(mail(PLANNER, &["who"]));
    let names: Vec<&str> = who
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    assert_eq!(names, ["reviewer", "reviewer@bob"]);
    for name in names {
        done(mail(PLANNER, &["send", name, "You are listed."]));
    }
}
