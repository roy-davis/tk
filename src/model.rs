//! Ticket data model, derived states (blocked / ready) and small helpers.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

/// A user-facing failure. The message names the next command to run.
#[derive(Debug)]
pub struct Fail(pub String);

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<rusqlite::Error> for Fail {
    fn from(e: rusqlite::Error) -> Self {
        Fail(format!("Database error: {e}. Run tk rebuild to recreate the cache from tickets.jsonl."))
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        Fail(format!("File error: {e}"))
    }
}

impl From<serde_json::Error> for Fail {
    fn from(e: serde_json::Error) -> Self {
        Fail(format!("JSON error: {e}"))
    }
}

pub type Result<T> = std::result::Result<T, Fail>;

#[macro_export]
macro_rules! fail {
    ($($arg:tt)*) => { $crate::model::Fail(format!($($arg)*)) };
}

pub const STATUSES: [&str; 5] = ["open", "doing", "review", "done", "cancelled"];

// Fields are declared in alphabetical order so serialised JSON has sorted keys.

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Note {
    pub author: String,
    pub body: String,
    pub created_at: String,
    pub id: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Rel {
    #[serde(default)]
    pub created_at: Option<String>,
    pub to: i64,
    #[serde(rename = "type")]
    pub kind: String,
}

fn default_status() -> String {
    "open".into()
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Ticket {
    /// A person's name. None means the ticket is for the agent (Claude). Left out of the
    /// JSON when None, so tickets.jsonl lines from before assignees stay unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    #[serde(default)]
    pub body: String,
    /// The branch the ticket is being (or was) built on, recorded by tk start in a linked
    /// worktree. Left out of the JSON when None, so older lines stay unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default)]
    pub closed_at: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub created_at: String,
    pub id: i64,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub milestone: Option<String>,
    #[serde(default)]
    pub notes: Vec<Note>,
    #[serde(default)]
    pub parent_id: Option<i64>,
    /// urgent, high or low. None means normal; left out of the JSON when None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub relations: Vec<Rel>,
    #[serde(default = "default_status")]
    pub status: String,
    /// Lowercase labels such as a domain. Left out of the JSON when empty, so lines from
    /// before tags stay unchanged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    pub title: String,
    #[serde(default)]
    pub updated_at: String,
}

/// The assignee to store: "claude" (any case) or blank means the agent, stored as None.
pub fn normalise_assignee(a: Option<String>) -> Option<String> {
    a.map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("claude"))
}

/// Whether `want` (a name, "claude", or "all") selects a ticket with this assignee.
pub fn assignee_matches(assignee: &Option<String>, want: &str) -> bool {
    match assignee {
        _ if want.eq_ignore_ascii_case("all") => true,
        None => want.eq_ignore_ascii_case("claude"),
        Some(a) => a.eq_ignore_ascii_case(want.trim()),
    }
}

/// Tags to store: each entry may hold several, comma-separated. Trimmed, lowercased, blanks
/// dropped, sorted and de-duplicated. A tag with whitespace, or starting with #, is refused.
pub fn normalise_tags(raw: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for piece in raw.iter().flat_map(|r| r.split(',')) {
        let t = piece.trim();
        if t.is_empty() {
            continue;
        }
        if t.contains(char::is_whitespace) || t.starts_with('#') {
            return Err(crate::fail!("Tag \"{t}\" must not contain spaces or commas, or start with #. Try a tag such as auth."));
        }
        out.push(t.to_lowercase());
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// The priority to store: "normal" or blank is stored as None. An unknown word is refused.
pub fn normalise_priority(p: Option<String>) -> Result<Option<String>> {
    let Some(p) = p else { return Ok(None) };
    let p = p.trim().to_lowercase();
    match p.as_str() {
        "" | "normal" => Ok(None),
        "urgent" | "high" | "low" => Ok(Some(p)),
        _ => Err(Fail(format!("Unknown priority \"{p}\". Use urgent, high, normal or low."))),
    }
}

/// 0 for urgent through 3 for low; anything unknown counts as normal.
pub fn priority_rank(p: &Option<String>) -> u8 {
    match p.as_deref() {
        Some("urgent") => 0,
        Some("high") => 1,
        Some("low") => 3,
        _ => 2,
    }
}

/// Why a ticket comes where it does in tk next order.
#[derive(Clone, Debug)]
pub struct Rank {
    pub priority: u8,
    /// It follows on from the agent's most recently finished ticket.
    pub follows: Option<i64>,
    /// Position of its milestone in plan order (the milestone's first ticket id); None without one.
    pub milestone: Option<i64>,
    /// Unfinished tickets that wait on it, directly or further down the chain.
    pub unblocks: usize,
}

pub fn unfinished(status: &str) -> bool {
    status == "open" || status == "doing" || status == "review"
}

/// All tickets plus the indexes needed to answer "blocked" and "ready".
pub struct Graph {
    pub t: BTreeMap<i64, Ticket>,
    pub prefix: String,
    blockers: HashMap<i64, Vec<i64>>,
    blocks: HashMap<i64, Vec<i64>>,
    children: HashMap<i64, Vec<i64>>,
    related: HashMap<i64, Vec<i64>>,
}

impl Graph {
    pub fn new(t: BTreeMap<i64, Ticket>, prefix: &str) -> Graph {
        let mut g = Graph {
            t,
            prefix: prefix.to_string(),
            blockers: HashMap::new(),
            blocks: HashMap::new(),
            children: HashMap::new(),
            related: HashMap::new(),
        };
        for (id, tk) in &g.t {
            if let Some(p) = tk.parent_id {
                g.children.entry(p).or_default().push(*id);
            }
            for r in &tk.relations {
                if r.kind == "blocks" {
                    g.blocks.entry(*id).or_default().push(r.to);
                    g.blockers.entry(r.to).or_default().push(*id);
                } else {
                    g.related.entry(*id).or_default().push(r.to);
                    g.related.entry(r.to).or_default().push(*id);
                }
            }
        }
        for v in g.blockers.values_mut().chain(g.blocks.values_mut()).chain(g.children.values_mut()) {
            v.sort();
            v.dedup();
        }
        for v in g.related.values_mut() {
            v.sort();
            v.dedup();
        }
        g
    }

    pub fn get(&self, id: i64) -> &Ticket {
        &self.t[&id]
    }

    pub fn blockers_of(&self, id: i64) -> &[i64] {
        self.blockers.get(&id).map(|v| v.as_slice()).unwrap_or(&[])
    }

    pub fn blocked_by_this(&self, id: i64) -> &[i64] {
        self.blocks.get(&id).map(|v| v.as_slice()).unwrap_or(&[])
    }

    pub fn children_of(&self, id: i64) -> &[i64] {
        self.children.get(&id).map(|v| v.as_slice()).unwrap_or(&[])
    }

    pub fn related_to(&self, id: i64) -> &[i64] {
        self.related.get(&id).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// Unfinished blockers of this ticket and of its ancestors: a sub-ticket
    /// of a blocked parent is blocked too.
    pub fn active_blockers(&self, id: i64) -> Vec<i64> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = Some(id);
        while let Some(c) = cur {
            if !seen.insert(c) {
                break;
            }
            for b in self.blockers_of(c) {
                if self.t.get(b).is_some_and(|bt| unfinished(&bt.status)) && !out.contains(b) {
                    out.push(*b);
                }
            }
            cur = self.t.get(&c).and_then(|t| t.parent_id);
        }
        out
    }

    pub fn open_children(&self, id: i64) -> usize {
        self.children_of(id).iter().filter(|c| self.t.get(c).is_some_and(|t| unfinished(&t.status))).count()
    }

    pub fn is_blocked(&self, id: i64) -> bool {
        unfinished(&self.get(id).status) && !self.active_blockers(id).is_empty()
    }

    pub fn is_ready(&self, id: i64) -> bool {
        self.get(id).status == "open" && self.active_blockers(id).is_empty() && self.open_children(id) == 0
    }

    pub fn ready(&self) -> Vec<i64> {
        self.t.keys().copied().filter(|id| self.is_ready(*id)).collect()
    }

    /// Ready tickets for the agent: those not assigned to a person.
    pub fn ready_for_agent(&self) -> Vec<i64> {
        self.ready().into_iter().filter(|id| self.get(*id).assignee.is_none()).collect()
    }

    /// The agent's most recently finished ticket, which "follows on" is judged against.
    pub fn last_done_by_agent(&self) -> Option<i64> {
        self.t
            .values()
            .filter(|t| t.status == "done" && t.assignee.is_none())
            .filter_map(|t| t.closed_at.as_ref().map(|c| (c, t.id)))
            .max()
            .map(|(_, id)| id)
    }

    /// Unfinished tickets that wait on this one through blocks links, at any depth.
    pub fn unblocks(&self, id: i64) -> usize {
        let mut seen = HashSet::new();
        let mut queue: VecDeque<i64> = self.blocked_by_this(id).iter().copied().collect();
        while let Some(x) = queue.pop_front() {
            if !seen.insert(x) {
                continue;
            }
            queue.extend(self.blocked_by_this(x).iter().copied());
            queue.extend(self.children_of(x).iter().copied());
        }
        seen.iter().filter(|x| **x != id && self.t.get(x).is_some_and(|t| unfinished(&t.status))).count()
    }

    pub fn rank(&self, id: i64, last: Option<i64>) -> Rank {
        let t = self.get(id);
        let follows = last.filter(|l| {
            let lt = self.get(*l);
            self.blockers_of(id).contains(l) || (t.parent_id.is_some() && t.parent_id == lt.parent_id)
        });
        let milestone = t.milestone.as_ref().map(|m| {
            self.t.values().filter(|o| o.milestone.as_ref() == Some(m)).map(|o| o.id).min().unwrap_or(id)
        });
        Rank { priority: priority_rank(&t.priority), follows, milestone, unblocks: self.unblocks(id) }
    }

    /// Sort ids into tk next order: priority, then work that follows on from the agent's
    /// last finished ticket, then milestone order, then whatever unblocks the most, then id.
    pub fn next_order(&self, ids: &mut [i64]) {
        let last = self.last_done_by_agent();
        let ranks: HashMap<i64, Rank> = ids.iter().map(|i| (*i, self.rank(*i, last))).collect();
        ids.sort_by_key(|i| {
            let r = ranks.get(i).unwrap();
            (r.priority, r.follows.is_none(), r.milestone.unwrap_or(i64::MAX), std::cmp::Reverse(r.unblocks), *i)
        });
    }

    /// For ids already in next order: the first ticket and every other one that nothing
    /// separates from it (same priority, same follow-on, same milestone or none, same
    /// unblock count). More than one means the choice is the user's.
    pub fn tied_with_first(&self, ordered: &[i64]) -> Vec<i64> {
        let Some(first) = ordered.first() else { return Vec::new() };
        let last = self.last_done_by_agent();
        let a = self.rank(*first, last);
        let mut out = vec![*first];
        for id in &ordered[1..] {
            let b = self.rank(*id, last);
            let same_ms = a.milestone.is_none() || b.milestone.is_none() || a.milestone == b.milestone;
            if b.priority == a.priority && b.follows.is_some() == a.follows.is_some() && same_ms && b.unblocks == a.unblocks {
                out.push(*id);
            }
        }
        out
    }

    /// Plain reasons for a ticket's place, such as "high priority" or "unblocks 3".
    pub fn reasons(&self, id: i64) -> Vec<String> {
        let r = self.rank(id, self.last_done_by_agent());
        let mut out = Vec::new();
        if let Some(p) = &self.get(id).priority {
            out.push(format!("{p} priority"));
        }
        if let Some(l) = r.follows {
            out.push(format!("follows on from {}", self.name(l)));
        }
        if let Some(m) = &self.get(id).milestone {
            out.push(format!("milestone {m}"));
        }
        if r.unblocks > 0 {
            out.push(format!("unblocks {}", r.unblocks));
        }
        out
    }

    /// Unfinished tickets assigned to people, for "waiting on people" lines.
    pub fn for_people(&self) -> Vec<i64> {
        self.t.values().filter(|t| t.assignee.is_some() && unfinished(&t.status)).map(|t| t.id).collect()
    }

    /// How a ticket is named in messages: its code if it has one, else `#12`.
    pub fn name(&self, id: i64) -> String {
        match self.t.get(&id).and_then(|t| t.code.clone()) {
            Some(c) => c,
            None => self.num(id),
        }
    }

    pub fn num(&self, id: i64) -> String {
        format!("{}{}", self.prefix, id)
    }

    /// Shortest path along `blocks` edges from `from` to `to`.
    /// The ticket and all its sub-tickets, at any depth.
    pub fn subtree(&self, id: i64) -> Vec<i64> {
        let mut out = Vec::new();
        let mut stack = vec![id];
        while let Some(x) = stack.pop() {
            if out.contains(&x) {
                continue;
            }
            out.push(x);
            stack.extend(self.children_of(x).iter().copied());
        }
        out.sort();
        out
    }

    /// What a ticket waits for, whatever their status: its blockers, its ancestors'
    /// blockers (a sub-ticket of a blocked parent is blocked), and its sub-tickets.
    fn waits_for(&self, id: i64) -> Vec<i64> {
        let mut out: Vec<i64> = self.children_of(id).to_vec();
        let mut seen = HashSet::new();
        let mut cur = Some(id);
        while let Some(c) = cur {
            if !seen.insert(c) {
                break;
            }
            out.extend(self.blockers_of(c).iter().copied());
            cur = self.t.get(&c).and_then(|t| t.parent_id);
        }
        out
    }

    /// A chain of waiting that leads from the ticket back to itself, such as [C, X, C]:
    /// tickets on it can never all become ready.
    pub fn wait_cycle(&self, id: i64) -> Option<Vec<i64>> {
        let mut prev: HashMap<i64, i64> = HashMap::new();
        let mut q = VecDeque::from([id]);
        let mut seen = HashSet::new();
        while let Some(n) = q.pop_front() {
            for nx in self.waits_for(n) {
                if nx == id {
                    let mut path = vec![id, n];
                    let mut c = n;
                    while let Some(p) = prev.get(&c) {
                        path.push(*p);
                        c = *p;
                    }
                    path.reverse();
                    return Some(path);
                }
                if self.t.contains_key(&nx) && seen.insert(nx) {
                    prev.insert(nx, n);
                    q.push_back(nx);
                }
            }
        }
        None
    }

    /// A wait_cycle path in words, one link at a time: "D waits for X, which blocks its parent Q;
    /// X waits for D, which blocks it."
    pub fn describe_wait(&self, path: &[i64]) -> String {
        let links: Vec<String> = path
            .windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                let (an, bn) = (self.name(a), self.name(b));
                if self.blockers_of(a).contains(&b) {
                    return format!("{an} waits for {bn}, which blocks it");
                }
                if self.children_of(a).contains(&b) {
                    return format!("{an} waits for its sub-ticket {bn}");
                }
                let mut cur = self.t.get(&a).and_then(|t| t.parent_id);
                let mut first = true;
                while let Some(p) = cur {
                    if self.blockers_of(p).contains(&b) {
                        let whose = if first { "its parent" } else { "its ancestor" };
                        return format!("{an} waits for {bn}, which blocks {whose} {}", self.name(p));
                    }
                    first = false;
                    cur = self.t.get(&p).and_then(|t| t.parent_id);
                }
                format!("{an} waits for {bn}")
            })
            .collect();
        links.join("; ")
    }

    pub fn blocks_path(&self, from: i64, to: i64) -> Option<Vec<i64>> {
        let mut prev: HashMap<i64, i64> = HashMap::new();
        let mut q = VecDeque::from([from]);
        let mut seen = HashSet::from([from]);
        while let Some(n) = q.pop_front() {
            if n == to {
                let mut path = vec![to];
                let mut c = to;
                while let Some(p) = prev.get(&c) {
                    path.push(*p);
                    c = *p;
                }
                path.reverse();
                return Some(path);
            }
            for nx in self.blocked_by_this(n) {
                if seen.insert(*nx) {
                    prev.insert(*nx, n);
                    q.push_back(*nx);
                }
            }
        }
        None
    }

    /// Resolve `12`, `#12`, `<prefix>12` or a code such as `B1`.
    pub fn resolve(&self, s: &str) -> Result<i64> {
        let s = s.trim();
        let digits = s
            .strip_prefix(self.prefix.as_str())
            .filter(|_| !self.prefix.is_empty())
            .or_else(|| s.strip_prefix('#'))
            .unwrap_or(s);
        if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
            let id: i64 = digits.parse().map_err(|_| fail!("{s} is not a ticket number."))?;
            if self.t.contains_key(&id) {
                return Ok(id);
            }
            return Err(fail!("No ticket {}. Run tk list --all to see ids.", self.num(id)));
        }
        let exact: Vec<i64> = self.t.values().filter(|t| t.code.as_deref() == Some(s)).map(|t| t.id).collect();
        let hits = if exact.is_empty() {
            self.t
                .values()
                .filter(|t| t.code.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(s)))
                .map(|t| t.id)
                .collect()
        } else {
            exact
        };
        match hits.len() {
            1 => Ok(hits[0]),
            0 => Err(fail!("No ticket {s}. Run tk list --all to see codes.")),
            _ => Err(fail!(
                "Code {s} is used by {}. Use the number, or run tk check.",
                hits.iter().map(|i| self.num(*i)).collect::<Vec<_>>().join(" and ")
            )),
        }
    }
}

/// UTC time as ISO 8601 with milliseconds, e.g. `2026-12-10T14:29:03.123Z`.
pub fn now() -> String {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs() as i64;
    let (y, m, day) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        d.subsec_millis()
    )
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

/// `2026-12-10T14:29:03.123Z` → `2026-12-10 14:29`.
pub fn short_time(ts: &str) -> String {
    if ts.len() >= 16 {
        format!("{} {}", &ts[..10], &ts[11..16])
    } else {
        ts.to_string()
    }
}
