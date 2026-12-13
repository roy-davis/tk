//! tk — a local SQLite ticket tracker for coding agents.

mod check;
mod model;
mod render;
mod store;
mod git;
mod views;
mod web;

use clap::{Parser, Subcommand};
use model::{now, unfinished, Graph, Note, Rel, Result, Ticket, STATUSES};
use rusqlite::{params, Connection};
use std::io::Read;
use std::path::{Path, PathBuf};
use store::Store;

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const TEMPLATE: &str = "Job: what this delivers. Actor: who it is for. Surfaces: screens, units or files it touches.
Must already exist: tickets or codes this depends on (also recorded with tk block).
Out of scope: what a neighbouring ticket owns.
Done when: a checkable outcome, including the tests and walkthrough required.
Context budget: the files and document sections to read, never whole documents.
UI requirements: screens and states, or \"No screens\".
Source: the plan, ADR or decision this ticket comes from.
";

const CLAUDE_SNIPPET: &str = "## Tickets
Work is tracked with tk. Use the tk skill before picking, creating or closing tickets.
";

const SETTINGS_SNIPPET: &str = r#"{
  "permissions": { "allow": ["Bash(tk:*)"] },
  "env": { "TK_AUTHOR": "agent" },
  "hooks": {
    "SessionStart": [
      { "hooks": [{ "type": "command", "command": "tk context" }] }
    ]
  }
}
"#;

const PLANNING_TEMPLATE: &str = include_str!("../templates/planning.md");

const PLANNER_AGENT: &str = include_str!("../agents/tk-planner.md");

const SKILL_FILES: [(&str, &str); 5] = [
    ("SKILL.md", include_str!("../skill/SKILL.md")),
    ("planning.md", include_str!("../skill/planning.md")),
    ("briefs.md", include_str!("../skill/briefs.md")),
    ("reports.md", include_str!("../skill/reports.md")),
    ("recovery.md", include_str!("../skill/recovery.md")),
];

const AFTER_HELP: &str = "Working loop:
  tk next                      first ready ticket, in full
  tk start B1                  mark it doing
  tk note B1 \"finding\"         record findings and decisions
  tk done B1 --note -          close it with a completion report from stdin

Ids: 12, #12 or a code such as B1. Listing commands take --json.
Errors go to stderr with exit code 1 and name the next command to run.";

