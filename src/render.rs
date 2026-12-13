//! Text and JSON output. Lists are one line per ticket; full detail only in
//! `show` and `next`. No colour when stdout is not a terminal.

use crate::model::{short_time, unfinished, Graph};
use serde_json::{json, Value};
use std::io::IsTerminal;

pub fn color_on() -> bool {
    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

fn paint(s: &str, code: &str) -> String {
    if code.is_empty() || !color_on() {
        s.to_string()
    } else {
        format!("\x1b[{code}m{s}\x1b[0m")
    }
}

fn status_color(status: &str) -> &'static str {
    match status {
        "doing" => "33",
        "review" => "36",
        "done" => "32",
        "cancelled" => "2",
        _ => "",
    }
}

/// Suffix such as `[blocked by A1, #7]` for unfinished tickets with live blockers.
fn suffix(g: &Graph, id: i64) -> String {
    let t = g.get(id);
    let mut out = Vec::new();
    if let Some(p) = &t.priority
        && unfinished(&t.status)
    {
        let code = match p.as_str() {
            "urgent" => "31;1",
            "high" => "33",
            _ => "2",
        };
        out.push(paint(&format!("[{p}]"), code));
    }
    if let Some(a) = &t.assignee {
        out.push(paint(&format!("[for {a}]"), "36"));
    }
    let b = if unfinished(&t.status) { g.active_blockers(id) } else { Vec::new() };
    if !b.is_empty() {
        let names: Vec<String> = b.iter().map(|x| g.name(*x)).collect();
        out.push(paint(&format!("[blocked by {}]", names.join(", ")), "31"));
    }
    out.join("  ")
}

/// One-line rows: `#12  B1  doing  Daily feed log  [for Sam]  [blocked by A1]`.
/// The code column is left out when no ticket in the list has a code.
pub fn lines(g: &Graph, ids: &[i64], indent: &[usize]) -> Vec<String> {
    let has_code = ids.iter().any(|i| g.get(*i).code.is_some());
    let wn = ids.iter().map(|i| g.num(*i).len()).max().unwrap_or(0);
    let wc = ids.iter().map(|i| g.get(*i).code.as_deref().unwrap_or("").chars().count()).max().unwrap_or(0);
    let ws = ids.iter().map(|i| g.get(*i).status.len()).max().unwrap_or(0);
    ids.iter()
        .enumerate()
        .map(|(k, id)| {
            let t = g.get(*id);
            let mut cols = vec![format!("{:wn$}", g.num(*id))];
            if has_code {
                cols.push(format!("{:wc$}", t.code.as_deref().unwrap_or("")));
            }
            cols.push(paint(&format!("{:ws$}", t.status), status_color(&t.status)));
            cols.push(t.title.clone());
            let s = suffix(g, *id);
            if !s.is_empty() {
                cols.push(s);
            }
            let pad = " ".repeat(indent.get(k).copied().unwrap_or(0) * 2);
            format!("{pad}{}", cols.join("  "))
        })
        .collect()
}

pub fn line(g: &Graph, id: i64) -> String {
    lines(g, &[id], &[]).remove(0)
}

/// Print up to `limit` rows (0 = no cap) then a line naming how to narrow.
pub fn print_capped(g: &Graph, ids: &[i64], limit: usize, narrow: &str) {
    let shown = if limit == 0 { ids.len() } else { ids.len().min(limit) };
    for l in lines(g, &ids[..shown], &[]) {
        println!("{l}");
    }
    if shown < ids.len() {
        println!("… {} more. {narrow}", ids.len() - shown);
    }
}

pub fn ticket_json(g: &Graph, id: i64, with_notes: bool) -> Value {
    let t = g.get(id);
    let mut v = serde_json::to_value(t).unwrap_or(Value::Null);
    if let Value::Object(m) = &mut v {
        if !with_notes {
            m.remove("notes");
        }
        m.insert("blocked_by".into(), json!(g.active_blockers(id)));
        m.insert("ready".into(), json!(g.is_ready(id)));
        m.insert("children".into(), json!(g.children_of(id)));
        m.insert("assignee".into(), json!(t.assignee));
        m.insert("priority".into(), json!(t.priority.as_deref().unwrap_or("normal")));
        m.insert("tags".into(), json!(t.tags));
        m.insert("branch".into(), json!(t.branch));
    }
    v
}

pub fn list_json(g: &Graph, ids: &[i64]) -> String {
    let arr: Vec<Value> = ids.iter().map(|i| ticket_json(g, *i, false)).collect();
    serde_json::to_string_pretty(&arr).unwrap_or_default()
}

