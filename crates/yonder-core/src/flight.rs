//! The ledger's state machines. Three are of what Yonder sends out: a
//! delivery to a bot's terminal (`deliveries.state`), the bot's answer to
//! its owner (`deliveries.reply`), and what WeChat held for the owner
//! (`held.state`). Each is taken to be sent (in flight), then goes, is
//! refused before anything went (and waits again), or may have gone
//! (never again, ADR 0005). Two are of what the owner follows
//! (`matters`): what came of a reminder (`deliveries.run`), and what a bot
//! asks (`asks.state`); one of what a bot waits for (`waits.state`), one
//! of what the owner hands over (`jobs.state`), and one of a worker's go
//! at a reminder (`shifts.state`). Every change of state in the ledger is an
//! edge of these tables, found at compile time (`Machine::edge`); what
//! AGENTS.md rule 2 asks of them is tested here.

/// Why a state is left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Taken to be sent: in flight.
    Take,
    /// It went.
    Went,
    /// Surely nothing went: it waits again.
    Refused,
    /// It may have gone: never again.
    Unsure,
    /// In flight when what sends it stopped: it may have gone.
    Restart,
    /// Waited past its limit.
    Timeout,
    /// What it needs is gone or never will be: its bot not defined, its
    /// terminal gone, more than a message holds, its answer in no file.
    Gone,
    /// Nothing is to be sent: the turn was stopped.
    Nothing,
    /// The bot, the owner, or what tells for them (`waits`), said so.
    Said,
}

/// A change of state: a ledger row in `from` goes to `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub from: &'static str,
    pub to: &'static str,
}

/// One state machine: a ledger column, the state its rows start in, the
/// states that end it, and its edges.
pub struct Machine {
    pub table: &'static str,
    pub column: &'static str,
    pub start: &'static str,
    pub ends: &'static [&'static str],
    pub edges: &'static [(&'static str, &'static str, Kind)],
}

use Kind::*;

pub const DELIVERY: Machine = Machine {
    table: "deliveries",
    column: "state",
    start: "pending",
    ends: &["sent", "lost"],
    edges: &[
        ("pending", "sending", Take),
        ("pending", "lost", Gone),
        ("sending", "sent", Went),
        ("sending", "pending", Refused),
        ("sending", "lost", Unsure),
        ("sending", "lost", Restart),
    ],
};

pub const ANSWER: Machine = Machine {
    table: "deliveries",
    column: "reply",
    start: "waiting",
    ends: &["answered", "failed", "stopped", "lost", "expired"],
    edges: &[
        ("waiting", "answering", Take),
        ("waiting", "stopped", Nothing),
        ("waiting", "lost", Gone),
        ("waiting", "failed", Gone),
        ("waiting", "expired", Timeout),
        ("answering", "answered", Went),
        ("answering", "failed", Unsure),
        ("answering", "failed", Restart),
    ],
};

pub const HELD: Machine = Machine {
    table: "held",
    column: "state",
    start: "held",
    ends: &["sent", "failed", "expired"],
    edges: &[
        ("held", "sending", Take),
        ("held", "expired", Timeout),
        ("sending", "sent", Went),
        ("sending", "held", Refused),
        ("sending", "failed", Unsure),
        ("sending", "failed", Restart),
    ],
};

pub const RUN: Machine = Machine {
    table: "deliveries",
    column: "run",
    start: "open",
    ends: &["done", "nothing", "failed", "silent"],
    edges: &[
        ("open", "done", Said),
        ("open", "nothing", Said),
        ("open", "failed", Said),
        ("open", "silent", Timeout),
    ],
};

pub const ASK: Machine = Machine {
    table: "asks",
    column: "state",
    start: "open",
    ends: &["answered", "dismissed", "withdrawn", "expired"],
    edges: &[
        ("open", "answered", Said),
        ("open", "dismissed", Said),
        ("open", "withdrawn", Said),
        ("open", "expired", Timeout),
    ],
};

pub const WAIT: Machine = Machine {
    table: "waits",
    column: "state",
    start: "open",
    ends: &["came", "expired", "unclear", "cancelled"],
    edges: &[
        ("open", "came", Said),
        ("open", "expired", Timeout),
        ("open", "unclear", Gone),
        ("open", "cancelled", Said),
    ],
};

pub const SHIFT: Machine = Machine {
    table: "shifts",
    column: "state",
    start: "due",
    ends: &["done", "nothing", "failed"],
    edges: &[
        ("due", "open", Went),
        ("due", "failed", Timeout),
        ("open", "done", Said),
        ("open", "nothing", Said),
        ("open", "failed", Said),
        ("open", "failed", Gone),
        ("open", "failed", Timeout),
    ],
};

pub const JOB: Machine = Machine {
    table: "jobs",
    column: "state",
    start: "open",
    ends: &["closed", "dropped", "expired"],
    edges: &[
        // Handed in: to the check, to its lead, or to the owner.
        ("open", "checking", Said),
        ("open", "looking", Said),
        ("open", "showing", Said),
        ("open", "dropped", Said),
        ("open", "expired", Timeout),
        ("checking", "done", Said),
        ("checking", "showing", Said),
        ("checking", "open", Said),
        ("checking", "open", Timeout),
        ("looking", "done", Said),
        ("looking", "open", Said),
        ("looking", "showing", Said),
        ("looking", "showing", Timeout),
        ("showing", "done", Said),
        ("showing", "open", Said),
        ("showing", "done", Timeout),
        // It was not, after all.
        ("done", "open", Said),
        ("done", "closed", Timeout),
    ],
};

