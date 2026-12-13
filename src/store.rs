//! Storage: `.tk/tickets.jsonl` is the source of truth (committed to git);
//! `.tk/tk.db` is a SQLite cache, rebuilt whenever the JSONL hash changes.

use crate::fail;
use crate::model::{Graph, Note, Rel, Result, Ticket};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The tickets.jsonl format version, recorded in config.json.
pub const SCHEMA: i64 = 1;
/// The SQLite cache layout. A change rebuilds the cache from tickets.jsonl.
const CACHE: i64 = 5;
pub const JSONL: &str = "tickets.jsonl";

const DDL: &str = "
CREATE TABLE tickets(
  id INTEGER PRIMARY KEY, code TEXT, title TEXT NOT NULL, status TEXT NOT NULL,
  kind TEXT, project TEXT, milestone TEXT, parent_id INTEGER, body TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL, closed_at TEXT, assignee TEXT, priority TEXT,
  tags TEXT NOT NULL DEFAULT '[]', branch TEXT);
CREATE INDEX tickets_code ON tickets(code);
CREATE TABLE relations(
  from_id INTEGER NOT NULL, to_id INTEGER NOT NULL, type TEXT NOT NULL, created_at TEXT,
  PRIMARY KEY(from_id, to_id, type));
CREATE INDEX relations_to ON relations(to_id);
CREATE TABLE notes(
  ticket_id INTEGER NOT NULL, id INTEGER NOT NULL, author TEXT NOT NULL, body TEXT NOT NULL,
  created_at TEXT NOT NULL, PRIMARY KEY(ticket_id, id));
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
";

#[derive(Serialize, Deserialize, Clone)]
pub struct Config {
    pub prefix: String,
    pub schema: i64,
}

impl Default for Config {
    fn default() -> Self {
        Config { prefix: "#".into(), schema: SCHEMA }
    }
}

pub struct Store {
    pub conn: Connection,
    pub dir: PathBuf,
    pub cfg: Config,
}

/// Find `.tk/`: walk up from the current directory, as git does with `.git/`.
pub fn find_dir() -> Option<PathBuf> {
    locate().map(|(d, _)| d)
}

/// Where the tickets in use come from.
pub enum Source {
    /// The current checkout: a main checkout, or no git at all.
    Here,
    /// The main checkout, seen from a linked worktree.
    Main,
    /// A linked worktree's own copy, because the main checkout has no matching `.tk/`.
    /// Changes land on the worktree's branch (None on a detached HEAD).
    Own(Option<String>),
}

/// The `.tk/` to use, and where it comes from. Inside a linked git worktree, tk looks in the
/// main checkout first, at the same place relative to the checkout's top (so a project in a
/// subfolder works too), walking up no further than the main checkout's top. Every worktree
/// then sees one set of tickets, and the worktree's own checked-out copy is never written.
pub fn locate() -> Option<(PathBuf, Source)> {
    let cwd = std::env::current_dir().ok()?;
    let wt = crate::git::linked_worktree(&cwd);
    if let Some(w) = &wt
        && let Ok(rel) = cwd.strip_prefix(&w.top)
    {
        let mut cur = w.main.join(rel);
        loop {
            let cand = cur.join(".tk");
            if cand.is_dir() {
                return Some((cand, Source::Main));
            }
            if cur == w.main || !cur.pop() {
                break;
            }
        }
    }
    let mut cur = cwd;
    loop {
        let cand = cur.join(".tk");
        if cand.is_dir() {
            let source = match wt {
                Some(w) => Source::Own(w.branch),
                None => Source::Here,
            };
            return Some((cand, source));
        }
        if !cur.pop() {
            return None;
        }
    }
}

pub fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn read_jsonl(dir: &Path) -> Result<Vec<u8>> {
    match fs::read(dir.join(JSONL)) {
        Ok(b) => Ok(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

pub fn parse_jsonl(bytes: &[u8]) -> Result<Vec<Ticket>> {
    let text = std::str::from_utf8(bytes).map_err(|_| fail!("tickets.jsonl is not valid UTF-8."))?;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let t: Ticket = serde_json::from_str(line).map_err(|e| {
            fail!(
                "tickets.jsonl line {} is not a valid ticket ({e}). If it is a merge conflict marker, \
                 keep both ticket lines and delete the markers, then run tk check --fix.",
                i + 1
            )
        })?;
        out.push(t);
    }
    Ok(out)
}

/// Serialise tickets one per line, sorted by id, keys sorted, trailing newline.
pub fn to_jsonl<'a>(tickets: impl Iterator<Item = &'a Ticket>) -> Result<String> {
    let mut v: Vec<&Ticket> = tickets.collect();
    v.sort_by_key(|t| t.id);
    let mut out = String::new();
    for t in v {
        out.push_str(&serde_json::to_string(t)?);
        out.push('\n');
    }
    Ok(out)
}

/// Write to a temporary file and rename it into place, so a crash never
/// leaves a half-written file.
pub fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let tmp = path.with_extension(format!("jsonl.tmp{}", std::process::id()));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

fn get_meta(c: &Connection, key: &str) -> Result<String> {
    Ok(c.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0)).optional()?.unwrap_or_default())
}