fn field(label: &str, v: &Option<String>) -> Option<String> {
    v.as_ref().map(|x| format!("{label}: {x}"))
}

/// Full ticket: header, body, blockers with status, sub-tickets, related, notes.
pub fn show(g: &Graph, id: i64, all_notes: bool) -> String {
    let t = g.get(id);
    let mut out = Vec::new();
    let head = match &t.code {
        Some(c) => format!("{}  {}  {}", g.num(id), c, t.title),
        None => format!("{}  {}", g.num(id), t.title),
    };
    out.push(head);
    let state = if g.is_ready(id) {
        format!("{} (ready)", t.status)
    } else if g.is_blocked(id) {
        format!("{} (blocked)", t.status)
    } else if t.status == "open" && g.open_children(id) > 0 {
        format!("{} ({} open sub-tickets)", t.status, g.open_children(id))
    } else {
        t.status.clone()
    };
    let mut meta = vec![format!("status: {state}")];
    let tags = (!t.tags.is_empty()).then(|| t.tags.join(", "));
    meta.extend([field("priority", &t.priority), field("for", &t.assignee), field("kind", &t.kind), field("tags", &tags), field("branch", &t.branch), field("project", &t.project), field("milestone", &t.milestone)].into_iter().flatten());
    out.push(meta.join("  "));
    if let Some(p) = t.parent_id {
        if g.t.contains_key(&p) {
            out.push(format!("parent: {}", line(g, p)));
        } else {
            out.push(format!("parent: {} (missing; run tk check)", g.num(p)));
        }
    }
    let mut times = format!("created {}  updated {}", short_time(&t.created_at), short_time(&t.updated_at));
    if let Some(c) = &t.closed_at {
        times.push_str(&format!("  closed {}", short_time(c)));
    }
    out.push(times);
    out.push(String::new());
    out.push(if t.body.trim().is_empty() { "(no body)".into() } else { t.body.trim_end().to_string() });

    let section = |out: &mut Vec<String>, title: &str, ids: Vec<i64>| {
        let ids: Vec<i64> = ids.into_iter().filter(|i| g.t.contains_key(i)).collect();
        if ids.is_empty() {
            return;
        }
        out.push(String::new());
        out.push(format!("{title}:"));
        for l in lines(g, &ids, &vec![1; ids.len()]) {
            out.push(l);
        }
    };
    section(&mut out, "Blocked by", g.blockers_of(id).to_vec());
    let inherited: Vec<i64> = g.active_blockers(id).into_iter().filter(|b| !g.blockers_of(id).contains(b)).collect();
    section(&mut out, "Blocked through parent by", inherited);
    section(&mut out, "Blocks", g.blocked_by_this(id).to_vec());
    section(&mut out, "Sub-tickets", g.children_of(id).to_vec());
    section(&mut out, "Related", g.related_to(id).to_vec());

    if !t.notes.is_empty() {
        out.push(String::new());
        let skip = if all_notes { 0 } else { t.notes.len().saturating_sub(5) };
        if skip > 0 {
            out.push(format!(
                "Notes ({} earlier not shown; tk show {} --notes all):",
                skip,
                g.name(id)
            ));
        } else {
            out.push("Notes:".into());
        }
        for n in &t.notes[skip..] {
            out.push(format!("— {} {} (note {})", n.author, short_time(&n.created_at), n.id));
            out.push(n.body.trim_end().to_string());
        }
    }
    out.join("\n")
}

/// Indented parent / sub-ticket hierarchy.
pub fn tree(g: &Graph, roots: &[i64], all: bool) -> Vec<String> {
    let mut ids = Vec::new();
    let mut depth = Vec::new();
    fn walk(g: &Graph, id: i64, d: usize, ids: &mut Vec<i64>, depth: &mut Vec<usize>, seen: &mut Vec<i64>) {
        if seen.contains(&id) {
            return;
        }
        seen.push(id);
        ids.push(id);
        depth.push(d);
        for c in g.children_of(id) {
            if g.t.contains_key(c) {
                walk(g, *c, d + 1, ids, depth, seen);
            }
        }
    }
    let mut seen = Vec::new();
    for r in roots {
        if all || unfinished(&g.get(*r).status) || roots.len() == 1 {
            walk(g, *r, 0, &mut ids, &mut depth, &mut seen);
        }
    }
    lines(g, &ids, &depth)
}