impl Machine {
    /// Its edge from `from` to `to` for `kind`. Used in a `const`, one
    /// not in the table does not compile.
    pub const fn edge(&self, from: &'static str, to: &'static str, kind: Kind) -> Edge {
        let mut i = 0;
        while i < self.edges.len() {
            let (f, t, k) = self.edges[i];
            if same(f, from) && same(t, to) && k as u8 == kind as u8 {
                return Edge { from, to };
            }
            i += 1;
        }
        panic!("no such edge")
    }

    /// Whether a row may go from `from` to `to` in one or more steps (or none).
    pub fn reaches(&self, from: &str, to: &str) -> bool {
        let mut seen = vec![from];
        let mut i = 0;
        while i < seen.len() {
            for &(f, t, _) in self.edges {
                if f == seen[i] && !seen.contains(&t) {
                    seen.push(t);
                }
            }
            i += 1;
        }
        seen.contains(&to)
    }
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg(test)]
pub(crate) const SENDS: [&Machine; 3] = [&DELIVERY, &ANSWER, &HELD];

#[cfg(test)]
mod tests {
    use super::*;

    const MACHINES: [&Machine; 8] = [&DELIVERY, &ANSWER, &HELD, &RUN, &ASK, &WAIT, &JOB, &SHIFT];

    /// The states the ledger's schema allows in `m`'s column.
    fn schema_states(m: &Machine) -> Vec<String> {
        let schema = include_str!("schema.sql");
        let table = schema.split(&format!("CREATE TABLE {} (", m.table)).nth(1).unwrap().split(");").next().unwrap();
        let check = format!("CHECK ({} IN (", m.column);
        let line = table.lines().find(|l| l.trim_start().starts_with(&format!("{} ", m.column)) && l.contains(&check)).unwrap();
        let list = line.split(&check).nth(1).unwrap().split(')').next().unwrap();
        list.split(',').map(|s| s.trim().trim_matches('\'').to_owned()).collect()
    }

    fn states(m: &Machine) -> Vec<&'static str> {
        let mut all = vec![m.start];
        for &(f, t, _) in m.edges {
            for s in [f, t] {
                if !all.contains(&s) {
                    all.push(s);
                }
            }
        }
        all
    }

    fn out(m: &Machine, s: &str) -> Vec<(&'static str, Kind)> {
        m.edges.iter().filter(|e| e.0 == s).map(|e| (e.1, e.2)).collect()
    }

    /// The table is the schema's: every state it allows, none else, each
    /// reached from the start.
    #[test]
    fn the_tables_are_the_schema_s_states() {
        for m in MACHINES {
            let mut ours: Vec<String> = states(m).iter().map(|s| s.to_string()).collect();
            let mut schema = schema_states(m);
            ours.sort();
            schema.sort();
            assert_eq!(ours, schema, "{}.{}", m.table, m.column);
            for s in states(m) {
                assert!(m.reaches(m.start, s), "{}.{}: {s} is never reached", m.table, m.column);
            }
        }
    }

    /// AGENTS.md rule 2: an end is left by nothing; every other state has a
    /// way out that needs nothing from the other side (a time limit, a
    /// restart, the other side gone).
    #[test]
    fn every_state_but_an_end_has_a_way_out() {
        for m in MACHINES {
            for s in states(m) {
                let out = out(m, s);
                if m.ends.contains(&s) {
                    assert!(out.is_empty(), "{}.{}: end {s} is left: {out:?}", m.table, m.column);
                } else {
                    assert!(out.iter().any(|(_, k)| matches!(k, Timeout | Restart | Gone)), "{}.{}: {s} has no way out on its own: {out:?}", m.table, m.column);
                }
            }
        }
    }

    /// In flight (taken to be sent): stopped there, it may have gone, so
    /// it ends as one that may have gone, never to be sent again; only a
    /// sure refusal brings it back to wait.
    #[test]
    fn in_flight_a_restart_ends_it_unsure() {
        for m in SENDS {
            let flying: Vec<&str> = m.edges.iter().filter(|e| e.2 == Take).map(|e| e.1).collect();
            assert_eq!(flying.len(), 1, "{}.{}", m.table, m.column);
            for s in states(m) {
                let out = out(m, s);
                let restarts: Vec<&str> = out.iter().filter(|(_, k)| *k == Restart).map(|(t, _)| *t).collect();
                if !flying.contains(&s) {
                    assert!(restarts.is_empty(), "{}.{}: {s} is not in flight", m.table, m.column);
                    continue;
                }
                let unsure: Vec<&str> = out.iter().filter(|(_, k)| *k == Unsure).map(|(t, _)| *t).collect();
                let went: Vec<&str> = out.iter().filter(|(_, k)| *k == Went).map(|(t, _)| *t).collect();
                assert_eq!(restarts.len(), 1, "{}.{}: {s}", m.table, m.column);
                assert!(m.ends.contains(&restarts[0]) && unsure == restarts && !went.contains(&restarts[0]), "{}.{}: {s} restarted goes to {restarts:?}", m.table, m.column);
                for (t, k) in out {
                    assert!(m.ends.contains(&t) || k == Refused, "{}.{}: {s} goes back to {t} for {k:?}", m.table, m.column);
                }
            }
        }
    }

    #[test]
    fn edges_are_found_by_their_ends_and_kind() {
        const CUT: Edge = DELIVERY.edge("sending", "lost", Restart);
        assert_eq!(CUT, Edge { from: "sending", to: "lost" });
        assert!(ANSWER.reaches("waiting", "answered") && !ANSWER.reaches("answered", "waiting") && HELD.reaches("sending", "held"));
    }
}