fn set_meta(c: &Connection, key: &str, value: &str) -> Result<()> {
    c.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)", params![key, value])?;
    Ok(())
}

pub fn insert_ticket(c: &Connection, t: &Ticket) -> Result<()> {
    c.execute(
        "INSERT INTO tickets(id, code, title, status, kind, project, milestone, parent_id, body, created_at, updated_at, closed_at, assignee, priority, tags, branch)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            t.id, t.code, t.title, t.status, t.kind, t.project, t.milestone, t.parent_id, t.body,
            t.created_at, t.updated_at, t.closed_at, t.assignee, t.priority, serde_json::to_string(&t.tags)?, t.branch
        ],
    )?;
    for r in &t.relations {
        insert_rel(c, t.id, r)?;
    }
    for n in &t.notes {
        c.execute(
            "INSERT OR IGNORE INTO notes(ticket_id, id, author, body, created_at) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![t.id, n.id, n.author, n.body, n.created_at],
        )?;
    }
    Ok(())
}

pub fn insert_rel(c: &Connection, from: i64, r: &Rel) -> Result<()> {
    c.execute(
        "INSERT OR IGNORE INTO relations(from_id, to_id, type, created_at) VALUES(?1, ?2, ?3, ?4)",
        params![from, r.to, r.kind, r.created_at],
    )?;
    Ok(())
}

/// Replace the cache with the tickets in `bytes`. A second line with an id
/// already seen is skipped and recorded as a problem; writes are refused until
/// `tk check --fix` resolves it, so no ticket line is ever lost.
fn rebuild(c: &Connection, bytes: &[u8]) -> Result<()> {
    let tickets = parse_jsonl(bytes)?;
    c.execute_batch("DELETE FROM tickets; DELETE FROM relations; DELETE FROM notes;")?;
    let mut seen = BTreeSet::new();
    let mut dups = BTreeSet::new();
    for t in &tickets {
        if !seen.insert(t.id) {
            dups.insert(t.id);
            continue;
        }
        insert_ticket(c, t)?;
    }
    let problems = if dups.is_empty() {
        String::new()
    } else {
        format!(
            "duplicate ids {}",
            dups.iter().map(|d| format!("#{d}")).collect::<Vec<_>>().join(", ")
        )
    };
    set_meta(c, "problems", &problems)?;
    set_meta(c, "hash", &hash(bytes))?;
    Ok(())
}

/// Must run inside a write transaction.
fn sync_locked(c: &Connection, dir: &Path) -> Result<()> {
    let bytes = read_jsonl(dir)?;
    if get_meta(c, "hash")? != hash(&bytes) {
        rebuild(c, &bytes)?;
    }
    Ok(())
}

pub fn load(c: &Connection) -> Result<BTreeMap<i64, Ticket>> {
    let mut map = BTreeMap::new();
    let mut st = c.prepare(
        "SELECT id, code, title, status, kind, project, milestone, parent_id, body, created_at, updated_at, closed_at, assignee, priority, tags, branch FROM tickets",
    )?;
    let rows = st.query_map([], |r| {
        Ok(Ticket {
            id: r.get(0)?,
            code: r.get(1)?,
            title: r.get(2)?,
            status: r.get(3)?,
            kind: r.get(4)?,
            project: r.get(5)?,
            milestone: r.get(6)?,
            parent_id: r.get(7)?,
            body: r.get(8)?,
            created_at: r.get(9)?,
            updated_at: r.get(10)?,
            closed_at: r.get(11)?,
            assignee: r.get(12)?,
            priority: r.get(13)?,
            tags: serde_json::from_str(&r.get::<_, String>(14)?).unwrap_or_default(),
            branch: r.get(15)?,
            notes: Vec::new(),
            relations: Vec::new(),
        })
    })?;
    for t in rows {
        let t = t?;
        map.insert(t.id, t);
    }
    let mut st = c.prepare("SELECT from_id, to_id, type, created_at FROM relations ORDER BY from_id, type, to_id")?;
    let rows = st.query_map([], |r| {
        Ok((r.get::<_, i64>(0)?, Rel { to: r.get(1)?, kind: r.get(2)?, created_at: r.get(3)? }))
    })?;
    for row in rows {
        let (from, rel) = row?;
        if let Some(t) = map.get_mut(&from) {
            t.relations.push(rel);
        }
    }
    let mut st = c.prepare("SELECT ticket_id, id, author, body, created_at FROM notes ORDER BY ticket_id, id")?;
    let rows = st.query_map([], |r| {
        Ok((r.get::<_, i64>(0)?, Note { id: r.get(1)?, author: r.get(2)?, body: r.get(3)?, created_at: r.get(4)? }))
    })?;
    for row in rows {
        let (tid, n) = row?;
        if let Some(t) = map.get_mut(&tid) {
            t.notes.push(n);
        }
    }
    Ok(map)
}

