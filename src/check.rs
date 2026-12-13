//! `tk check [--fix]`: broken references, duplicate ids or codes, cycles, and
//! done tickets whose blockers are unfinished.
//!
//! Works on the raw JSONL lines, because duplicates after a git merge cannot
//! be held in the cache. `--fix`:
//! - merges two lines that are the same ticket (same id and created_at, edited
//!   on two branches): newest fields win, notes and relations are unioned;
//! - renumbers the later-created of two different tickets with one id, and
//!   points references made after it was created at its new number;
//! - drops relations and parent links to tickets that do not exist.
//!
//! Duplicate codes, cycles and work done out of order need a person's choice
//! and are only reported.

use crate::model::{Graph, Note, Rel, Ticket, STATUSES};
use std::collections::{BTreeMap, HashMap, HashSet};

pub struct Report {
    pub problems: Vec<String>,
    pub fixed: Vec<String>,
    /// How many of the problems `tk check --fix` repairs.
    pub fixable: usize,
}

fn merge_same(mut copies: Vec<Ticket>) -> Ticket {
    copies.sort_by(|a, b| a.updated_at.cmp(&b.updated_at));
    let mut base = copies.last().cloned().expect("non-empty");
    let mut notes: Vec<Note> = Vec::new();
    let mut rels: Vec<Rel> = Vec::new();
    let mut tags: Vec<String> = Vec::new();
    for c in &copies {
        tags.extend(c.tags.iter().cloned());
        for n in &c.notes {
            if !notes.iter().any(|x| x.created_at == n.created_at && x.author == n.author && x.body == n.body) {
                notes.push(n.clone());
            }
        }
        // Keep same-target relations made at different times: after renumbering
        // they may point at different tickets. Exact repeats are dropped later.
        for r in &c.relations {
            if !rels.contains(r) {
                rels.push(r.clone());
            }
        }
    }
    notes.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
    for (i, n) in notes.iter_mut().enumerate() {
        n.id = i as i64 + 1;
    }
    base.notes = notes;
    base.relations = rels;
    tags.sort();
    tags.dedup();
    base.tags = tags;
    base
}

