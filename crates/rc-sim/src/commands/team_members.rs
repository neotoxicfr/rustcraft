//! Team of every member, kept up to date by each membership change
//! (`RUSTCRAFT_OPT_TEAMMEMBERINDEX`, default 1): the team of a holder (decorated names, `team=`
//! filters, friendly fire) and the push rules of the mobs are one lookup instead of a scan of
//! every team's members, and joining or leaving no longer throws a rebuilt index away (a rebuild
//! on demand costs O(members) at each read that follows a write, O(N²) when they alternate).
//! `0`: teams scanned, push index rebuilt on demand (the former way).

use hashbrown::{HashMap, HashSet};

use super::scores::Team;
use crate::nbtio::canonical_uuid;

/// Member → rank of its team in the board's team list. A member registered in several teams (a
/// save, a team created already filled) belongs to the first one of the list, like a scan.
#[derive(Debug, Clone, Default)]
pub struct TeamMembers {
    /// Members whose name is an entity UUID in canonical text: looked up by UUID, without text.
    by_uuid: HashMap<u128, u32>,
    /// The other members (players, plain names, UUIDs in another text form).
    by_name: HashMap<String, u32>,
    /// Members registered more than once (in several teams, or twice in one): only their leaving
    /// looks for the team they still belong to. Never filled by joins alone (joining leaves the
    /// old team first).
    shared: HashSet<String>,
}

impl TeamMembers {
    /// Index of `teams`, members in list order (the first registration wins).
    pub fn of(teams: &[Team]) -> TeamMembers {
        let mut ix = TeamMembers::default();
        for (rank, t) in teams.iter().enumerate() {
            for p in &t.players {
                ix.add(p, rank as u32);
            }
        }
        ix
    }

    pub fn is_empty(&self) -> bool {
        self.by_uuid.is_empty() && self.by_name.is_empty()
    }

    /// Rank of `member`'s team.
    pub fn rank(&self, member: &str) -> Option<u32> {
        match canonical_uuid(member) {
            Some(u) => self.by_uuid.get(&u).copied(),
            None => self.by_name.get(member).copied(),
        }
    }

    /// Rank of the team of the member named by `uuid`'s canonical text.
    pub fn rank_by_uuid(&self, uuid: u128) -> Option<u32> {
        self.by_uuid.get(&uuid).copied()
    }

    /// Rank of the team of a member whose name is not a canonical UUID text (`None` for one that
    /// is: it is found by [`TeamMembers::rank_by_uuid`]).
    pub fn rank_by_plain_name(&self, name: &str) -> Option<u32> {
        self.by_name.get(name).copied()
    }

    /// `member` registered in the team of rank `rank`; an earlier team it is still in keeps it.
    pub fn add(&mut self, member: &str, rank: u32) {
        // `NEW` marks an entry this call creates (no team has that many ranks).
        const NEW: u32 = u32::MAX;
        let slot = match canonical_uuid(member) {
            Some(u) => self.by_uuid.entry(u).or_insert(NEW),
            None => self.by_name.entry_ref(member).or_insert(NEW),
        };
        if *slot != NEW {
            self.shared.insert(member.to_owned());
        }
        *slot = (*slot).min(rank);
    }

    /// First team of `teams` still listing `member`, who just left one: `None` without a search
    /// for a member registered once. Down to its last registration, it is no longer shared.
    fn next_team(&mut self, member: &str, teams: &[Team]) -> Option<usize> {
        if !self.shared.contains(member) {
            return None;
        }
        let mut left =
            teams.iter().enumerate().flat_map(|(rank, t)| t.players.iter().filter(|p| *p == member).map(move |_| rank));
        let next = left.next();
        if left.next().is_none() {
            self.shared.remove(member);
        }
        next
    }

    /// `member` left its team (all its registrations in it are gone from `teams`): forgotten,
    /// unless it is still registered in another team.
    pub fn remove(&mut self, member: &str, teams: &[Team]) {
        match (canonical_uuid(member), self.next_team(member, teams)) {
            (Some(u), Some(r)) => {
                self.by_uuid.insert(u, r as u32);
            }
            (Some(u), None) => {
                self.by_uuid.remove(&u);
            }
            (None, Some(r)) => {
                if let Some(slot) = self.by_name.get_mut(member) {
                    *slot = r as u32;
                }
            }
            (None, None) => {
                self.by_name.remove(member);
            }
        }
    }

    /// The index matches a scan of `teams` for every member.
    #[cfg(test)]
    pub fn check_consistent(&self, teams: &[Team]) {
        let rebuilt = TeamMembers::of(teams);
        assert_eq!(self.by_uuid, rebuilt.by_uuid, "UUID members differ from the teams");
        assert_eq!(self.by_name, rebuilt.by_name, "named members differ from the teams");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn team(name: &str, players: &[&str]) -> Team {
        let text = |s: &str| rc_proto::nbt::Nbt::String(s.into());
        Team {
            name: name.into(),
            display: text(name),
            color: None,
            friendly_fire: true,
            see_invisibles: true,
            prefix: text(""),
            suffix: text(""),
            nametag: "always".into(),
            death: "always".into(),
            collision: "always".into(),
            players: players.iter().map(|p| (*p).to_owned()).collect(),
        }
    }

    /// `member` leaves the team it belongs to, as the board does it.
    fn leave(ix: &mut TeamMembers, teams: &mut [Team], member: &str) {
        let rank = ix.rank(member).expect("member of a team") as usize;
        teams[rank].players.retain(|p| p != member);
        ix.remove(member, teams);
        ix.check_consistent(teams);
    }

    /// A member of three teams goes back to the first one left at each departure; another member,
    /// registered once, is removed without a search of the teams, while the first is shared and
    /// after its last registration is gone.
    #[test]
    fn only_a_shared_member_is_searched_for_when_it_leaves() {
        const ID: &str = "00000000-0000-0001-0000-000000000002";
        for shared in ["X", ID] {
            let mut teams = [team("a", &["Y", shared]), team("b", &[shared, "Z"]), team("c", &["W", shared, shared])];
            let mut ix = TeamMembers::of(&teams);
            // The index is told that Y left although a team still lists it: a search would find
            // it there, the direct removal forgets it.
            let unsearched = |ix: &TeamMembers, teams: &[Team], member: &str| {
                let mut ix = ix.clone();
                ix.remove(member, teams);
                ix.rank(member).is_none()
            };
            assert!(unsearched(&ix, &teams, "Y"), "Y searched for while {shared} is shared");
            for rank in [1, 2] {
                leave(&mut ix, &mut teams, shared);
                assert_eq!(ix.rank(shared), Some(rank));
            }
            leave(&mut ix, &mut teams, shared);
            assert_eq!(ix.rank(shared), None);
            assert!(unsearched(&ix, &teams, "Z"), "Z searched for after {shared} left every team");
            // Registered once again, then twice: the search is back for it alone.
            for (rank, t) in teams.iter_mut().enumerate().skip(1) {
                t.players.push(shared.to_owned());
                ix.add(shared, rank as u32);
            }
            leave(&mut ix, &mut teams, shared);
            assert_eq!(ix.rank(shared), Some(2));
            assert!(unsearched(&ix, &teams, shared), "{shared} searched for with a single registration");
        }
    }
}
