//! Proposals: anybody suggests something, and the people of the project vote.
//!
//! Everyone who may write in the project has one vote. More than half have to
//! be for it, then the proposal becomes a task. It is declined as soon as that
//! many can no longer be reached.

use crate::db::{Db, Fail, Outcome, Session, fail, from_word, json, limited, word};
use brainlink_proto::{rules, *};
use rusqlite::{OptionalExtension, Row, params};

/// What became of a request, and who has to hear about it.
#[derive(Debug)]
pub struct Decision {
    pub proposal: Proposal,
    /// An accepted proposal is a task from now on.
    pub task: Option<Task>,
    pub news: Vec<Message>,
}

impl Db {
    const PROPOSAL: &str =
        "SELECT id, project, title, body, by, state, created, updated, decided_by, task FROM proposals";

    fn proposal_row(r: &Row) -> rusqlite::Result<Proposal> {
        Ok(Proposal {
            id: r.get(0)?,
            project: r.get(1)?,
            title: r.get(2)?,
            body: r.get(3)?,
            by: r.get(4)?,
            state: from_word(r.get(5)?)?,
            created: r.get(6)?,
            updated: r.get(7)?,
            decided_by: r.get(8)?,
            task: r.get(9)?,
            votes: Vec::new(),
            voters: 0,
        })
    }