pub fn run(raw: Vec<Ticket>, fix: bool) -> (Report, Option<Vec<Ticket>>) {
    let mut rep = Report { problems: Vec::new(), fixed: Vec::new(), fixable: 0 };
    let mut changed = false;

    // Group lines by id, keeping file order.
    let mut groups: BTreeMap<i64, Vec<Ticket>> = BTreeMap::new();
    for t in raw {
        groups.entry(t.id).or_default().push(t);
    }
    let mut next_id = groups.keys().max().copied().unwrap_or(0) + 1;
    let mut tickets: Vec<Ticket> = Vec::new();
    // old id -> [(new id, created_at of the renumbered ticket)]
    let mut moved: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
    let mut first_born: HashMap<i64, String> = HashMap::new();

    for (id, lines) in groups {
        if lines.len() == 1 {
            tickets.extend(lines);
            continue;
        }
        // Same created_at = the same ticket edited on two branches.
        let mut by_birth: BTreeMap<String, Vec<Ticket>> = BTreeMap::new();
        for t in lines {
            by_birth.entry(t.created_at.clone()).or_default().push(t);
        }
        let distinct: Vec<Ticket> = by_birth
            .into_values()
            .map(|copies| {
                if copies.len() > 1 {
                    if fix {
                        rep.fixed.push(format!("Merged {} copies of #{id} \"{}\" (edited on two branches).", copies.len(), copies[0].title));
                    } else {
                        rep.problems.push(format!("#{id} \"{}\" appears {} times (edited on two branches).", copies[0].title, copies.len()));
                        rep.fixable += 1;
                    }
                    merge_same(copies)
                } else {
                    copies.into_iter().next().expect("non-empty")
                }
            })
            .collect();
        if !fix {
            if distinct.len() > 1 {
                let titles: Vec<String> = distinct.iter().map(|t| format!("\"{}\"", t.title)).collect();
                rep.problems.push(format!("Duplicate id #{id}: {}.", titles.join(" and ")));
                rep.fixable += 1;
            }
            tickets.extend(distinct);
            continue;
        }
        changed = true;
        // BTreeMap by created_at: the earliest keeps the id.
        let mut it = distinct.into_iter();
        let first = it.next().expect("non-empty");
        first_born.insert(id, first.created_at.clone());
        tickets.push(first);
        for mut t in it {
            let new = next_id;
            next_id += 1;
            rep.fixed.push(format!("Renumbered #{id} \"{}\" (created later) to #{new}.", t.title));
            moved.entry(id).or_default().push((new, t.created_at.clone()));
            t.id = new;
            tickets.push(t);
        }
    }

    // Point references at the renumbered ticket when they were made after it existed.
    if !moved.is_empty() {
        let pick = |old: i64, when: &str| -> i64 {
            let mut best = old;
            let mut best_born = first_born.get(&old).cloned().unwrap_or_default();
            for (new, born) in &moved[&old] {
                if born.as_str() <= when && *born >= best_born {
                    best = *new;
                    best_born = born.clone();
                }
            }
            best
        };
        let names: HashMap<i64, String> = tickets.iter().map(|t| (t.id, t.title.clone())).collect();
        for t in tickets.iter_mut() {
            let tid = t.id;
            for r in t.relations.iter_mut() {
                if moved.contains_key(&r.to) {
                    let when = r.created_at.clone().unwrap_or_else(|| t.created_at.clone());
                    let target = pick(r.to, &when);
                    if target != r.to {
                        rep.fixed.push(format!("  #{tid} {} now points at #{target} \"{}\". Check with tk show {target}.", r.kind, names.get(&target).cloned().unwrap_or_default()));
                        r.to = target;
                    }
                }
            }
            if let Some(p) = t.parent_id
                && moved.contains_key(&p) {
                    let target = pick(p, &t.created_at);
                    if target != p {
                        rep.fixed.push(format!("  #{tid} parent now #{target}. Check with tk show {target}."));
                        t.parent_id = Some(target);
                    }
                }
        }
    }

    // Drop repeated relations (same target and type), keeping the earliest.
    for t in tickets.iter_mut() {
        let mut kept: Vec<Rel> = Vec::new();
        for r in t.relations.drain(..) {
            match kept.iter_mut().find(|k| k.to == r.to && k.kind == r.kind) {
                Some(k) => {
                    if r.created_at < k.created_at {
                        k.created_at = r.created_at;
                    }
                }
                None => kept.push(r),
            }
        }
        t.relations = kept;
    }

    // Structural checks on the de-duplicated set.
    let ids: HashSet<i64> = tickets.iter().map(|t| t.id).collect();
    let mut codes: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for t in tickets.iter_mut() {
        if let Some(c) = &t.code {
            codes.entry(c.clone()).or_default().push(t.id);
        }
        if let Some(p) = &t.priority
            && crate::model::normalise_priority(Some(p.clone())).ok().flatten().as_deref() != Some(p.as_str())
        {
            rep.problems.push(format!("#{} has unknown priority \"{p}\". Run tk edit {} --priority normal.", t.id, t.id));
        }
        if !STATUSES.contains(&t.status.as_str()) {
            rep.problems.push(format!("#{} has unknown status \"{}\". Run tk edit or tk reopen {}.", t.id, t.status, t.id));
        }
        if let Some(p) = t.parent_id
            && (!ids.contains(&p) || p == t.id) {
                if fix {
                    rep.fixed.push(format!("Cleared #{}'s parent #{p}, which does not exist.", t.id));
                    t.parent_id = None;
                    changed = true;
                } else {
                    rep.problems.push(format!("#{} has parent #{p}, which does not exist.", t.id));
                    rep.fixable += 1;
                }
            }
        let tid = t.id;
        let before = t.relations.len();
        if fix {
            t.relations.retain(|r| {
                let ok = ids.contains(&r.to) && r.to != tid;
                if !ok {
                    rep.fixed.push(format!("Removed #{tid} {} #{}, which does not exist.", r.kind, r.to));
                }
                ok
            });
            changed |= t.relations.len() != before;
        } else {
            for r in &t.relations {
                if !ids.contains(&r.to) || r.to == tid {
                    rep.problems.push(format!("#{tid} {} #{}, which does not exist.", r.kind, r.to));
                    rep.fixable += 1;
                }
            }
        }
    }
    for (c, owners) in &codes {
        if owners.len() > 1 {
            let o: Vec<String> = owners.iter().map(|i| format!("#{i}")).collect();
            rep.problems.push(format!("Code {c} is used by {}. Run tk edit <id> --code <new> on one of them.", o.join(" and ")));
        }
    }

    // Cycles (only meaningful once ids are unique).
    let mut uniq: BTreeMap<i64, Ticket> = BTreeMap::new();
    for t in &tickets {
        uniq.entry(t.id).or_insert_with(|| t.clone());
    }
    let g = Graph::new(uniq, "#");
    let mut reported: HashSet<Vec<i64>> = HashSet::new();
    for t in g.t.values() {
        for nx in g.blocked_by_this(t.id) {
            if let Some(path) = g.blocks_path(*nx, t.id) {
                let mut key = path.clone();
                key.sort();
                if reported.insert(key) {
                    let mut names: Vec<String> = vec![g.name(t.id)];
                    names.extend(path.iter().map(|i| g.name(*i)));
                    rep.problems.push(format!("Blocking cycle: {}. Run tk unblock on one link.", names.join(" → ")));
                }
            }
        }
        let mut seen = HashSet::from([t.id]);
        let mut cur = t.parent_id;
        while let Some(p) = cur {
            if !seen.insert(p) {
                if p == t.id {
                    rep.problems.push(format!("Parent cycle through {}. Run tk edit {} --parent \"\".", g.name(t.id), t.id));
                }
                break;
            }
            cur = g.t.get(&p).and_then(|x| x.parent_id);
        }
    }

    // Waiting that never ends through parents: a sub-ticket waits for its parent's blockers,
    // and a parent for its sub-tickets. Plain blocking cycles were reported above.
    for t in g.t.values() {
        if let Some(path) = g.wait_cycle(t.id) {
            let mut key = path.clone();
            key.sort();
            key.dedup();
            if reported.insert(key) {
                rep.problems.push(format!(
                    "Tickets wait on each other forever: {}. Run tk unblock, or tk edit --parent, on one link.",
                    g.describe_wait(&path)
                ));
            }
        }
    }

    // Finished work whose blockers or sub-tickets are not: built in the wrong order, or reopened.
    for t in g.t.values().filter(|t| t.status == "done") {
        for ch in g.children_of(t.id).iter().filter(|c| crate::model::unfinished(&g.get(**c).status)) {
            let (n, cn) = (g.name(t.id), g.name(*ch));
            rep.problems.push(format!("{n} is done, but its sub-ticket {cn} is open. Run tk reopen {n}, or finish or cancel {cn}."));
        }
        for b in g.active_blockers(t.id) {
            let (n, bn) = (g.name(t.id), g.name(b));
            rep.problems.push(format!(
                "{n} is done, but its blocker {bn} is {}. Run tk reopen {n}, or tk done {bn} if it is finished.",
                g.get(b).status
            ));
        }
    }

    (rep, if fix && changed { Some(tickets) } else { None })
}