impl Store {
    /// Find `.tk/`, open the cache and bring it up to date with the JSONL.
    pub fn open() -> Result<Store> {
        let dir = find_dir().ok_or_else(|| {
            fail!("No .tk/ folder in this directory or any parent. Run tk init in the project root.")
        })?;
        Store::open_at(dir)
    }

    pub fn open_at(dir: PathBuf) -> Result<Store> {
        let cfg: Config = match fs::read_to_string(dir.join("config.json")) {
            Ok(s) => serde_json::from_str(&s).map_err(|e| fail!(".tk/config.json is not valid ({e}). Fix it or delete it to use defaults."))?,
            Err(_) => Config::default(),
        };
        let conn = Connection::open(dir.join("tk.db"))?;
        conn.busy_timeout(Duration::from_secs(5))?;
        let _: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        conn.execute_batch("PRAGMA synchronous=NORMAL;")?;
        let mut s = Store { conn, dir, cfg };
        s.ensure_schema()?;
        s.sync()?;
        Ok(s)
    }

    /// The database is a cache: a schema change rebuilds it rather than migrating it.
    fn ensure_schema(&mut self) -> Result<()> {
        let v: i64 = self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if v == CACHE {
            return Ok(());
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let v: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if v != CACHE {
            tx.execute_batch(
                "DROP TABLE IF EXISTS tickets; DROP TABLE IF EXISTS relations;
                 DROP TABLE IF EXISTS notes; DROP TABLE IF EXISTS meta;",
            )?;
            tx.execute_batch(DDL)?;
            tx.execute_batch(&format!("PRAGMA user_version={CACHE};"))?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Rebuild the cache if `tickets.jsonl` changed outside tk (git pull,
    /// checkout, merge, hand edit).
    pub fn sync(&mut self) -> Result<()> {
        let bytes = read_jsonl(&self.dir)?;
        if get_meta(&self.conn, "hash")? == hash(&bytes) {
            return Ok(());
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        sync_locked(&tx, &self.dir)?;
        tx.commit()?;
        Ok(())
    }

    pub fn force_rebuild(&mut self) -> Result<i64> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let bytes = read_jsonl(&self.dir)?;
        rebuild(&tx, &bytes)?;
        let n: i64 = tx.query_row("SELECT COUNT(*) FROM tickets", [], |r| r.get(0))?;
        tx.commit()?;
        Ok(n)
    }

    pub fn problems(&self) -> Result<String> {
        get_meta(&self.conn, "problems")
    }

    pub fn graph(&self) -> Result<Graph> {
        Ok(Graph::new(load(&self.conn)?, &self.cfg.prefix))
    }

    /// Run a change in one write transaction: sync, refuse if the JSONL has
    /// unresolved duplicates, apply `f`, rewrite the JSONL, commit.
    pub fn write<T>(&mut self, f: impl FnOnce(&Connection, &Graph) -> Result<T>) -> Result<(T, Graph)> {
        let prefix = self.cfg.prefix.clone();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        sync_locked(&tx, &self.dir)?;
        let problems = get_meta(&tx, "problems")?;
        if !problems.is_empty() {
            return Err(fail!("tickets.jsonl has {problems}. Run tk check --fix before changing tickets."));
        }
        let before = Graph::new(load(&tx)?, &prefix);
        let out = f(&tx, &before)?;
        let after = Graph::new(load(&tx)?, &prefix);
        let text = to_jsonl(after.t.values())?;
        write_atomic(&self.dir.join(JSONL), &text)?;
        set_meta(&tx, "hash", &hash(text.as_bytes()))?;
        tx.commit()?;
        Ok((out, after))
    }

    /// Work on the raw JSONL lines under the write lock (used by `tk check`).
    /// If `f` returns new tickets, they replace the file and the cache.
    pub fn with_raw<T>(&mut self, f: impl FnOnce(Vec<Ticket>) -> Result<(T, Option<Vec<Ticket>>)>) -> Result<T> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let raw = parse_jsonl(&read_jsonl(&self.dir)?)?;
        let (out, replacement) = f(raw)?;
        if let Some(tickets) = replacement {
            let text = to_jsonl(tickets.iter())?;
            write_atomic(&self.dir.join(JSONL), &text)?;
            rebuild(&tx, text.as_bytes())?;
        }
        tx.commit()?;
        Ok(out)
    }
}