#[derive(Parser)]
#[command(name = "tk", version, about = "Local ticket tracker for coding agents", after_help = AFTER_HELP, arg_required_else_help = true)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(clap::Args)]
struct Filters {
    /// Only this project
    #[arg(long)]
    project: Option<String>,
    /// Only this milestone
    #[arg(long)]
    milestone: Option<String>,
    /// Only this kind
    #[arg(long)]
    kind: Option<String>,
    /// Only tickets with this tag
    #[arg(long)]
    tag: Option<String>,
    /// Only tickets for this person; "claude" for the agent's, "all" for everyone's.
    /// tk ready and tk next show only the agent's unless this is given.
    #[arg(long)]
    assignee: Option<String>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Session start: tickets in progress, the first five ready, project conventions
    Context {
        /// Do not stop at 40 lines
        #[arg(long)]
        full: bool,
        #[arg(long)]
        json: bool,
    },
    /// Ready tickets: open, unblocked, no open sub-tickets
    Ready {
        #[command(flatten)]
        f: Filters,
        /// Rows to show; 0 for all
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// The first ready ticket, in full
    Next {
        /// Whose ticket: a person's name, or "all". Default: the agent's
        #[arg(long)]
        assignee: Option<String>,
        /// Only tickets with this tag
        #[arg(long)]
        tag: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Unfinished tickets: open, doing and in-review tickets (--all adds done and cancelled)
    List {
        /// open, doing, review, done, cancelled, blocked or ready
        #[arg(long)]
        status: Option<String>,
        #[command(flatten)]
        f: Filters,
        #[arg(long)]
        all: bool,
        /// Rows to show; 0 for all
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// One ticket: fields, body, blockers, sub-tickets, related, notes
    Show {
        id: String,
        /// "all" to print every note (default: the latest five)
        #[arg(long)]
        notes: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Parent and sub-ticket hierarchy
    Tree {
        id: Option<String>,
        /// Include done and cancelled top-level tickets
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Tickets whose title, code, body or notes contain the text
    Search {
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Create a ticket
    Add {
        title: String,
        #[arg(long)]
        code: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        milestone: Option<String>,
        #[arg(long)]
        parent: Option<String>,
        /// A person to do it; leave out for the agent (Claude)
        #[arg(long)]
        assignee: Option<String>,
        /// urgent, high, normal (the default) or low
        #[arg(long)]
        priority: Option<String>,
        /// Comma-separated ids or codes that block this ticket
        #[arg(long, value_delimiter = ',')]
        blocked_by: Vec<String>,
        /// Comma-separated tags, such as auth,billing
        #[arg(long, value_delimiter = ',')]
        tag: Vec<String>,
        /// Markdown brief; "-" reads standard input
        #[arg(long, allow_hyphen_values = true)]
        body: Option<String>,
    },
    /// Change only the fields given ("" clears an optional field)
    Edit {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        code: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        milestone: Option<String>,
        #[arg(long)]
        parent: Option<String>,
        /// A person's name; "claude" or "" gives it back to the agent
        #[arg(long)]
        assignee: Option<String>,
        /// urgent, high, normal or low
        #[arg(long)]
        priority: Option<String>,
        /// Comma-separated tags; replaces the list ("" clears it)
        #[arg(long)]
        tag: Option<String>,
        /// "-" reads standard input
        #[arg(long, allow_hyphen_values = true)]
        body: Option<String>,
    },
    /// Set doing (refused while blocked, and for an agent on a person's ticket). In a git worktree
    /// it records the worktree's branch, and is refused while another branch has the ticket
    Start { id: String },
    /// Add the note if given, then set done (refused while blocked or with open sub-tickets)
    Done {
        id: String,
        /// "-" reads standard input
        #[arg(long, allow_hyphen_values = true)]
        note: Option<String>,
    },
    /// Add the note if given, then set in review: built, waiting to be merged (from doing only)
    Review {
        id: String,
        /// "-" reads standard input
        #[arg(long, allow_hyphen_values = true)]
        note: Option<String>,
    },
    /// Set cancelled, and name the tickets that no longer wait for it
    Cancel {
        id: String,
        #[arg(long, allow_hyphen_values = true)]
        note: Option<String>,
    },
    /// Set open, which frees the ticket: any recorded branch is cleared
    Reopen { id: String },
    /// Append a note ("-" reads standard input)
    Note {
        id: String,
        #[arg(required = true, num_args = 1.., allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// <blocker> blocks <blocked>. Refused if tickets would wait on each other, or a done ticket on open work
    Block { blocker: String, blocked: String },
    /// Remove a blocks relation
    Unblock { blocker: String, blocked: String },
    /// Link two tickets without ordering them
    Relate { a: String, b: String },
    /// Create .tk/ here, and connect Claude Code: CLAUDE.md pointer, permissions, hook
    Init {
        /// Shown before ticket numbers (default "#")
        #[arg(long)]
        prefix: Option<String>,
        /// Leave CLAUDE.md and .claude/settings.json alone; print the snippets instead
        #[arg(long)]
        no_claude: bool,
    },
    /// Serve a progress page on 127.0.0.1 where you can also add, edit and close tickets
    Serve {
        /// Port to listen on; 0 picks a free one
        #[arg(long, default_value_t = 7700)]
        port: u16,
        /// Open the page in the default browser
        #[arg(long)]
        open: bool,
        /// Only show progress: no adding, editing, notes or status changes
        #[arg(long)]
        read_only: bool,
        /// Editing is the default; kept so older scripts still work
        #[arg(long, hide = true)]
        edit: bool,
    },
    /// Print a template: "brief" (a ticket body, the default) or "planning" (.tk/planning.md)
    Template {
        #[arg(value_parser = ["brief", "planning"], default_value = "brief")]
        which: String,
    },
    /// Recreate the database from tickets.jsonl
    Rebuild,
    /// Report broken references, duplicate ids or codes, and cycles
    Check {
        /// Merge or renumber duplicate ids and drop broken references
        #[arg(long)]
        fix: bool,
    },
    /// Manage the Claude Code skill
    Skill {
        #[command(subcommand)]
        cmd: SkillCmd,
    },
}

#[derive(Subcommand)]
enum SkillCmd {
    /// Write the skill to ~/.claude/skills/tk/ and the tk-planner agent to
    /// ~/.claude/agents/ (or under .claude/ in the project with --project)
    Install {
        #[arg(long)]
        project: bool,
    },
}

fn main() {
    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            let _ = e.print();
            std::process::exit(if e.use_stderr() { 1 } else { 0 });
        }
    };
    if let Err(e) = run(cli.cmd) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

// ---------- helpers ----------

/// `-` reads standard input; anything else is the text itself.
fn text_arg(s: &str) -> Result<String> {
    if s == "-" {
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf)?;
        Ok(buf.trim_end_matches('\n').to_string())
    } else {
        Ok(s.to_string())
    }
}

/// `Some("")` means "clear".
fn opt(v: &Option<String>) -> Option<Option<String>> {
    v.as_ref().map(|s| {
        let s = s.trim();
        if s.is_empty() { None } else { Some(s.to_string()) }
    })
}

fn author() -> String {
    if std::env::var("TK_AUTHOR").map(|v| v.eq_ignore_ascii_case("agent")).unwrap_or(false) {
        "agent".into()
    } else {
        "human".into()
    }
}

/// The fields of a new ticket, as `tk add` and the web page's form give them.
pub struct NewTicket {
    pub title: String,
    pub code: Option<String>,
    pub kind: Option<String>,
    pub project: Option<String>,
    pub milestone: Option<String>,
    pub parent: Option<String>,
    pub assignee: Option<String>,
    pub priority: Option<String>,
    pub blocked_by: Vec<String>,
    pub tags: Vec<String>,
    pub body: String,
}

/// Create a ticket in one write transaction: the same checks for `tk add` and the `tk serve` page.
pub fn create_ticket(s: &mut Store, n: &NewTicket) -> Result<(i64, Graph)> {
    let title = n.title.trim().to_string();
    if title.is_empty() {
        return Err(fail!("The title is empty. Run tk add \"<title>\"."));
    }
    let priority = model::normalise_priority(n.priority.clone())?;
    let tags = model::normalise_tags(&n.tags)?;
    s.write(|c, g| {
        let code = opt(&n.code).flatten();
        if let Some(cd) = &code {
            check_code(g, cd, None)?;
        }
        let parent = match opt(&n.parent).flatten() {
            Some(p) => Some(g.resolve(&p)?),
            None => None,
        };
        let mut blockers = Vec::new();
        for b in n.blocked_by.iter().filter(|b| !b.trim().is_empty()) {
            let b = g.resolve(b.trim())?;
            if !blockers.contains(&b) {
                blockers.push(b);
            }
        }
        let id = g.t.keys().max().copied().unwrap_or(0) + 1;
        let at = now();
        let t = Ticket {
            id,
            code,
            branch: None,
            title: title.clone(),
            status: "open".into(),
            kind: opt(&n.kind).flatten(),
            project: opt(&n.project).flatten(),
            milestone: opt(&n.milestone).flatten(),
            parent_id: parent,
            assignee: model::normalise_assignee(n.assignee.clone()),
            priority: priority.clone(),
            tags: tags.clone(),
            body: n.body.clone(),
            created_at: at.clone(),
            updated_at: at.clone(),
            closed_at: None,
            notes: Vec::<Note>::new(),
            relations: Vec::new(),
        };
        store::insert_ticket(c, &t)?;
        for b in blockers {
            store::insert_rel(c, b, &Rel { to: id, kind: "blocks".into(), created_at: Some(at.clone()) })?;
        }
        check_structure(c, g, id)?;
        Ok(id)
    })
}

/// Set a ticket's status. Starting or finishing a ticket checks its blockers, as tk start
/// and tk done do; "doing" on a closed ticket reopens it. Setting the status it already has
/// changes nothing.
pub fn apply_status(c: &Connection, g: &Graph, id: i64, status: &str) -> Result<()> {
    if !STATUSES.contains(&status) {
        return Err(fail!("Unknown status \"{status}\". Use one of: {}.", STATUSES.join(", ")));
    }
    let now = g.get(id).status.as_str();
    if now == status {
        return Ok(());
    }
    if status == "review" && now != "doing" {
        let name = g.name(id);
        return Err(if now == "open" {
            fail!("{name} is open. Run tk start {name} first.")
        } else {
            fail!("{name} is {now}. Run tk reopen {name} first.")
        });
    }
    if (status == "doing" || status == "done") && !g.active_blockers(id).is_empty() {
        return Err(blocked_error(g, id));
    }
    if status == "done" && g.open_children(id) > 0 {
        let open: Vec<String> = g.children_of(id).iter().filter(|x| unfinished(&g.get(**x).status)).map(|x| g.name(*x)).collect();
        let (noun, it) = if open.len() == 1 { ("sub-ticket", "it") } else { ("sub-tickets", "them") };
        return Err(fail!(
            "{} has {} open {noun}: {}. Finish or cancel {it} first (tk tree {}).",
            g.name(id), open.len(), open.join(", "), g.name(id)
        ));
    }
    set_status(c, id, status)
}

/// Refuse an agent's start, done or cancel on a ticket assigned to a person.
fn refuse_persons_ticket(g: &Graph, id: i64) -> Result<()> {
    if let Some(a) = &g.get(id).assignee
        && author() == "agent"
    {
        return Err(fail!(
            "{} is assigned to {a}, so it is theirs to do. Ask them, or run tk edit {} --assignee claude if they hand it to you.",
            g.name(id), g.name(id)
        ));
    }
    Ok(())
}

/// Check a ticket that was just created, or whose parent or blockers just changed, against the
/// graph the change makes. Refuses tickets that would wait on each other forever, a done ticket
/// that would wait on unfinished work, and an open sub-ticket under a done parent. Returns the
/// tickets in progress that the change newly blocks.
fn check_structure(c: &Connection, before: &Graph, id: i64) -> Result<Vec<i64>> {
    let g = Graph::new(store::load(c)?, &before.prefix);
    for x in g.subtree(id) {
        if let Some(path) = g.wait_cycle(x) {
            return Err(fail!(
                "Refused: tickets would wait on each other forever: {}. A sub-ticket waits for its parent's blockers, and a parent for its sub-tickets.",
                g.describe_wait(&path)
            ));
        }
    }
    let mut busy = Vec::new();
    for x in g.subtree(id) {
        let had = if before.t.contains_key(&x) { before.active_blockers(x) } else { Vec::new() };
        let new: Vec<i64> = g.active_blockers(x).into_iter().filter(|b| !had.contains(b)).collect();
        if new.is_empty() {
            continue;
        }
        match g.get(x).status.as_str() {
            "done" => {
                let (n, b) = (g.name(x), g.name(new[0]));
                return Err(fail!("{n} is done, so it cannot wait for {b} now. Run tk reopen {n} first if it needs {b}."));
            }
            "doing" | "review" => busy.push(x),
            _ => {}
        }
    }
    let t = g.get(id);
    if let Some(p) = t.parent_id
        && unfinished(&t.status)
        && g.get(p).status == "done"
        && before.t.get(&id).and_then(|b| b.parent_id) != Some(p)
    {
        let p = g.name(p);
        return Err(fail!("{p} is done, so it cannot take an open sub-ticket. Run tk reopen {p} first, or pick another parent."));
    }
    Ok(busy)
}

/// The note for tickets in progress that a change has just blocked, or None.
pub fn in_progress_warning(g: &Graph, busy: &[i64]) -> Option<String> {
    if busy.is_empty() {
        return None;
    }
    // In progress: stop work. In review: built already, so hold the merge instead.
    let mut parts = Vec::new();
    for (status, what) in [("doing", "already in progress"), ("review", "in review")] {
        let these: Vec<i64> = busy.iter().copied().filter(|x| g.get(*x).status == status).collect();
        if these.is_empty() {
            continue;
        }
        let names: Vec<String> = these.iter().map(|x| g.name(*x)).collect();
        let mut blockers: Vec<i64> = Vec::new();
        for x in &these {
            for b in g.active_blockers(*x) {
                if !blockers.contains(&b) {
                    blockers.push(b);
                }
            }
        }
        let blockers: Vec<String> = blockers.iter().map(|x| g.name(*x)).collect();
        let (verb, it) = if these.len() == 1 { ("is", "it") } else { ("are", "them") };
        let action = if status == "doing" { format!("Stop work on {it}") } else { format!("Don't merge {it}") };
        parts.push(format!("{} {verb} {what}. {action} until {} is done.", names.join(", "), blockers.join(", ")));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// After reopening a ticket: the note naming finished or started work that depends on it,
/// and a parent that is still done.
pub fn reopen_warning(g: &Graph, id: i64) -> Option<String> {
    let mut parts = Vec::new();
    let built: Vec<i64> = g.blocked_by_this(id).iter().copied().filter(|x| matches!(g.get(*x).status.as_str(), "done" | "doing" | "review")).collect();
    if !built.is_empty() {
        let list: Vec<String> = built.iter().map(|x| format!("{} ({})", g.name(*x), g.get(*x).status)).collect();
        let names: Vec<String> = built.iter().map(|x| g.name(*x)).collect();
        let (verb, it, holds) = if built.len() == 1 { ("depends", names[0].clone(), "still holds") } else { ("depend", "they".to_string(), "still hold") };
        parts.push(format!(
            "{} is open again, but {} {verb} on it. Check {it} {holds}, or run tk reopen {}.",
            g.name(id), list.join(", "), names.join(", ")
        ));
    }
    if let Some(p) = g.get(id).parent_id.filter(|p| g.get(*p).status == "done") {
        let p = g.name(p);
        parts.push(format!("Its parent {p} is done. Run tk reopen {p} if it is no longer finished."));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// After cancelling a ticket: the note naming unfinished work that no longer waits for it.
pub fn cancel_warning(g: &Graph, id: i64) -> Option<String> {
    let freed: Vec<String> = g.blocked_by_this(id).iter().filter(|x| unfinished(&g.get(**x).status)).map(|x| g.name(*x)).collect();
    if freed.is_empty() {
        return None;
    }
    let (verb, they, need, them) = if freed.len() == 1 {
        ("waits", freed[0].clone(), "needs", "it")
    } else {
        ("wait", "they".to_string(), "need", "them")
    };
    Some(format!(
        "{} is cancelled, so {} no longer {verb} for it. If {they} still {need} that work, give {them} another blocker or cancel {them}.",
        g.name(id), freed.join(", ")
    ))
}

/// The note to show after closing a ticket that still has open sub-tickets.
pub fn open_children_warning(g: &Graph, id: i64) -> Option<String> {
    let n = g.open_children(id);
    let noun = if n == 1 { "sub-ticket" } else { "sub-tickets" };
    (n > 0 && !unfinished(&g.get(id).status)).then(|| format!("{} still has {n} open {noun}. Run tk tree {}.", g.name(id), g.name(id)))
}

/// Changes for `tk edit` and the page's Edit form. None leaves a field alone; Some("") clears an
/// optional field. blocked_by, when given, is the complete set of direct blockers.
#[derive(Default)]
pub struct TicketEdit {
    pub title: Option<String>,
    pub code: Option<String>,
    pub kind: Option<String>,
    pub project: Option<String>,
    pub milestone: Option<String>,
    pub parent: Option<String>,
    pub assignee: Option<String>,
    pub priority: Option<String>,
    pub body: Option<String>,
    pub tags: Option<Vec<String>>,
    pub blocked_by: Option<Vec<String>>,
}

/// Apply a TicketEdit in one write transaction. Returns whether anything changed, and the
/// tickets in progress that a new parent or blocker has just blocked.
pub fn edit_ticket(s: &mut Store, raw_id: &str, e: &TicketEdit) -> Result<(i64, Graph, bool, Vec<i64>)> {
    let priority = match &e.priority {
        Some(p) => Some(model::normalise_priority(Some(p.clone()))?),
        None => None,
    };
    let tags = match &e.tags {
        Some(t) => Some(model::normalise_tags(t)?),
        None => None,
    };
    let mut changed = false;
    let mut structural = false;
    let ((id, busy), g) = s.write(|c, g| {
        let id = g.resolve(raw_id)?;
        let t = g.get(id).clone();
        let mut set = |col: &str, old: Option<&str>, v: Option<String>| -> Result<()> {
            if old != v.as_deref() {
                c.execute(&format!("UPDATE tickets SET {col}=?1 WHERE id=?2"), params![v, id])?;
                changed = true;
            }
            Ok(())
        };
        if let Some(title) = &e.title {
            if title.trim().is_empty() {
                return Err(fail!("The title cannot be empty."));
            }
            set("title", Some(&t.title), Some(title.trim().to_string()))?;
        }
        if let Some(cd) = opt(&e.code) {
            if let Some(cd) = &cd
                && Some(cd.as_str()) != t.code.as_deref()
            {
                check_code(g, cd, Some(id))?;
            }
            set("code", t.code.as_deref(), cd)?;
        }
        if let Some(v) = opt(&e.kind) {
            set("kind", t.kind.as_deref(), v)?;
        }
        if let Some(v) = opt(&e.project) {
            set("project", t.project.as_deref(), v)?;
        }
        if let Some(v) = opt(&e.milestone) {
            set("milestone", t.milestone.as_deref(), v)?;
        }
        if let Some(a) = &e.assignee {
            set("assignee", t.assignee.as_deref(), model::normalise_assignee(Some(a.clone())))?;
        }
        if let Some(p) = &priority {
            set("priority", t.priority.as_deref(), p.clone())?;
        }
        if let Some(b) = &e.body {
            set("body", Some(&t.body), Some(b.clone()))?;
        }
        if let Some(tags) = &tags
            && *tags != t.tags
        {
            c.execute("UPDATE tickets SET tags=?1 WHERE id=?2", params![serde_json::to_string(tags)?, id])?;
            changed = true;
        }
        if let Some(p) = opt(&e.parent) {
            let pid = match p {
                Some(p) => Some(g.resolve(&p)?),
                None => None,
            };
            if let Some(pid) = pid {
                let mut cur = Some(pid);
                while let Some(x) = cur {
                    if x == id {
                        return Err(fail!(
                            "Refused: {} is {} itself or one of its sub-tickets. Run tk tree {} to see the hierarchy.",
                            g.name(pid), g.name(id), g.name(id)
                        ));
                    }
                    cur = g.t.get(&x).and_then(|t| t.parent_id);
                }
            }
            if pid != t.parent_id {
                c.execute("UPDATE tickets SET parent_id=?1 WHERE id=?2", params![pid, id])?;
                changed = true;
                structural = true;
            }
        }
        if let Some(list) = &e.blocked_by {
            let mut want = Vec::new();
            for b in list.iter().filter(|b| !b.trim().is_empty()) {
                let b = g.resolve(b.trim())?;
                if b == id {
                    return Err(fail!("A ticket cannot block itself."));
                }
                if !want.contains(&b) {
                    want.push(b);
                }
            }
            let have = g.blockers_of(id);
            for b in have.iter().filter(|b| !want.contains(b)) {
                c.execute("DELETE FROM relations WHERE from_id=?1 AND to_id=?2 AND type='blocks'", params![b, id])?;
                changed = true;
                structural = true;
            }
            for b in want.iter().filter(|b| !have.contains(b)) {
                if let Some(path) = g.blocks_path(id, *b) {
                    let mut names = vec![g.name(*b)];
                    names.extend(path.iter().map(|i| g.name(*i)));
                    return Err(fail!("Refused: {} blocking {} would make a cycle: {}.", g.name(*b), g.name(id), names.join(" → ")));
                }
                store::insert_rel(c, *b, &Rel { to: id, kind: "blocks".into(), created_at: Some(now()) })?;
                changed = true;
                structural = true;
            }
        }
        let busy = if structural { check_structure(c, g, id)? } else { Vec::new() };
        if changed {
            c.execute("UPDATE tickets SET updated_at=?1 WHERE id=?2", params![now(), id])?;
        }
        Ok((id, busy))
    })?;
    Ok((id, g, changed, busy))
}

/// The warning for a brief without the lines an agent needs, or None.
pub fn brief_warning(body: &str, name: &str) -> Option<String> {
    let lower = body.to_lowercase();
    let missing: Vec<&str> = [("done when", "Done when"), ("context budget", "Context budget")]
        .iter()
        .filter(|(k, _)| !lower.contains(k))
        .map(|(_, v)| *v)
        .collect();
    (!missing.is_empty()).then(|| {
        format!("the body has no {} line. Run tk edit {name} --body - to add it (tk template shows the brief).", missing.join(" or "))
    })
}

fn check_code(g: &Graph, code: &str, except: Option<i64>) -> Result<()> {
    if code.chars().all(|c| c.is_ascii_digit()) || code.starts_with('#') || code.contains(char::is_whitespace) {
        return Err(fail!("Code \"{code}\" must not be a number, start with # or contain spaces. Try a code such as B1."));
    }
    if let Some(t) = g.t.values().find(|t| t.code.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(code)) && Some(t.id) != except) {
        return Err(fail!("Code {code} is already used by {}. Run tk show {code}, or pick another code.", g.num(t.id)));
    }
    Ok(())
}

fn add_note(c: &Connection, id: i64, body: &str, at: &str) -> Result<()> {
    add_note_as(c, id, body, at, &author())
}

/// Add a note by the given author ("agent" or "human"). The web page always passes "human".
pub fn add_note_as(c: &Connection, id: i64, body: &str, at: &str, author: &str) -> Result<()> {
    let body = body.trim_end();
    if body.is_empty() {
        return Err(fail!("The note is empty. Pass text, or - to read it from standard input."));
    }
    let n: i64 = c.query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM notes WHERE ticket_id=?1", [id], |r| r.get(0))?;
    c.execute(
        "INSERT INTO notes(ticket_id, id, author, body, created_at) VALUES(?1, ?2, ?3, ?4, ?5)",
        params![id, n, author, body, at],
    )?;
    c.execute("UPDATE tickets SET updated_at=?1 WHERE id=?2", params![at, id])?;
    Ok(())
}

/// Start a ticket from the branch `here` (None in the main checkout or on a detached HEAD).
/// A ticket already in progress or in review may be started again only from the branch that
/// holds it, so two builders never take the same ticket; from review that sends it back to
/// doing. A fresh start records `here`.
fn start_ticket(c: &Connection, g: &Graph, id: i64, here: Option<&str>) -> Result<()> {
    let t = g.get(id);
    if t.status == "doing" || t.status == "review" {
        if t.branch.as_deref() != here {
            let name = g.name(id);
            let tail = format!("Pick another ticket, or run tk reopen {name} if nobody is working on it.");
            return Err(match &t.branch {
                Some(b) => fail!("{name} is already in progress on branch {b}. {tail}"),
                None => fail!("{name} is already in progress. {tail}"),
            });
        }
        return apply_status(c, g, id, "doing");
    }
    apply_status(c, g, id, "doing")?;
    c.execute("UPDATE tickets SET branch=?1 WHERE id=?2", params![here, id])?;
    Ok(())
}

/// Reopening (any change to open) clears the recorded branch: nobody holds the ticket.
fn set_status(c: &Connection, id: i64, status: &str) -> Result<()> {
    let at = now();
    let closed = if status == "done" || status == "cancelled" { Some(at.clone()) } else { None };
    c.execute(
        "UPDATE tickets SET status=?1, updated_at=?2, closed_at=?3, branch=CASE WHEN ?1='open' THEN NULL ELSE branch END WHERE id=?4",
        params![status, at, closed, id],
    )?;
    Ok(())
}

fn blocked_error(g: &Graph, id: i64) -> model::Fail {
    let b = g.active_blockers(id);
    let list: Vec<String> = b.iter().map(|x| format!("{} ({})", g.name(*x), g.get(*x).status)).collect();
    let first = g.name(b[0]);
    let direct = g.blockers_of(id).contains(&b[0]);
    let fix = if direct {
        format!("Run tk show {first}, or tk unblock {first} {} if the dependency is wrong.", g.name(id))
    } else {
        format!("It blocks the parent ticket. Run tk show {first}.")
    };
    fail!("{} is blocked by {}. {fix}", g.name(id), list.join(", "))
}

fn filter(g: &Graph, ids: Vec<i64>, f: &Filters) -> Vec<i64> {
    ids.into_iter()
        .filter(|i| {
            let t = g.get(*i);
            f.project.as_ref().is_none_or(|p| t.project.as_ref() == Some(p))
                && f.milestone.as_ref().is_none_or(|m| t.milestone.as_ref() == Some(m))
                && f.kind.as_ref().is_none_or(|k| t.kind.as_ref() == Some(k))
                && f.tag.as_ref().is_none_or(|x| t.tags.contains(&x.trim().to_lowercase()))
                && f.assignee.as_ref().is_none_or(|a| model::assignee_matches(&t.assignee, a))
        })
        .collect()
}

const NARROW: &str = "Narrow with --project, --milestone, --kind, --tag or --assignee, or pass --limit 0.";

/// Ready tickets for tk ready / tk next: the agent's unless --assignee names someone (or all).
fn ready_ids(g: &Graph, f: &Filters) -> Vec<i64> {
    let base = if f.assignee.is_some() { g.ready() } else { g.ready_for_agent() };
    let mut ids = filter(g, base, f);
    g.next_order(&mut ids);
    ids
}

/// The line under tk next: why this ticket, or, when nothing separates the first few
/// ready tickets, that the user should choose.
fn next_choice(g: &Graph, tied: &[i64]) -> String {
    let first = tied[0];
    if tied.len() == 1 {
        let why = g.reasons(first);
        return if why.is_empty() {
            format!("Next: {}, the only ready ticket.", g.name(first))
        } else {
            format!("Next: {} ({}).", g.name(first), why.join(", "))
        };
    }
    let shown = tied.len().min(6);
    let mut out = vec![format!(
        "Choose: {} tickets are equally ready, with no priority, follow-on or unblocking to separate them:",
        tied.len()
    )];
    out.extend(render::lines(g, &tied[..shown], &[]).into_iter().map(|l| format!("  {l}")));
    if tied.len() > shown {
        out.push(format!("  … {} more. Run tk ready.", tied.len() - shown));
    }
    out.push(format!(
        "Ask the user which to start, recommending {} (first in plan order), unless they told you to carry on without asking. Run tk edit <id> --priority high to settle it for next time.",
        g.name(first)
    ));
    out.join("\n")
}

/// "2 ready for people (Sam: C4, C5). Run tk ready --assignee all." or None.
fn people_note(g: &Graph) -> Option<String> {
    let ids: Vec<i64> = g.ready().into_iter().filter(|i| g.get(*i).assignee.is_some()).collect();
    if ids.is_empty() {
        return None;
    }
    let mut by: Vec<(String, Vec<String>)> = Vec::new();
    for i in &ids {
        let a = g.get(*i).assignee.clone().unwrap_or_default();
        match by.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(&a)) {
            Some((_, v)) => v.push(g.name(*i)),
            None => by.push((a, vec![g.name(*i)])),
        }
    }
    let parts: Vec<String> = by.iter().map(|(n, v)| format!("{n}: {}", v.join(", "))).collect();
    Some(format!("{} ready for people, not for the agent ({}). Run tk ready --assignee all.", ids.len(), parts.join("; ")))
}

fn open_read() -> Result<(Store, Graph)> {
    let s = Store::open()?;
    let p = s.problems()?;
    if !p.is_empty() {
        eprintln!("Warning: tickets.jsonl has {p}. Run tk check --fix.");
    }
    let g = s.graph()?;
    Ok((s, g))
}

fn project_root(dir: &Path) -> PathBuf {
    dir.parent().map(Path::to_path_buf).unwrap_or_else(|| dir.to_path_buf())
}

fn parse_version(s: &str) -> Vec<u64> {
    s.trim().split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// One-line warning when the installed skill is missing or older than this binary.
fn skill_warning(root: &Path) -> Option<String> {
    let mut paths = vec![root.join(".claude/skills/tk/SKILL.md")];
    if let Some(h) = std::env::var_os("HOME") {
        paths.push(PathBuf::from(h).join(".claude/skills/tk/SKILL.md"));
    }
    let found = paths.iter().find_map(|p| std::fs::read_to_string(p).ok());
    let Some(text) = found else {
        return Some("The tk skill is not installed. Run tk skill install.".into());
    };
    let v = text.lines().find_map(|l| l.split("tk-version:").nth(1)).map(|r| r.trim_end_matches("-->").trim().to_string());
    match v {
        Some(v) if parse_version(&v) >= parse_version(VERSION) => None,
        Some(v) => Some(format!("The installed tk skill is from tk {v}; this is tk {VERSION}. Run tk skill install.")),
        None => Some(format!("The installed tk skill has no version; this is tk {VERSION}. Run tk skill install.")),
    }
}

// ---------- commands ----------

fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Context { full, json } => context(full, json),
        Cmd::Ready { f, limit, json } => {
            let (_s, g) = open_read()?;
            let ids = ready_ids(&g, &f);
            if json {
                println!("{}", render::list_json(&g, &ids));
            } else if ids.is_empty() {
                let doing = g.t.values().filter(|t| t.status == "doing").count();
                let review = g.t.values().filter(|t| t.status == "review").count();
                let blocked = g.t.keys().filter(|i| g.is_blocked(**i)).count();
                println!("No ready tickets. {doing} in progress, {review} in review, {blocked} blocked. Run tk list to see them.");
            } else {
                render::print_capped(&g, &ids, limit, NARROW);
            }
            if !json && f.assignee.is_none()
                && let Some(n) = people_note(&g)
            {
                println!("{n}");
            }
            Ok(())
        }
        Cmd::Next { assignee, tag, json } => {
            let (_s, g) = open_read()?;
            let f = Filters { project: None, milestone: None, kind: None, tag, assignee };
            let ids = ready_ids(&g, &f);
            let tied = g.tied_with_first(&ids);
            match ids.first() {
                Some(id) if json => {
                    let mut v = render::ticket_json(&g, *id, true);
                    v["why"] = serde_json::json!(g.reasons(*id));
                    v["choice"] = serde_json::json!(if tied.len() > 1 { "ask" } else { "clear" });
                    v["tied_with"] = serde_json::json!(tied[1..].iter().map(|i| render::ticket_json(&g, *i, false)).collect::<Vec<_>>());
                    println!("{}", serde_json::to_string_pretty(&v)?);
                }
                Some(id) => {
                    println!("{}", render::show(&g, *id, false));
                    println!();
                    println!("{}", next_choice(&g, &tied));
                }
                None if json => println!("null"),
                None => {
                    let doing: Vec<String> = g.t.values().filter(|t| t.status == "doing").map(|t| g.name(t.id)).collect();
                    let blocked = g.t.keys().filter(|i| g.is_blocked(**i)).count();
                    let review: Vec<String> = g.t.values().filter(|t| t.status == "review").map(|t| g.name(t.id)).collect();
                    let d = if doing.is_empty() { "none".into() } else { doing.join(", ") };
                    let r = if review.is_empty() { String::new() } else { format!(" In review: {}.", review.join(", ")) };
                    println!("No ready tickets. In progress: {d}.{r} Blocked: {blocked}. Run tk list to see them.");
                }
            }
            Ok(())
        }
        Cmd::List { status, f, all, limit, json } => {
            let (_s, g) = open_read()?;
            if let Some(s) = &status
                && !STATUSES.contains(&s.as_str()) && s != "blocked" && s != "ready" {
                    return Err(fail!("Unknown status {s}. Use open, doing, review, done, cancelled, blocked or ready."));
                }
            let ids: Vec<i64> = g
                .t
                .keys()
                .copied()
                .filter(|i| {
                    let t = g.get(*i);
                    match status.as_deref() {
                        Some("blocked") => g.is_blocked(*i),
                        Some("ready") => g.is_ready(*i),
                        Some(s) => t.status == s,
                        None => all || unfinished(&t.status),
                    }
                })
                .collect();
            let ids = filter(&g, ids, &f);
            if json {
                println!("{}", render::list_json(&g, &ids));
            } else if ids.is_empty() {
                println!("No tickets match. Run tk list --all, or tk add \"<title>\" to create one.");
            } else {
                render::print_capped(&g, &ids, limit, NARROW);
            }
            Ok(())
        }
        Cmd::Show { id, notes, json } => {
            let (_s, g) = open_read()?;
            let id = g.resolve(&id)?;
            let all = match notes.as_deref() {
                None => false,
                Some("all") => true,
                Some(o) => return Err(fail!("--notes takes \"all\", not {o}.")),
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&render::ticket_json(&g, id, true))?);
            } else {
                println!("{}", render::show(&g, id, all));
            }
            Ok(())
        }
        Cmd::Tree { id, all, json } => {
            let (_s, g) = open_read()?;
            let roots: Vec<i64> = match id {
                Some(i) => vec![g.resolve(&i)?],
                None => g.t.values().filter(|t| t.parent_id.is_none_or(|p| !g.t.contains_key(&p))).map(|t| t.id).collect(),
            };
            let lines = render::tree(&g, &roots, all);
            if json {
                let ids: Vec<i64> = lines.iter().filter_map(|l| {
                    let n = l.split_whitespace().next()?;
                    g.resolve(n).ok()
                }).collect();
                println!("{}", render::list_json(&g, &ids));
            } else if lines.is_empty() {
                println!("No open tickets. Run tk tree --all, or tk add \"<title>\".");
            } else {
                for l in lines {
                    println!("{l}");
                }
            }
            Ok(())
        }
        Cmd::Search { text, limit, json } => {
            let (_s, g) = open_read()?;
            let q = text.join(" ").to_lowercase();
            let ids: Vec<i64> = g
                .t
                .values()
                .filter(|t| {
                    t.title.to_lowercase().contains(&q)
                        || t.body.to_lowercase().contains(&q)
                        || t.code.as_deref().is_some_and(|c| c.to_lowercase().contains(&q))
                        || t.notes.iter().any(|n| n.body.to_lowercase().contains(&q))
                        || t.tags.iter().any(|x| x.contains(&q))
                })
                .map(|t| t.id)
                .collect();
            if json {
                println!("{}", render::list_json(&g, &ids));
            } else if ids.is_empty() {
                println!("No tickets contain \"{q}\".");
            } else {
                render::print_capped(&g, &ids, limit, "Use more specific text, or pass --limit 0.");
            }
            Ok(())
        }
        Cmd::Add { title, code, kind, project, milestone, parent, assignee, priority, blocked_by, tag, body } => {
            let title = title.trim().to_string();
            if title.is_empty() {
                return Err(fail!("The title is empty. Run tk add \"<title>\"."));
            }
            let body = match body {
                Some(b) => text_arg(&b)?,
                None => String::new(),
            };
            let mut s = Store::open()?;
            let new = NewTicket { title, code, kind, project, milestone, parent, assignee, priority, blocked_by, tags: tag, body };
            let (id, g) = create_ticket(&mut s, &new)?;
            if let Some(w) = brief_warning(&new.body, &g.name(id)) {
                eprintln!("Warning: {w}");
            }
            println!("{}", render::line(&g, id));
            Ok(())
        }
        Cmd::Edit { id, title, code, kind, project, milestone, parent, assignee, priority, tag, body } => {
            let body = match body {
                Some(b) => Some(text_arg(&b)?),
                None => None,
            };
            let mut s = Store::open()?;
            let e = TicketEdit { title, code, kind, project, milestone, parent, assignee, priority, body, tags: tag.map(|t| vec![t]), blocked_by: None };
            let (id, g, changed, busy) = edit_ticket(&mut s, &id, &e)?;
            if !changed {
                return Err(fail!("Nothing to change. Pass --title, --code, --kind, --project, --milestone, --parent, --assignee, --priority, --tag or --body."));
            }
            println!("{}", render::line(&g, id));
            if let Some(w) = in_progress_warning(&g, &busy) {
                eprintln!("Note: {w}");
            }
            Ok(())
        }
        Cmd::Start { id } => {
            let mut s = Store::open()?;
            let (id, g) = s.write(|c, g| {
                let id = g.resolve(&id)?;
                let t = g.get(id);
                if t.status == "done" || t.status == "cancelled" {
                    return Err(fail!("{} is {}. Run tk reopen {} first.", g.name(id), t.status, g.name(id)));
                }
                refuse_persons_ticket(g, id)?;
                let here = std::env::current_dir().ok().and_then(|d| git::linked_worktree(&d)).and_then(|w| w.branch);
                start_ticket(c, g, id, here.as_deref())?;
                Ok(id)
            })?;
            println!("{}", render::line(&g, id));
            Ok(())
        }
        Cmd::Done { id, note } => close(&id, note, "done"),
        Cmd::Review { id, note } => close(&id, note, "review"),
        Cmd::Cancel { id, note } => close(&id, note, "cancelled"),
        Cmd::Reopen { id } => {
            let mut s = Store::open()?;
            let (id, g) = s.write(|c, g| {
                let id = g.resolve(&id)?;
                apply_status(c, g, id, "open")?;
                Ok(id)
            })?;
            println!("{}", render::line(&g, id));
            if let Some(w) = reopen_warning(&g, id) {
                eprintln!("Note: {w}");
            }
            Ok(())
        }
        Cmd::Note { id, text } => {
            let text = if text.len() == 1 { text_arg(&text[0])? } else { text.join(" ") };
            let mut s = Store::open()?;
            let (id, g) = s.write(|c, g| {
                let id = g.resolve(&id)?;
                add_note(c, id, &text, &now())?;
                Ok(id)
            })?;
            println!("{}", render::line(&g, id));
            Ok(())
        }
        Cmd::Block { blocker, blocked } => {
            let mut s = Store::open()?;
            let ((id, busy), g) = s.write(|c, g| {
                let a = g.resolve(&blocker)?;
                let b = g.resolve(&blocked)?;
                if a == b {
                    return Err(fail!("A ticket cannot block itself."));
                }
                if let Some(path) = g.blocks_path(b, a) {
                    let mut names = vec![g.name(a)];
                    names.extend(path.iter().map(|i| g.name(*i)));
                    return Err(fail!(
                        "Refused: {} blocking {} would make a cycle: {}. Run tk show {} to see what it blocks.",
                        g.name(a), g.name(b), names.join(" → "), g.name(b)
                    ));
                }
                store::insert_rel(c, a, &Rel { to: b, kind: "blocks".into(), created_at: Some(now()) })?;
                Ok((b, check_structure(c, g, b)?))
            })?;
            println!("{}", render::line(&g, id));
            if let Some(w) = in_progress_warning(&g, &busy) {
                eprintln!("Note: {w}");
            }
            Ok(())
        }
        Cmd::Unblock { blocker, blocked } => {
            let mut s = Store::open()?;
            let (id, g) = s.write(|c, g| {
                let a = g.resolve(&blocker)?;
                let b = g.resolve(&blocked)?;
                let n = c.execute("DELETE FROM relations WHERE from_id=?1 AND to_id=?2 AND type='blocks'", params![a, b])?;
                if n == 0 {
                    return Err(fail!("{} does not block {}. Run tk show {} to see its blockers.", g.name(a), g.name(b), g.name(b)));
                }
                Ok(b)
            })?;
            println!("{}", render::line(&g, id));
            Ok(())
        }
        Cmd::Relate { a, b } => {
            let mut s = Store::open()?;
            let ((a, b), g) = s.write(|c, g| {
                let a = g.resolve(&a)?;
                let b = g.resolve(&b)?;
                if a == b {
                    return Err(fail!("A ticket cannot relate to itself."));
                }
                if !g.related_to(a).contains(&b) {
                    store::insert_rel(c, a, &Rel { to: b, kind: "relates".into(), created_at: Some(now()) })?;
                }
                Ok((a, b))
            })?;
            for l in render::lines(&g, &[a, b], &[]) {
                println!("{l}");
            }
            Ok(())
        }
        Cmd::Init { prefix, no_claude } => init(prefix, no_claude),
        Cmd::Serve { port, open, read_only, edit: _ } => web::serve(port, open, !read_only),
        Cmd::Template { which } => {
            print!("{}", if which == "planning" { PLANNING_TEMPLATE } else { TEMPLATE });
            Ok(())
        }
        Cmd::Rebuild => {
            let mut s = Store::open()?;
            let n = s.force_rebuild()?;
            println!("Rebuilt .tk/tk.db from tickets.jsonl: {n} tickets.");
            let p = s.problems()?;
            if !p.is_empty() {
                eprintln!("Warning: tickets.jsonl has {p}. Run tk check --fix.");
            }
            Ok(())
        }
        Cmd::Check { fix } => {
            let mut s = Store::open()?;
            let rep = s.with_raw(|raw| {
                let (rep, repl) = check::run(raw, fix);
                Ok((rep, repl))
            })?;
            for f in &rep.fixed {
                println!("{f}");
            }
            if rep.problems.is_empty() {
                let n = s.graph()?.t.len();
                println!("No problems in {n} tickets.");
                Ok(())
            } else {
                for p in &rep.problems {
                    println!("{p}");
                }
                let n = rep.problems.len();
                if fix || rep.fixable == 0 {
                    Err(fail!("{n} problems need a person's choice; see the lines above."))
                } else if rep.fixable == n {
                    Err(fail!("{n} problems. Run tk check --fix to repair duplicates and broken references."))
                } else {
                    Err(fail!(
                        "{n} problems. Run tk check --fix to repair the {} duplicates and broken references; the rest need a person's choice.",
                        rep.fixable
                    ))
                }
            }
        }
        Cmd::Skill { cmd: SkillCmd::Install { project } } => {
            let base = if project {
                // Skill files are source, not tickets: in a linked worktree they go in the worktree.
                let cwd = std::env::current_dir()?;
                let root = match git::linked_worktree(&cwd) {
                    Some(w) => w.top,
                    None => store::find_dir().map(|d| project_root(&d)).unwrap_or(cwd),
                };
                root.join(".claude")
            } else {
                let home = std::env::var_os("HOME").ok_or_else(|| fail!("HOME is not set. Run tk skill install --project instead."))?;
                PathBuf::from(home).join(".claude")
            };
            let dest = base.join("skills/tk");
            std::fs::create_dir_all(&dest)?;
            for (name, text) in SKILL_FILES {
                std::fs::write(dest.join(name), text.replace("{{TK_VERSION}}", VERSION))?;
            }
            // A copy without the version marker is the user's own: leave it alone.
            let agents = base.join("agents");
            let agent = agents.join("tk-planner.md");
            let owned = std::fs::read_to_string(&agent).map(|t| !t.contains("tk-version:")).unwrap_or(false);
            if owned {
                println!("Kept {}: it has no tk-version line, so it is your own copy.", agent.display());
            } else {
                std::fs::create_dir_all(&agents)?;
                std::fs::write(&agent, PLANNER_AGENT.replace("{{TK_VERSION}}", VERSION))?;
                println!("Installed the tk-planner agent to {}.", agent.display());
            }
            println!("Installed the tk {VERSION} skill ({} files) to {}.", SKILL_FILES.len(), dest.display());
            Ok(())
        }
    }
}

fn close(id: &str, note: Option<String>, status: &str) -> Result<()> {
    let note = match note {
        Some(n) => Some(text_arg(&n)?),
        None => None,
    };
    let mut s = Store::open()?;
    let (id, g) = s.write(|c, g| {
        let id = g.resolve(id)?;
        refuse_persons_ticket(g, id)?;
        if let Some(n) = &note {
            add_note(c, id, n, &now())?;
        }
        apply_status(c, g, id, status)?;
        Ok(id)
    })?;
    println!("{}", render::line(&g, id));
    for w in [open_children_warning(&g, id), (status == "cancelled").then(|| cancel_warning(&g, id)).flatten()].into_iter().flatten() {
        eprintln!("Note: {w}");
    }
    Ok(())
}

fn context(full: bool, json: bool) -> Result<()> {
    // Silent outside a tk project, so the session hook never errors.
    let Some((dir, source)) = store::locate() else {
        return Ok(());
    };
    let shared_from = matches!(source, store::Source::Main).then(|| project_root(&dir));
    let s = Store::open_at(dir.clone())?;
    let g = s.graph()?;
    let doing: Vec<i64> = g.t.values().filter(|t| t.status == "doing").map(|t| t.id).collect();
    let review: Vec<i64> = g.t.values().filter(|t| t.status == "review").map(|t| t.id).collect();
    let mut ready = g.ready_for_agent();
    g.next_order(&mut ready);
    let tied = g.tied_with_first(&ready);
    let people = g.for_people();
    let blocked = g.t.keys().filter(|i| g.is_blocked(**i)).count();
    let open = g.t.values().filter(|t| t.status == "open").count();
    let conventions = std::fs::read_to_string(dir.join("conventions.md")).unwrap_or_default();
    if json {
        let v = serde_json::json!({
            "in_progress": doing.iter().map(|i| render::ticket_json(&g, *i, false)).collect::<Vec<_>>(),
            "in_review": review.iter().map(|i| render::ticket_json(&g, *i, false)).collect::<Vec<_>>(),
            "ready": ready.iter().take(5).map(|i| render::ticket_json(&g, *i, false)).collect::<Vec<_>>(),
            "ready_total": ready.len(),
            "choice": if tied.len() > 1 { "ask" } else { "clear" },
            "blocked_total": blocked,
            "for_people": people.iter().map(|i| render::ticket_json(&g, *i, false)).collect::<Vec<_>>(),
            "conventions": conventions,
            "shared_from": shared_from.as_ref().map(|p| p.display().to_string()),
        });
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    let mut out: Vec<String> = Vec::new();
    match &source {
        store::Source::Main => out.push(format!("Tickets: shared with the main checkout at {}.", project_root(&dir).display())),
        store::Source::Own(Some(b)) => out.push(format!("Tickets: this worktree's own copy; changes land on branch {b}.")),
        store::Source::Own(None) => out.push("Tickets: this worktree's own copy; changes land in this worktree.".into()),
        store::Source::Here => {}
    }
    let p = s.problems()?;
    if !p.is_empty() {
        out.push(format!("Warning: tickets.jsonl has {p}. Run tk check --fix."));
    }
    if let Some(w) = skill_warning(&project_root(&dir)) {
        out.push(w);
    }
    out.push(format!(
        "tk: {} in progress, {} in review, {} ready, {blocked} blocked, {open} open. Use the tk skill for ticket work.",
        doing.len(),
        review.len(),
        ready.len()
    ));
    // Each line names the branch a builder holds the ticket on, so the main agent can find it.
    let with_branch = |ids: &[i64]| -> Vec<String> {
        render::lines(&g, ids, &[])
            .into_iter()
            .zip(ids)
            .map(|(l, i)| match &g.get(*i).branch {
                Some(b) => format!("{l}  on {b}"),
                None => l,
            })
            .collect()
    };
    if !doing.is_empty() {
        out.push("In progress:".into());
        out.extend(with_branch(&doing));
    }
    if !review.is_empty() {
        out.push("In review:".into());
        out.extend(with_branch(&review));
    }
    if ready.is_empty() {
        out.push("Nothing is ready.".into());
    } else {
        let shown = &ready[..ready.len().min(5)];
        if ready.len() > 5 {
            out.push(format!("Ready (first 5 of {}; tk ready for all):", ready.len()));
        } else {
            out.push("Ready:".into());
        }
        out.extend(render::lines(&g, shown, &[]));
        if tied.len() > 1 && doing.is_empty() {
            let names: Vec<String> = tied.iter().map(|i| g.name(*i)).collect();
            out.push(format!(
                "Nothing separates {} (no priority, follow-on or unblocking). Ask the user which to start before you take one.",
                names.join(", ")
            ));
        }
    }
    if !people.is_empty() {
        let shown = &people[..people.len().min(5)];
        out.push(format!(
            "For people, not for you ({}; tk list --assignee all). Tell the user when your work waits on one:",
            people.len()
        ));
        out.extend(render::lines(&g, shown, &[]));
    }
    if !conventions.trim().is_empty() {
        out.push("Conventions (.tk/conventions.md):".into());
        out.extend(conventions.trim_end().lines().map(str::to_string));
    }
    if !full && out.len() > 40 {
        let more = out.len() - 39;
        out.truncate(39);
        out.push(format!("… {more} more lines. Run tk context --full to see the rest."));
    }
    println!("{}", out.join("\n"));
    Ok(())
}

pub(crate) fn ensure_line(path: &Path, line: &str) -> Result<bool> {
    let cur = std::fs::read_to_string(path).unwrap_or_default();
    if cur.lines().any(|l| l.trim() == line) {
        return Ok(false);
    }
    let mut next = cur;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str(line);
    next.push('\n');
    std::fs::write(path, next)?;
    Ok(true)
}

fn init(prefix: Option<String>, no_claude: bool) -> Result<()> {
    let root = std::env::current_dir()?;
    let dir = root.join(".tk");
    let existed = dir.is_dir();
    std::fs::create_dir_all(&dir)?;
    let cfg_path = dir.join("config.json");
    if !cfg_path.exists() || prefix.is_some() {
        let p = prefix.unwrap_or_else(|| "#".into());
        if p.chars().last().is_some_and(|c| c.is_ascii_digit()) {
            return Err(fail!("The prefix must not end in a digit. Try tk init --prefix tk-."));
        }
        let cfg = store::Config { prefix: p, schema: store::SCHEMA };
        std::fs::write(&cfg_path, serde_json::to_string_pretty(&cfg)? + "\n")?;
    }
    let jsonl = dir.join(store::JSONL);
    if !jsonl.exists() {
        std::fs::write(&jsonl, "")?;
    }
    ensure_line(&root.join(".gitignore"), ".tk/tk.db*")?;
    ensure_line(&root.join(".gitignore"), ".tk/*.tmp*")?;
    ensure_line(&root.join(".gitignore"), ".tk/views.json")?;
    // Union merge keeps both sides' ticket lines, so merges stay clean text;
    // tk check --fix then resolves any duplicate ids.
    ensure_line(&root.join(".gitattributes"), ".tk/tickets.jsonl merge=union")?;
    Store::open_at(dir)?;

    if existed {
        println!("tk is already set up in {}.", root.display());
    } else {
        println!("Created .tk/ in {}. Added the database to .gitignore and a union merge rule to .gitattributes.", root.display());
    }

    if no_claude {
        println!("\nAdd to CLAUDE.md:\n\n{CLAUDE_SNIPPET}");
        println!("Merge into .claude/settings.json:\n\n{SETTINGS_SNIPPET}");
    } else {
        println!("{}", connect_claude_md(&root.join("CLAUDE.md"))?);
        match merge_settings(&root.join(".claude/settings.json")) {
            Ok(msg) => println!("{msg}"),
            Err(why) => {
                eprintln!("Warning: left .claude/settings.json unchanged: {why}");
                eprintln!("Merge this in by hand:\n\n{SETTINGS_SNIPPET}");
            }
        }
    }
    let mut next = Vec::new();
    if skill_warning(&root).is_some() {
        next.push("run tk skill install");
    }
    next.push("put rules for every ticket in .tk/conventions.md");
    next.push("before planning, run tk template planning > .tk/planning.md and fill it in (or let the tk-planner agent draft it)");
    println!("Next: {}.", next.join("; "));
    Ok(())
}

/// Append the two-line pointer to CLAUDE.md unless it is already there.
fn connect_claude_md(path: &Path) -> Result<String> {
    let cur = std::fs::read_to_string(path).unwrap_or_default();
    if cur.contains("Use the tk skill") {
        return Ok("CLAUDE.md already points to the tk skill.".into());
    }
    let mut next = cur.clone();
    if !next.is_empty() {
        if !next.ends_with('\n') {
            next.push('\n');
        }
        next.push('\n');
    }
    next.push_str(CLAUDE_SNIPPET);
    std::fs::write(path, next)?;
    Ok(if cur.is_empty() {
        "Created CLAUDE.md with the pointer to the tk skill.".into()
    } else {
        "Added the tk pointer to the end of CLAUDE.md.".into()
    })
}

/// Merge the allow rule, TK_AUTHOR and the SessionStart hook into
/// .claude/settings.json, keeping everything already there. Returns a summary,
/// or the reason the file was left alone.
fn merge_settings(path: &Path) -> std::result::Result<String, String> {
    use serde_json::{json, Map, Value};
    let existing = match std::fs::read_to_string(path) {
        Ok(t) if !t.trim().is_empty() => Some(t),
        Ok(_) => None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    let mut root: Value = match &existing {
        Some(t) => serde_json::from_str(t).map_err(|e| format!("it is not plain JSON ({e})"))?,
        None => json!({}),
    };
    let obj = root.as_object_mut().ok_or("its top level is not an object")?;
    fn child<'a>(m: &'a mut Map<String, Value>, key: &str, empty: Value) -> std::result::Result<&'a mut Value, String> {
        let v = m.entry(key).or_insert(empty.clone());
        if std::mem::discriminant(v) != std::mem::discriminant(&empty) {
            return Err(format!("\"{key}\" is not {}", if empty.is_array() { "a list" } else { "an object" }));
        }
        Ok(v)
    }
    let mut done = Vec::new();
    let mut notes = Vec::new();

    let perms = child(obj, "permissions", json!({}))?.as_object_mut().unwrap();
    let allow = child(perms, "allow", json!([]))?.as_array_mut().unwrap();
    if !allow.iter().any(|v| v == "Bash(tk:*)") {
        allow.push(json!("Bash(tk:*)"));
        done.push("allowed Bash(tk:*)");
    }

    let env = child(obj, "env", json!({}))?.as_object_mut().unwrap();
    match env.get("TK_AUTHOR").and_then(Value::as_str) {
        None => {
            env.insert("TK_AUTHOR".into(), json!("agent"));
            done.push("set TK_AUTHOR=agent");
        }
        Some("agent") => {}
        Some(other) => notes.push(format!("TK_AUTHOR is \"{other}\", so agent notes are not labelled agent")),
    }

    let hooks = child(obj, "hooks", json!({}))?.as_object_mut().unwrap();
    let start = child(hooks, "SessionStart", json!([]))?.as_array_mut().unwrap();
    let has_hook = start.iter().any(|entry| {
        entry["hooks"].as_array().is_some_and(|hs| {
            hs.iter().any(|h| h["command"].as_str().is_some_and(|c| c.trim() == "tk context"))
        })
    });
    if !has_hook {
        start.push(json!({ "hooks": [{ "type": "command", "command": "tk context" }] }));
        done.push("added the SessionStart hook running tk context");
    }

    let rel = ".claude/settings.json";
    let mut msg = if done.is_empty() {
        format!("{rel} already has the tk permission, TK_AUTHOR and hook.")
    } else {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())? + "\n";
        std::fs::write(path, text).map_err(|e| e.to_string())?;
        let verb = if existing.is_some() { "Updated" } else { "Created" };
        format!("{verb} {rel}: {}.", done.join(", "))
    };
    for n in notes {
        msg.push_str(&format!(" Note: {n}."));
    }
    Ok(msg)
}