    fn with_votes(&self, mut p: Proposal) -> Outcome<Proposal> {
        p.votes = self
            .conn
            .prepare_cached("SELECT user, yes FROM votes WHERE proposal = ?1 ORDER BY at, user")?
            .query_map([p.id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        // The owner of the server may vote without being a member.
        p.voters = self
            .conn
            .prepare_cached(
                "SELECT count(*) FROM (SELECT user FROM members WHERE project = ?1 AND access != 'read'
                 UNION SELECT user FROM votes WHERE proposal = ?2)",
            )?
            .query_row(params![p.project, p.id], |r| r.get(0))?;
        Ok(p)
    }

    fn proposal(&self, id: i64) -> Outcome<Proposal> {
        let found = self
            .conn
            .prepare_cached(&format!("{} WHERE id = ?1", Self::PROPOSAL))?
            .query_row([id], Self::proposal_row)
            .optional()?;
        self.with_votes(found.ok_or_else(|| Fail(ErrorCode::NotFound, format!("no proposal {id}")))?)
    }

    pub fn proposals(&self, s: &Session, project: &str) -> Outcome<Vec<Proposal>> {
        self.need(s, project, Access::Read)?;
        let sql = format!("{} WHERE project = ?1 ORDER BY state != 'open', updated DESC LIMIT 200", Self::PROPOSAL);
        let list: Vec<Proposal> =
            self.conn.prepare_cached(&sql)?.query_map([project], Self::proposal_row)?.collect::<Result<_, _>>()?;
        list.into_iter().map(|p| self.with_votes(p)).collect()
    }

    pub fn add_proposal(&self, s: &Session, project: &str, title: &str, body: &str, by: &str) -> Outcome<Proposal> {
        self.need(s, project, Access::Write)?;
        self.own(s, by)?;
        limited(title, 300, "title")?;
        limited(body, 16 * 1024, "description")?;
        if title.trim().is_empty() {
            return fail(ErrorCode::Invalid, "title is empty");
        }
        self.conn.execute(
            "INSERT INTO proposals(project, title, body, by, state, created, updated) VALUES (?1, ?2, ?3, ?4, 'open', ?5, ?5)",
            params![project, title.trim(), body.trim(), by, now_ms()],
        )?;
        self.proposal(self.conn.last_insert_rowid())
    }

    /// Casts, changes or takes back the vote of a person.
    pub fn vote(&self, s: &Session, id: i64, yes: Option<bool>) -> Outcome<Decision> {
        let p = self.proposal(id)?;
        self.need(s, &p.project, Access::Write)?;
        if s.user.is_empty() {
            return fail(ErrorCode::Denied, "only people with their own access may vote");
        }
        if p.state == ProposalState::Accepted {
            return fail(ErrorCode::Conflict, "this proposal was accepted already");
        }
        if let Some(who) = &p.decided_by {
            return fail(ErrorCode::Conflict, format!("{who} declined this proposal already"));
        }
        let tx = self.conn.unchecked_transaction()?;
        match yes {
            Some(yes) => tx.execute(
                "INSERT INTO votes(proposal, user, yes, at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(proposal, user) DO UPDATE SET yes = excluded.yes, at = excluded.at",
                params![id, s.user, yes, now_ms()],
            )?,
            None => tx.execute("DELETE FROM votes WHERE proposal = ?1 AND user = ?2", params![id, s.user])?,
        };
        let p = self.proposal(id)?;
        let task = self.settle(&p, result(&p), None)?;
        tx.commit()?;
        self.decided(s, p.state, id, task)
    }

    /// Ends a vote early. Whoever suggested something may take it back, the
    /// rest is for those who manage the project.
    pub fn decide(&self, s: &Session, id: i64, accept: bool) -> Outcome<Decision> {
        let p = self.proposal(id)?;
        let own = rules::user_of(&p.by) == s.user;
        self.need(s, &p.project, if own && !accept { Access::Write } else { Access::Admin })?;
        if s.user.is_empty() {
            return fail(ErrorCode::Denied, "only people with their own access may decide");
        }
        let wanted = if accept { ProposalState::Accepted } else { ProposalState::Declined };
        if p.state == ProposalState::Accepted || p.state == wanted {
            return fail(ErrorCode::Conflict, format!("this proposal was {} already", word(p.state)));
        }
        let tx = self.conn.unchecked_transaction()?;
        let task = self.settle(&p, wanted, Some(&s.user))?;
        tx.commit()?;
        self.decided(s, p.state, id, task)
    }

    fn settle(&self, p: &Proposal, state: ProposalState, by: Option<&str>) -> Outcome<Option<Task>> {
        let mut task = None;
        if state == ProposalState::Accepted {
            let (yes, no) = p.count();
            let how = match by {
                Some(who) => format!("accepted by {who}"),
                None => format!("accepted with {yes} for and {no} against"),
            };
            let gap = if p.body.is_empty() { "" } else { "\n" };
            self.conn.execute(
                "INSERT INTO tasks(project, title, body, state, by, updated, git) VALUES (?1, ?2, ?3, 'open', ?4, ?5, ?6)",
                params![
                    p.project,
                    p.title,
                    format!("{}{gap}[{}] From a proposal, {how}.", p.body, rules::SERVER),
                    p.by,
                    now_ms(),
                    json(&GitRef::default())
                ],
            )?;
            task = Some(self.task(self.conn.last_insert_rowid())?);
        }
        self.conn.execute(
            "UPDATE proposals SET state = ?2, decided_by = ?3, task = ?4, updated = ?5 WHERE id = ?1",
            params![p.id, word(state), by, task.as_ref().map(|t| t.id), now_ms()],
        )?;
        Ok(task)
    }

    /// Whoever suggested something hears what became of it, unless they
    /// decided it themselves.
    fn decided(&self, s: &Session, before: ProposalState, id: i64, task: Option<Task>) -> Outcome<Decision> {
        let p = self.proposal(id)?;
        let (yes, no) = p.count();
        let end = match (&task, p.state) {
            (Some(task), _) => format!("was accepted and is now task #{}", task.id),
            (None, ProposalState::Declined) if p.state != before => match &p.decided_by {
                Some(who) => format!("was declined by {who}"),
                None => format!("was declined, {yes} for and {no} against"),
            },
            _ => return Ok(Decision { proposal: p, task, news: Vec::new() }),
        };
        let mut news = Vec::new();
        if p.by != s.user {
            let text = format!("Your proposal “{}” {end}", p.title);
            news = self.tell(&Session::server(), &p.project, vec![(&p.by, text)], None, rules::SERVER);
        }
        Ok(Decision { proposal: p, task, news })
    }
}

fn result(p: &Proposal) -> ProposalState {
    let (yes, no) = p.count();
    if yes >= p.needed() {
        ProposalState::Accepted
    } else if p.voters - no.min(p.voters) < p.needed() {
        ProposalState::Declined
    } else {
        ProposalState::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::{code, setup};
    use ProposalState::*;

    #[test]
    fn people_decide_what_gets_built() {
        let (mut db, anna, ben) = setup();
        db.register(&ben, "s1", "claude", "app", &GitRef::default(), Some("Shop"), None).unwrap();
        let agent = "ben/claude-1";

        // An agent suggests something. Both have to be for it: one of two is not more than half.
        let p = db.add_proposal(&ben, "app", " Dark mode ", "Easier on the eyes.", agent).unwrap();
        assert_eq!((p.title.as_str(), p.state, p.voters, p.needed(), p.votes.len()), ("Dark mode", Open, 2, 2, 0));
        let one = db.vote(&anna, p.id, Some(true)).unwrap();
        assert!(one.proposal.state == Open && one.task.is_none() && one.news.is_empty());
        // A change of mind, back and forth.
        assert_eq!(db.vote(&anna, p.id, Some(false)).unwrap().proposal.state, Declined);
        assert_eq!(db.vote(&anna, p.id, None).unwrap().proposal.state, Open);
        db.vote(&anna, p.id, Some(true)).unwrap();
        let end = db.vote(&ben, p.id, Some(true)).unwrap();
        let task = end.task.unwrap();
        assert_eq!((end.proposal.state, end.proposal.task), (Accepted, Some(task.id)));
        assert_eq!((task.title.as_str(), task.by.as_str(), task.state), ("Dark mode", agent, TaskState::Open));
        assert!(
            task.body.starts_with("Easier on the eyes.\n[brainlink] ") && task.body.contains("2 for and 0 against")
        );
        // The agent hears it, from the server.
        assert_eq!(
            (end.news.len(), end.news[0].conv.as_str(), end.news[0].body.as_str()),
            (1, "ben/claude-1|brainlink", "Your proposal “Dark mode” was accepted and is now task #1.")
        );
        assert_eq!(code(db.vote(&anna, p.id, Some(false))), ErrorCode::Conflict);
        assert_eq!(code(db.decide(&anna, p.id, false)), ErrorCode::Conflict);
        assert_eq!(db.tasks(&anna, "app", false).unwrap().len(), 1);

        // Whoever manages the project does not have to wait, and may think again.
        let p = db.add_proposal(&ben, "app", "Blinking text", "", "ben").unwrap();
        assert_eq!(code(db.decide(&ben, p.id, true)), ErrorCode::Denied);
        let end = db.decide(&anna, p.id, false).unwrap();
        assert_eq!((end.proposal.state, end.proposal.decided_by.as_deref()), (Declined, Some("anna")));
        assert_eq!(end.news[0].body, "Your proposal “Blinking text” was declined by anna.");
        assert_eq!(code(db.vote(&ben, p.id, Some(true))), ErrorCode::Conflict);
        assert_eq!(db.decide(&anna, p.id, true).unwrap().proposal.state, Accepted);

        // Taking back something of one's own is no news.
        let p = db.add_proposal(&ben, "app", "Oops", "", "ben").unwrap();
        let end = db.decide(&ben, p.id, false).unwrap();
        assert!(end.proposal.state == Declined && end.news.is_empty());
        let states: Vec<_> = db.proposals(&ben, "app").unwrap().iter().map(|p| p.state).collect();
        assert_eq!(states.len(), 3);
    }

    #[test]
    fn votes_follow_the_rights_in_the_project() {
        let (mut db, anna, ben) = setup();
        db.invite(Some(&anna), &[3; 16], "mia", false, &[("app".into(), Access::Read)], 1).unwrap();
        let mia = db.join("dev-mia", "tower", &[3; 16]).unwrap();
        db.create_project(&anna, "secret", "Secret", &[]).unwrap();
        let p = db.add_proposal(&anna, "app", "Search", "", "anna").unwrap();
        // Reading along gives no vote, and does not count.
        assert_eq!((p.voters, code(db.vote(&mia, p.id, Some(true)))), (2, ErrorCode::Denied));
        assert_eq!(code(db.add_proposal(&mia, "app", "x", "", "mia")), ErrorCode::Denied);
        assert_eq!(db.proposals(&mia, "app").unwrap().len(), 1);
        assert_eq!(code(db.add_proposal(&ben, "app", "x", "", "anna")), ErrorCode::Denied);
        assert_eq!(code(db.add_proposal(&ben, "app", "  ", "", "ben")), ErrorCode::Invalid);
        let hidden = db.add_proposal(&anna, "secret", "Hidden", "", "anna").unwrap();
        assert_eq!(code(db.vote(&ben, hidden.id, Some(true))), ErrorCode::NotFound);
        assert_eq!(code(db.proposals(&ben, "secret")), ErrorCode::NotFound);
        // The web page of the server belongs to nobody in particular.
        let web = Session { device: "web".into(), device_name: "web".into(), user: String::new(), owner: true };
        assert_eq!(code(db.vote(&web, p.id, Some(true))), ErrorCode::Denied);
        assert_eq!(code(db.decide(&web, p.id, true)), ErrorCode::Denied);

        // With three votes, two are enough, and one against is not the end.
        db.set_member(&anna, "app", "mia", Some(Access::Write)).unwrap();
        assert_eq!(db.vote(&mia, p.id, Some(false)).unwrap().proposal.state, Open);
        db.vote(&ben, p.id, Some(true)).unwrap();
        assert_eq!(db.vote(&anna, p.id, Some(true)).unwrap().proposal.state, Accepted);

        // Alone, one vote decides.
        assert_eq!(db.vote(&anna, hidden.id, Some(true)).unwrap().proposal.state, Accepted);
        db.delete_project(&anna, "app").unwrap();
        let left: i64 = db.conn.query_row("SELECT count(*) FROM votes", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 1);
    }
}
