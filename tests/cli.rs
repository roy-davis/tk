//! End-to-end tests: each runs the real binary in a temporary project.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

struct Env {
    dir: PathBuf,
}

struct Out {
    code: i32,
    out: String,
    err: String,
}

impl Env {
    fn new() -> Env {
        let dir = std::env::temp_dir().join(format!("tk-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let e = Env { dir };
        e.ok(&["init"]);
        e
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_tk"));
        c.args(args).current_dir(&self.dir).env("HOME", self.dir.join("home")).env_remove("TK_AUTHOR").env("NO_COLOR", "1");
        c
    }

    fn run_in(&self, cwd: &Path, args: &[&str], stdin: Option<&str>, env: &[(&str, &str)]) -> Out {
        let mut c = self.cmd(args);
        c.current_dir(cwd);
        for (k, v) in env {
            c.env(k, v);
        }
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        {
            let mut si = child.stdin.take().unwrap();
            if let Some(s) = stdin {
                si.write_all(s.as_bytes()).unwrap();
            }
        }
        let o: Output = child.wait_with_output().unwrap();
        Out {
            code: o.status.code().unwrap_or(-1),
            out: String::from_utf8_lossy(&o.stdout).into(),
            err: String::from_utf8_lossy(&o.stderr).into(),
        }
    }

    fn run(&self, args: &[&str]) -> Out {
        self.run_in(&self.dir, args, None, &[])
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert_eq!(o.code, 0, "tk {args:?} failed: {}{}", o.out, o.err);
        o.out
    }

    fn fails(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert_eq!(o.code, 1, "tk {args:?} should fail: {}{}", o.out, o.err);
        o.err
    }

    fn jsonl(&self) -> String {
        std::fs::read_to_string(self.dir.join(".tk/tickets.jsonl")).unwrap()
    }

    fn git(&self, args: &[&str]) {
        self.git_at(&self.dir, args)
    }

    fn git_at(&self, cwd: &Path, args: &[&str]) {
        let o = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }

    /// A git worktree on a new branch tk/<name>: inside the project folder (as some tools
    /// place them) or beside it.
    fn worktree(&self, name: &str, inside: bool) -> PathBuf {
        let path = if inside {
            self.dir.join(".claude/worktrees").join(name)
        } else {
            self.dir.with_file_name(format!("{}-wt-{name}", self.dir.file_name().unwrap().to_string_lossy()))
        };
        let _ = std::fs::remove_dir_all(&path);
        self.git(&["worktree", "add", "-q", "-b", &format!("tk/{name}"), path.to_str().unwrap()]);
        path
    }

    /// Run tk in a worktree and require success.
    fn in_wt(&self, wt: &Path, args: &[&str]) -> String {
        let o = self.run_in(wt, args, None, &[]);
        assert_eq!(o.code, 0, "tk {args:?} in {} failed: {}{}", wt.display(), o.out, o.err);
        o.out
    }

    /// A git repository on main whose main checkout has no .tk/ (it is moved aside).
    fn repo_empty(&self) {
        std::fs::rename(self.dir.join(".tk"), self.dir.join("home/tk-aside")).unwrap();
        self.git(&["init", "-q", "-b", "main"]);
        std::fs::write(self.dir.join("readme.txt"), "x\n").unwrap();
        self.git(&["add", "readme.txt"]);
        self.git(&["commit", "-qm", "base"]);
    }

    /// A git repository on main with everything committed.
    fn repo(&self) {
        self.git(&["init", "-q", "-b", "main"]);
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "base"]);
    }

    /// A dependency chain: A1 blocks B1; B1 blocks B2, B3, B4, B5.
    fn chain(&self) {
        self.ok(&["add", "Animal register", "--code", "A1", "--kind", "slice"]);
        self.ok(&["add", "Daily feed log", "--code", "B1", "--blocked-by", "A1"]);
        for s in ["B2", "B3", "B4", "B5"] {
            self.ok(&["add", &format!("{s} feed report"), "--code", s, "--blocked-by", "B1"]);
        }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let name = self.dir.file_name().unwrap().to_string_lossy().to_string();
        if let Ok(rd) = std::fs::read_dir(self.dir.parent().unwrap()) {
            for d in rd.flatten() {
                if d.file_name().to_string_lossy().starts_with(&format!("{name}-wt-")) {
                    let _ = std::fs::remove_dir_all(d.path());
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn codes(list: &str) -> Vec<String> {
    list.lines().filter(|l| l.starts_with('#')).map(|l| l.split_whitespace().nth(1).unwrap().to_string()).collect()
}

#[test]
fn init_creates_files_and_connects_claude_code() {
    let e = Env::new();
    assert!(e.dir.join(".tk/tickets.jsonl").exists());
    assert!(e.dir.join(".tk/config.json").exists());
    let gi = std::fs::read_to_string(e.dir.join(".gitignore")).unwrap();
    assert!(gi.contains(".tk/tk.db*"));
    let md = std::fs::read_to_string(e.dir.join("CLAUDE.md")).unwrap();
    assert_eq!(md, "## Tickets\nWork is tracked with tk. Use the tk skill before picking, creating or closing tickets.\n");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(e.dir.join(".claude/settings.json")).unwrap()).unwrap();
    assert_eq!(v["permissions"]["allow"][0], "Bash(tk:*)");
    assert_eq!(v["env"]["TK_AUTHOR"], "agent");
    assert_eq!(v["hooks"]["SessionStart"][0]["hooks"][0]["command"], "tk context");
    // Running again changes nothing.
    let settings = std::fs::read_to_string(e.dir.join(".claude/settings.json")).unwrap();
    let out = e.ok(&["init"]);
    assert!(out.contains("already points") && out.contains("already has"), "{out}");
    assert_eq!(std::fs::read_to_string(e.dir.join(".gitignore")).unwrap(), gi);
    assert_eq!(std::fs::read_to_string(e.dir.join("CLAUDE.md")).unwrap(), md);
    assert_eq!(std::fs::read_to_string(e.dir.join(".claude/settings.json")).unwrap(), settings);
}

#[test]
fn init_merges_into_existing_claude_files() {
    let e = Env::new();
    let dir = e.dir.join("other");
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    std::fs::write(dir.join("CLAUDE.md"), "# Project\nKeep this.").unwrap();
    std::fs::write(
        dir.join(".claude/settings.json"),
        r#"{"model":"opus","permissions":{"allow":["Bash(npm test)"],"deny":["Read(.env)"]},"env":{"FOO":"1"},"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo hi"}]}],"Stop":[]}}"#,
    )
    .unwrap();
    let o = e.run_in(&dir, &["init"], None, &[]);
    assert_eq!(o.code, 0, "{}", o.err);
    assert!(o.out.contains("Updated .claude/settings.json"), "{}", o.out);
    let md = std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap();
    assert!(md.starts_with("# Project\nKeep this.\n\n## Tickets\n"), "{md}");
    let text = std::fs::read_to_string(dir.join(".claude/settings.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["model"], "opus");
    assert_eq!(v["permissions"]["allow"], serde_json::json!(["Bash(npm test)", "Bash(tk:*)"]));
    assert_eq!(v["permissions"]["deny"][0], "Read(.env)");
    assert_eq!(v["env"]["FOO"], "1");
    assert_eq!(v["env"]["TK_AUTHOR"], "agent");
    assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 2);
    assert!(v["hooks"]["Stop"].is_array());
    // Key order is kept: "model" still comes first.
    assert!(text.trim_start().starts_with("{\n  \"model\""), "{text}");
    // A second run adds nothing.
    e.run_in(&dir, &["init"], None, &[]);
    assert_eq!(std::fs::read_to_string(dir.join(".claude/settings.json")).unwrap(), text);
}

#[test]
fn init_leaves_unparseable_settings_alone() {
    let e = Env::new();
    let dir = e.dir.join("jsonc");
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    let odd = "{ // comment\n \"model\": \"opus\" }\n";
    std::fs::write(dir.join(".claude/settings.json"), odd).unwrap();
    let o = e.run_in(&dir, &["init"], None, &[]);
    assert_eq!(o.code, 0);
    assert!(o.err.contains("left .claude/settings.json unchanged") && o.err.contains("Bash(tk:*)"), "{}", o.err);
    assert_eq!(std::fs::read_to_string(dir.join(".claude/settings.json")).unwrap(), odd);
}

#[test]
fn init_no_claude_only_prints() {
    let e = Env::new();
    let dir = e.dir.join("quiet");
    std::fs::create_dir_all(&dir).unwrap();
    let o = e.run_in(&dir, &["init", "--no-claude"], None, &[]);
    assert!(o.out.contains("Bash(tk:*)") && o.out.contains("Use the tk skill"));
    assert!(!dir.join("CLAUDE.md").exists() && !dir.join(".claude").exists());
}

#[test]
fn ready_follows_the_dependency_chain() {
    let e = Env::new();
    e.chain();
    assert_eq!(codes(&e.ok(&["ready"])), ["A1"]);
    e.ok(&["done", "A1"]);
    assert_eq!(codes(&e.ok(&["ready"])), ["B1"]);
    e.ok(&["done", "B1"]);
    assert_eq!(codes(&e.ok(&["ready"])), ["B2", "B3", "B4", "B5"]);
}

#[test]
fn one_line_format() {
    let e = Env::new();
    e.chain();
    let l = e.ok(&["list"]);
    assert!(l.contains("#2  B1  open  Daily feed log  [blocked by A1]"), "{l}");
    // Code column omitted when no ticket in the list has a code.
    let e2 = Env::new();
    e2.ok(&["add", "Plain"]);
    assert_eq!(e2.ok(&["list"]).trim(), "#1  open  Plain");
}

#[test]
fn parent_with_open_children_is_a_container() {
    let e = Env::new();
    e.ok(&["add", "Parent", "--code", "P"]);
    e.ok(&["add", "Child one", "--code", "C1", "--parent", "P"]);
    e.ok(&["add", "Child two", "--code", "C2", "--parent", "P", "--blocked-by", "C1"]);
    assert_eq!(codes(&e.ok(&["ready"])), ["C1"]);
    e.ok(&["done", "C1"]);
    assert_eq!(codes(&e.ok(&["ready"])), ["C2"]);
    e.ok(&["done", "C2"]);
    assert_eq!(codes(&e.ok(&["ready"])), ["P"]);
    let tree = e.ok(&["tree", "P"]);
    assert!(tree.contains("\n  #2"), "{tree}");
}

#[test]
fn sub_tickets_of_a_blocked_parent_are_blocked() {
    let e = Env::new();
    e.ok(&["add", "Gate", "--code", "G"]);
    e.ok(&["add", "Parent", "--code", "P", "--blocked-by", "G"]);
    e.ok(&["add", "Child", "--code", "C", "--parent", "P"]);
    assert_eq!(codes(&e.ok(&["ready"])), ["G"]);
    let err = e.fails(&["start", "C"]);
    assert!(err.contains("blocked by G"), "{err}");
}

#[test]
fn block_refuses_cycles_and_names_them() {
    let e = Env::new();
    e.chain();
    let err = e.fails(&["block", "B5", "A1"]);
    assert!(err.contains("B5 → A1 → B1 → B5"), "{err}");
    let err = e.fails(&["block", "A1", "A1"]);
    assert!(err.contains("itself"));
    // Parent cycles too.
    e.ok(&["add", "Feed store", "--code", "S1"]);
    e.ok(&["edit", "B1", "--parent", "S1"]);
    let err = e.fails(&["edit", "S1", "--parent", "B1"]);
    assert!(err.contains("Refused"), "{err}");
}

#[test]
fn start_refuses_blocked_with_a_hint() {
    let e = Env::new();
    e.chain();
    let err = e.fails(&["start", "B1"]);
    assert_eq!(err.trim(), "B1 is blocked by A1 (open). Run tk show A1, or tk unblock A1 B1 if the dependency is wrong.");
    e.ok(&["unblock", "A1", "B1"]);
    assert!(e.ok(&["start", "B1"]).contains("doing"));
    let err = e.fails(&["unblock", "A1", "B1"]);
    assert!(err.contains("does not block"));
}

#[test]
fn unknown_ids_name_the_next_command() {
    let e = Env::new();
    assert_eq!(e.fails(&["show", "Z9"]).trim(), "No ticket Z9. Run tk list --all to see codes.");
    assert!(e.fails(&["show", "99"]).contains("tk list --all"));
    assert!(!e.fails(&["bogus"]).is_empty());
}

#[test]
fn ids_codes_and_hash_numbers_all_resolve() {
    let e = Env::new();
    e.ok(&["add", "One", "--code", "B1"]);
    for id in ["1", "#1", "B1", "b1"] {
        assert!(e.ok(&["show", id]).starts_with("#1  B1  One"));
    }
    assert!(e.fails(&["add", "Dup", "--code", "B1"]).contains("already used"));
    assert!(e.fails(&["add", "Num", "--code", "12"]).contains("must not be a number"));
}

#[test]
fn bodies_and_notes_from_stdin() {
    let e = Env::new();
    let o = e.run_in(&e.dir, &["add", "Brief", "--body", "-"], Some("Job: x\nDone when: y\nContext budget: z\n"), &[]);
    assert_eq!(o.code, 0, "{}", o.err);
    assert!(o.err.is_empty(), "no warning expected: {}", o.err);
    let o = e.run_in(&e.dir, &["note", "1", "-"], Some("multi\nline"), &[]);
    assert_eq!(o.code, 0);
    let o = e.run_in(&e.dir, &["done", "1", "--note", "-"], Some("Branch: b\nTests: ok"), &[]);
    assert_eq!(o.code, 0);
    let show = e.ok(&["show", "1"]);
    assert!(show.contains("Done when: y"));
    assert!(show.contains("multi\nline"));
    assert!(show.contains("Branch: b"));
    assert!(show.contains("status: done"));
}

#[test]
fn add_warns_without_done_when_or_budget() {
    let e = Env::new();
    let o = e.run(&["add", "Thin"]);
    assert_eq!(o.code, 0);
    assert!(o.err.contains("Done when or Context budget"), "{}", o.err);
    let o = e.run(&["add", "Half", "--body", "Done when: x"]);
    assert!(o.err.contains("no Context budget line"), "{}", o.err);
    assert_eq!(e.ok(&["list"]).lines().count(), 2);
}

#[test]
fn edit_changes_only_given_fields_and_clears_with_empty() {
    let e = Env::new();
    e.ok(&["add", "Title", "--code", "A", "--kind", "slice", "--project", "p", "--milestone", "M1", "--body", "b"]);
    e.ok(&["edit", "A", "--title", "New title", "--kind", ""]);
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["show", "A", "--json"])).unwrap();
    assert_eq!(j["title"], "New title");
    assert_eq!(j["kind"], serde_json::Value::Null);
    assert_eq!(j["project"], "p");
    assert_eq!(j["milestone"], "M1");
    assert_eq!(j["body"], "b");
    assert!(e.fails(&["edit", "A"]).contains("Nothing to change"));
}

#[test]
fn status_commands() {
    let e = Env::new();
    e.ok(&["add", "T", "--code", "T"]);
    assert!(e.ok(&["start", "T"]).contains("doing"));
    assert!(e.ok(&["cancel", "T", "--note", "not needed"]).contains("cancelled"));
    assert!(e.fails(&["start", "T"]).contains("tk reopen T"));
    assert!(e.ok(&["reopen", "T"]).contains("open"));
    assert!(e.ok(&["list", "--status", "open"]).contains("#1"));
    assert!(e.ok(&["list", "--status", "done"]).contains("No tickets match"));
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["show", "T", "--json"])).unwrap();
    assert_eq!(j["closed_at"], serde_json::Value::Null);
}

#[test]
fn list_filters_all_and_cap() {
    let e = Env::new();
    for i in 0..25 {
        let m = if i % 2 == 0 { "M1" } else { "M2" };
        e.ok(&["add", &format!("T{i}"), "--milestone", m]);
    }
    e.ok(&["done", "1"]);
    let l = e.ok(&["list"]);
    assert_eq!(l.lines().count(), 21);
    assert!(l.ends_with("… 4 more. Narrow with --project, --milestone, --kind, --tag or --assignee, or pass --limit 0.\n"), "{l}");
    assert_eq!(e.ok(&["list", "--limit", "0"]).lines().count(), 24);
    assert_eq!(e.ok(&["list", "--all", "--limit", "0"]).lines().count(), 25);
    assert_eq!(e.ok(&["list", "--milestone", "M2"]).lines().count(), 12);
    assert_eq!(e.ok(&["ready", "--milestone", "M1", "--limit", "0"]).lines().count(), 12);
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["list", "--json", "--limit", "0"])).unwrap();
    assert_eq!(j.as_array().unwrap().len(), 24);
    assert!(j[0].get("title").is_some() && j[0].get("status").is_some() && j[0].get("parent_id").is_some());
}

#[test]
fn show_limits_notes_to_five() {
    let e = Env::new();
    e.ok(&["add", "T"]);
    for i in 1..=7 {
        e.ok(&["note", "1", &format!("note number {i}")]);
    }
    let s = e.ok(&["show", "1"]);
    assert!(s.contains("2 earlier not shown; tk show #1 --notes all"), "{s}");
    assert!(!s.contains("note number 2\n") && s.contains("note number 7"));
    assert!(e.ok(&["show", "1", "--notes", "all"]).contains("note number 1"));
}

#[test]
fn search_finds_title_body_and_notes() {
    let e = Env::new();
    e.ok(&["add", "Alpha", "--body", "mentions the hay barn"]);
    e.ok(&["add", "Beta"]);
    e.ok(&["note", "2", "Found a Hay Barn bug"]);
    e.ok(&["add", "Gamma"]);
    assert_eq!(e.ok(&["search", "hay barn"]).lines().count(), 2);
    assert!(e.ok(&["search", "gam"]).contains("Gamma"));
}

#[test]
fn relate_and_show_sections() {
    let e = Env::new();
    e.chain();
    e.ok(&["relate", "B1", "B2"]);
    e.ok(&["relate", "B2", "B1"]); // no duplicate
    let s = e.ok(&["show", "B1"]);
    assert!(s.contains("Blocked by:\n  #1  A1  open  Animal register"), "{s}");
    assert!(s.contains("Blocks:"));
    assert_eq!(s.matches("Related:").count(), 1);
    assert_eq!(e.jsonl().matches("relates").count(), 1);
}

#[test]
fn next_shows_the_first_ready_ticket_in_full() {
    let e = Env::new();
    e.chain();
    let n = e.ok(&["next"]);
    assert!(n.starts_with("#1  A1  Animal register\nstatus: open (ready)"), "{n}");
    assert!(n.contains("Blocks:"));
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["next", "--json"])).unwrap();
    assert_eq!(j["code"], "A1");
}

#[test]
fn notes_record_the_author() {
    let e = Env::new();
    e.ok(&["add", "T"]);
    e.run_in(&e.dir, &["note", "1", "from agent"], None, &[("TK_AUTHOR", "agent")]);
    e.ok(&["note", "1", "from human"]);
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["show", "1", "--json"])).unwrap();
    assert_eq!(j["notes"][0]["author"], "agent");
    assert_eq!(j["notes"][1]["author"], "human");
}

#[test]
fn jsonl_is_sorted_one_line_per_ticket_and_round_trips() {
    let e = Env::new();
    e.chain();
    e.ok(&["note", "B1", "hello"]);
    let before = e.jsonl();
    assert!(before.ends_with('\n'));
    assert_eq!(before.lines().count(), 6);
    for (i, l) in before.lines().enumerate() {
        let v: serde_json::Value = serde_json::from_str(l).unwrap();
        assert_eq!(v["id"], i as i64 + 1);
        let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(keys, sorted);
    }
    // Delete the cache; rebuild; the next write produces identical text.
    for f in ["tk.db", "tk.db-wal", "tk.db-shm"] {
        let _ = std::fs::remove_file(e.dir.join(".tk").join(f));
    }
    e.ok(&["rebuild"]);
    e.ok(&["note", "B1", "again"]);
    let after = e.jsonl();
    let strip = |s: &str| s.lines().filter(|l| !l.contains("\"B1\"")).map(String::from).collect::<Vec<_>>();
    assert_eq!(strip(&before), strip(&after));
}

#[test]
fn external_edit_is_picked_up_without_rebuild() {
    let e = Env::new();
    e.ok(&["add", "Original"]);
    let text = e.jsonl().replace("Original", "Edited by hand");
    std::fs::write(e.dir.join(".tk/tickets.jsonl"), text).unwrap();
    assert!(e.ok(&["list"]).contains("Edited by hand"));
    // Works from a subfolder too.
    std::fs::create_dir_all(e.dir.join("src/deep")).unwrap();
    let o = e.run_in(&e.dir.join("src/deep"), &["list"], None, &[]);
    assert!(o.out.contains("Edited by hand"));
}

#[test]
fn invalid_jsonl_names_the_line() {
    let e = Env::new();
    e.ok(&["add", "One"]);
    let mut t = e.jsonl();
    t.push_str("<<<<<<< HEAD\n");
    std::fs::write(e.dir.join(".tk/tickets.jsonl"), t).unwrap();
    assert!(e.fails(&["list"]).contains("line 2 is not a valid ticket"));
}

#[test]
fn git_merge_is_clean_and_check_fix_renumbers() {
    let e = Env::new();
    e.git(&["init", "-q", "-b", "main"]);
    e.ok(&["add", "Base", "--code", "B"]);
    e.git(&["add", "-A"]);
    e.git(&["commit", "-qm", "base"]);
    let pause = || std::thread::sleep(std::time::Duration::from_millis(5));
    // Branch "other" creates #2 first, and B blocks it.
    e.git(&["checkout", "-qb", "other"]);
    e.ok(&["add", "From other branch"]);
    e.ok(&["block", "B", "2"]);
    e.git(&["commit", "-qam", "other"]);
    // Main creates its own #2 later, B blocks that one too, and B gets a note.
    e.git(&["checkout", "-q", "main"]);
    pause();
    e.ok(&["add", "From main"]);
    pause();
    e.ok(&["block", "B", "2"]);
    e.ok(&["note", "B", "main note"]);
    e.git(&["commit", "-qam", "main"]);
    e.git(&["merge", "-q", "--no-edit", "other"]); // clean thanks to merge=union

    let o = e.run(&["list"]);
    assert!(o.err.contains("duplicate ids #1, #2"), "{}", o.err);
    assert!(e.fails(&["add", "Blocked write"]).contains("tk check --fix"));
    assert!(e.fails(&["check"]).contains("problems"));
    let fix = e.ok(&["check", "--fix"]);
    assert!(fix.contains("Merged 2 copies of #1"), "{fix}");
    assert!(fix.contains("Renumbered #2 \"From main\" (created later) to #3"), "{fix}");
    let l = e.ok(&["list"]);
    assert!(l.contains("#2     open  From other branch") && l.contains("#3     open  From main"), "{l}");
    let b = e.ok(&["show", "B"]);
    assert!(b.contains("main note"), "{b}");
    // Each branch's block points at that branch's ticket.
    assert!(b.contains("Blocks:\n  #2  open  From other branch  [blocked by B]\n  #3  open  From main  [blocked by B]"), "{b}");
    assert!(e.ok(&["check"]).contains("No problems"));
    e.ok(&["add", "Writes work again"]);
}

#[test]
fn check_reports_broken_references_and_cycles() {
    let e = Env::new();
    e.ok(&["add", "A", "--code", "A"]);
    e.ok(&["add", "B", "--code", "B", "--blocked-by", "A"]);
    let t = e.jsonl().replace("\"relations\":[]", "\"relations\":[{\"created_at\":null,\"to\":1,\"type\":\"blocks\"},{\"created_at\":null,\"to\":9,\"type\":\"blocks\"}]");
    std::fs::write(e.dir.join(".tk/tickets.jsonl"), t).unwrap();
    let o = e.run(&["check"]);
    assert_eq!(o.code, 1);
    assert!(o.out.contains("#2 blocks #9, which does not exist"), "{}", o.out);
    assert!(o.out.contains("Blocking cycle"), "{}", o.out);
    let o = e.run(&["check", "--fix"]);
    assert!(o.out.contains("Removed #2 blocks #9"));
    assert_eq!(o.code, 1, "cycle still needs a person");
}

#[test]
fn concurrent_notes_all_succeed() {
    let e = Env::new();
    e.ok(&["add", "Shared"]);
    let children: Vec<_> = (0..12)
        .map(|i| {
            let mut c = e.cmd(&["note", "1", &format!("parallel {i}")]);
            c.stdout(Stdio::null()).stderr(Stdio::piped());
            c.spawn().unwrap()
        })
        .collect();
    for ch in children {
        let o = ch.wait_with_output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["show", "1", "--json"])).unwrap();
    assert_eq!(j["notes"].as_array().unwrap().len(), 12);
    assert_eq!(e.jsonl().matches("parallel").count(), 12);
}

#[test]
fn context_is_capped_and_silent_outside_a_project() {
    let e = Env::new();
    e.chain();
    e.ok(&["start", "A1"]);
    let c = e.ok(&["context"]);
    assert!(c.contains("In progress:\n#1  A1"), "{c}");
    assert!(c.contains("not installed"));
    let conv: String = (0..60).map(|i| format!("rule {i}\n")).collect();
    std::fs::write(e.dir.join(".tk/conventions.md"), conv).unwrap();
    let c = e.ok(&["context"]);
    assert_eq!(c.lines().count(), 40);
    assert!(c.trim_end().ends_with("Run tk context --full to see the rest."));
    assert!(e.ok(&["context", "--full"]).contains("rule 59"));
    let outside = std::env::temp_dir().join(format!("tk-outside-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    let o = e.run_in(&outside, &["context"], None, &[]);
    assert_eq!((o.code, o.out.as_str()), (0, ""));
    let o = e.run_in(&outside, &["list"], None, &[]);
    assert!(o.code == 1 && o.err.contains("tk init"));
}

#[test]
fn skill_install_and_version_warning() {
    let e = Env::new();
    let out = e.ok(&["skill", "install"]);
    assert!(out.contains("5 files"));
    let skill = e.dir.join("home/.claude/skills/tk/SKILL.md");
    let text = std::fs::read_to_string(&skill).unwrap();
    assert!(text.starts_with("---\nname: tk\ndescription:"));
    assert!(text.contains(&format!("tk-version: {}", env!("CARGO_PKG_VERSION"))));
    assert!(text.lines().count() <= 150);
    for f in ["planning.md", "briefs.md", "reports.md", "recovery.md"] {
        let t = std::fs::read_to_string(e.dir.join("home/.claude/skills/tk").join(f)).unwrap();
        assert!(t.lines().count() <= 200, "{f}");
    }
    assert!(!e.ok(&["context"]).contains("skill install"), "no warning when current");
    std::fs::write(&skill, text.replace(&format!("tk-version: {}", env!("CARGO_PKG_VERSION")), "tk-version: 0.0.1")).unwrap();
    assert!(e.ok(&["context"]).contains("from tk 0.0.1"));
    e.ok(&["skill", "install", "--project"]);
    assert!(e.dir.join(".claude/skills/tk/SKILL.md").exists());
    assert!(e.dir.join(".claude/agents/tk-planner.md").exists());
}

#[test]
fn planner_agent_installs_and_respects_own_copies() {
    let e = Env::new();
    e.ok(&["skill", "install"]);
    let agent = e.dir.join("home/.claude/agents/tk-planner.md");
    let text = std::fs::read_to_string(&agent).unwrap();
    assert!(text.starts_with("---\nname: tk-planner\ndescription:"));
    assert!(text.contains(&format!("tk-version: {}", env!("CARGO_PKG_VERSION"))));
    assert!(!text.contains("{{TK_VERSION}}"));
    assert!(text.contains(".tk/planning.md"));
    // An old tk-installed copy is replaced.
    std::fs::write(&agent, text.replace(env!("CARGO_PKG_VERSION"), "0.0.1")).unwrap();
    e.ok(&["skill", "install"]);
    assert!(std::fs::read_to_string(&agent).unwrap().contains(env!("CARGO_PKG_VERSION")));
    // A copy without the version line is the user's own and is kept.
    std::fs::write(&agent, "---\nname: tk-planner\n---\nmine\n").unwrap();
    assert!(e.ok(&["skill", "install"]).contains("your own copy"));
    assert_eq!(std::fs::read_to_string(&agent).unwrap(), "---\nname: tk-planner\n---\nmine\n");
}

#[test]
fn template_prints_the_brief_and_planning_skeleton() {
    let e = Env::new();
    let t = e.ok(&["template"]);
    assert!(t.contains("Done when:") && t.contains("Context budget:") && t.contains("Source:"));
    assert_eq!(e.ok(&["template", "brief"]), t);
    let p = e.ok(&["template", "planning"]);
    assert_eq!(p.matches("\n## ").count(), 8, "{p}");
    for h in ["Where the knowledge is", "What counts as delivered", "Order of authority", "## Output"] {
        assert!(p.contains(h));
    }
    assert_eq!(e.run(&["template", "nope"]).code, 1);
}

#[test]
fn every_command_is_fast_with_2000_tickets() {
    let e = Env::new();
    let mut text = String::new();
    for i in 1..=2000 {
        let rel = if i > 1 && i % 3 == 0 { format!("{{\"created_at\":null,\"to\":{},\"type\":\"blocks\"}}", i + 1) } else { String::new() };
        text.push_str(&format!(
            "{{\"body\":\"Done when: x\\nContext budget: y {i}\",\"closed_at\":null,\"code\":\"C{i}\",\"created_at\":\"2026-01-01T00:00:00.000Z\",\"id\":{i},\"kind\":\"slice\",\"milestone\":\"M{}\",\"notes\":[{{\"author\":\"agent\",\"body\":\"n\",\"created_at\":\"2026-01-01T00:00:00.000Z\",\"id\":1}}],\"parent_id\":null,\"project\":\"p\",\"relations\":[{rel}],\"status\":\"open\",\"title\":\"Ticket {i}\",\"updated_at\":\"2026-01-01T00:00:00.000Z\"}}\n",
            i % 10
        ));
    }
    std::fs::write(e.dir.join(".tk/tickets.jsonl"), text).unwrap();
    e.ok(&["list"]); // first run rebuilds the cache
    let budget = if cfg!(debug_assertions) { 1500 } else { 200 };
    for args in [
        vec!["list"], vec!["ready"], vec!["next"], vec!["context"], vec!["show", "C1500"], vec!["search", "Ticket 19"],
        vec!["tree"], vec!["note", "C7", "timing"], vec!["start", "C1"], vec!["block", "C10", "C20"], vec!["check"],
    ] {
        let t = std::time::Instant::now();
        e.ok(&args);
        let ms = t.elapsed().as_millis();
        assert!(ms < budget, "tk {args:?} took {ms} ms");
    }
}

fn http(port: u16, method: &str, path: &str, host: &str) -> (u16, String) {
    use std::io::Read;
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(s, "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status = out.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = out.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default();
    (status, body)
}

struct Server(std::process::Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn serve_shows_live_progress_read_only() {
    use std::io::BufRead;
    let e = Env::new();
    e.chain();
    e.ok(&["note", "B1", "Brief needs a context budget"]);
    let mut c = e.cmd(&["serve", "--port", "0", "--read-only"]);
    c.stdout(Stdio::piped()).stderr(Stdio::null());
    let mut server = Server(c.spawn().unwrap());
    let mut line = String::new();
    std::io::BufReader::new(server.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
    assert!(line.contains("(read-only)"), "{line}");
    let port: u16 = line.split("127.0.0.1:").nth(1).unwrap().split('/').next().unwrap().parse().unwrap();
    let host = format!("127.0.0.1:{port}");

    let (code, page) = http(port, "GET", "/", &host);
    assert_eq!(code, 200);
    assert!(page.contains("<title>tk</title>"));

    let state = |e: &Env| -> serde_json::Value {
        let _ = e;
        let (code, body) = http(port, "GET", "/api/state", &host);
        assert_eq!(code, 200, "{body}");
        serde_json::from_str(&body).unwrap()
    };
    let s = state(&e);
    assert_eq!(s["counts"]["total"], 6);
    assert_eq!(s["counts"]["ready"], 1);
    assert_eq!(s["counts"]["blocked"], 5);
    let b1 = s["tickets"].as_array().unwrap().iter().find(|t| t["code"] == "B1").unwrap();
    assert_eq!(b1["blocked_by"], serde_json::json!([1]));
    assert_eq!(b1["notes"], 1);
    assert!(b1.get("body").is_none(), "state stays small: no bodies");
    assert_eq!(s["activity"][0]["type"], "note");

    // Changes made with the CLI show up on the next request.
    e.ok(&["done", "A1"]);
    let s = state(&e);
    assert_eq!(s["counts"]["done"], 1);
    assert_eq!(s["counts"]["ready"], 1);
    assert_eq!(s["activity"][0]["type"], "done");

    let (code, body) = http(port, "GET", "/api/ticket/B1", &host);
    assert_eq!(code, 200);
    let t: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(t["notes"][0]["body"], "Brief needs a context budget");
    assert_eq!(t["blocks"], serde_json::json!([3, 4, 5, 6]));
    assert_eq!(http(port, "GET", "/api/ticket/Z9", &host).0, 404);

    // Read-only, and only for pages served from this address.
    assert_eq!(http(port, "POST", "/api/state", &host).0, 405);
    assert_eq!(http(port, "GET", "/api/state", "evil.example").0, 403);
    assert_eq!(http(port, "GET", "/api/state", &format!("localhost:{port}")).0, 200);
    assert_eq!(http(port, "GET", "/nope", &host).0, 404);
}

#[test]
fn serve_outside_a_project_names_the_fix() {
    let e = Env::new();
    let outside = std::env::temp_dir().join(format!("tk-serve-outside-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    let o = e.run_in(&outside, &["serve", "--port", "0"], None, &[]);
    assert_eq!(o.code, 1);
    assert!(o.err.contains("tk init"));
}

fn post(port: u16, headers: &[(&str, &str)], body: &str) -> (u16, serde_json::Value) {
    post_to(port, "/api/tickets", headers, body)
}

fn post_to(port: u16, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, serde_json::Value) {
    use std::io::Read;
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut req = format!("POST {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    write!(s, "{req}\r\n{body}").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status = out.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = out.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default();
    (status, serde_json::from_str(&body).unwrap_or(serde_json::Value::Null))
}

fn start_server(e: &Env, extra: &[&str]) -> (Server, u16, String) {
    use std::io::BufRead;
    let mut args = vec!["serve", "--port", "0"];
    args.extend_from_slice(extra);
    let mut c = e.cmd(&args);
    c.stdout(Stdio::piped()).stderr(Stdio::null());
    let mut server = Server(c.spawn().unwrap());
    let mut line = String::new();
    std::io::BufReader::new(server.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let port: u16 = line.split("127.0.0.1:").nth(1).unwrap().split('/').next().unwrap().parse().unwrap();
    (server, port, line)
}

#[test]
fn serve_edit_adds_tickets_from_its_own_page_only() {
    let e = Env::new();
    e.chain();
    let (_server, port, line) = start_server(&e, &[]);
    assert!(line.contains("editing allowed"), "{line}");
    let host = format!("127.0.0.1:{port}");
    let origin = format!("http://{host}");

    let (_, page) = http(port, "GET", "/", &host);
    let token = page.split("name=\"tk-token\" content=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
    assert_eq!(token.len(), 32);
    let (_, st) = http(port, "GET", "/api/state", &host);
    let st: serde_json::Value = serde_json::from_str(&st).unwrap();
    assert_eq!(st["edit"], true);
    assert!(st["brief_template"].as_str().unwrap().contains("Done when"));

    let good = [("Host", host.as_str()), ("Origin", origin.as_str()), ("Content-Type", "application/json"), ("X-TK-Token", token.as_str())];
    let body = r##"{"title":"Hen house lighting","code":"C3","parent":"","milestone":"M3","kind":"slice","blocked_by":["B1","#1"],"body":"Job: light the hen house.\r\nDone when: lights on a timer."}"##;
    let (code, v) = post(port, &good, body);
    assert_eq!(code, 201, "{v}");
    assert_eq!(v["name"], "C3");
    assert!(v["warning"].as_str().unwrap().contains("Context budget"));
    let shown = e.ok(&["show", "C3"]);
    assert!(shown.contains("Hen house lighting"), "{shown}");
    assert!(shown.contains("Done when: lights on a timer."), "{shown}");
    assert!(!shown.contains('\r'));
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["show", "C3", "--json"])).unwrap();
    assert_eq!(j["blocked_by"].as_array().unwrap().len(), 2, "{j}");
    assert_eq!(j["milestone"], "M3");

    // The same checks as tk add.
    let (code, v) = post(port, &good, r#"{"title":"Again","code":"c3"}"#);
    assert_eq!(code, 400);
    assert!(v["error"].as_str().unwrap().contains("already used"), "{v}");
    let (code, v) = post(port, &good, r#"{"title":"Lost","blocked_by":["Z9"]}"#);
    assert_eq!(code, 400, "{v}");
    let (code, _) = post(port, &good, r#"{"title":"  "}"#);
    assert_eq!(code, 400);
    let (code, _) = post(port, &good, "not json");
    assert_eq!(code, 400);

    // Requests another site could send are refused.
    let refused = |h: &[(&str, &str)], want: u16| {
        let (code, v) = post(port, h, r#"{"title":"Sneaky"}"#);
        assert_eq!(code, want, "{h:?} {v}");
    };
    refused(&[("Host", &host), ("Origin", "http://evil.example"), ("Content-Type", "application/json"), ("X-TK-Token", &token)], 403);
    refused(&[("Host", &host), ("Content-Type", "application/json"), ("X-TK-Token", &token)], 403);
    refused(&[("Host", &host), ("Origin", &origin), ("Content-Type", "application/json")], 403);
    refused(&[("Host", &host), ("Origin", &origin), ("Content-Type", "application/json"), ("X-TK-Token", "0123456789abcdef0123456789abcdef")], 403);
    refused(&[("Host", &host), ("Origin", &origin), ("Content-Type", "text/plain"), ("X-TK-Token", &token)], 415);
    refused(&[("Host", "evil.example"), ("Origin", &origin), ("Content-Type", "application/json"), ("X-TK-Token", &token)], 403);
    assert!(!e.ok(&["list", "--all", "--limit", "0"]).contains("Sneaky"));
}

#[test]
fn serve_read_only_refuses_writes() {
    let e = Env::new();
    e.chain();
    let (_server, port, _) = start_server(&e, &["--read-only"]);
    let host = format!("127.0.0.1:{port}");
    let origin = format!("http://{host}");
    let (_, page) = http(port, "GET", "/", &host);
    assert!(page.contains("name=\"tk-token\" content=\"\""));
    let (code, v) = post(port, &[("Host", &host), ("Origin", &origin), ("Content-Type", "application/json"), ("X-TK-Token", "")], r#"{"title":"Nope"}"#);
    assert_eq!(code, 405);
    assert!(v["error"].as_str().unwrap().contains("--read-only"));
}

#[test]
fn serve_changes_status_notes_and_fields_like_the_cli() {
    let e = Env::new();
    e.chain();
    let (_server, port, _) = start_server(&e, &[]);
    let host = format!("127.0.0.1:{port}");
    let origin = format!("http://{host}");
    let (_, page) = http(port, "GET", "/", &host);
    let token = page.split("name=\"tk-token\" content=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
    let h = [("Host", host.as_str()), ("Origin", origin.as_str()), ("Content-Type", "application/json"), ("X-TK-Token", token.as_str())];
    let json = |code: &str| -> serde_json::Value { serde_json::from_str(&e.ok(&["show", code, "--json"])).unwrap() };

    // Starting a blocked ticket is refused, as tk start does.
    let (code, v) = post_to(port, "/api/ticket/B1/status", &h, r#"{"status":"doing"}"#);
    assert_eq!(code, 400);
    assert!(v["error"].as_str().unwrap().contains("A1"), "{v}");
    // So is finishing one.
    let (code, v) = post_to(port, "/api/ticket/B1/status", &h, r#"{"status":"done"}"#);
    assert_eq!(code, 400);
    assert!(v["error"].as_str().unwrap().contains("waiting for A1"), "{v}");
    let (code, v) = post_to(port, "/api/ticket/A1/status", &h, r#"{"status":"doing"}"#);
    assert_eq!((code, v["before"].as_str()), (201, Some("open")), "{v}");
    let (code, _) = post_to(port, "/api/ticket/A1/status", &h, r#"{"status":"done"}"#);
    assert_eq!(code, 201);
    assert_eq!(json("A1")["status"], "done");
    assert!(json("A1")["closed_at"].is_string());
    assert!(e.ok(&["ready"]).contains("B1"));
    // Undo: back to the status it had.
    let (code, _) = post_to(port, "/api/ticket/A1/status", &h, r#"{"status":"doing"}"#);
    assert_eq!(code, 201);
    assert!(json("A1")["closed_at"].is_null());
    let (code, _) = post_to(port, "/api/ticket/A1/status", &h, r#"{"status":"paused"}"#);
    assert_eq!(code, 400);

    // Cancelling with a reason keeps it as a human note, whatever TK_AUTHOR the server has.
    let (code, _) = post_to(port, "/api/ticket/B5/status", &h, r#"{"status":"cancelled","note":"Old MacDonald sold the sheep."}"#);
    assert_eq!(code, 201);
    let b5 = json("B5");
    assert_eq!(b5["status"], "cancelled");
    assert_eq!(b5["notes"][0]["author"], "human");
    assert_eq!(b5["notes"][0]["body"], "Old MacDonald sold the sheep.");

    let (code, _) = post_to(port, "/api/ticket/B2/note", &h, r#"{"body":"Hay is low.\r\nOrder more."}"#);
    assert_eq!(code, 201);
    assert_eq!(json("B2")["notes"][0]["body"], "Hay is low.\nOrder more.");
    let (code, _) = post_to(port, "/api/ticket/B2/note", &h, r#"{"body":"   "}"#);
    assert_eq!(code, 400);

    // Edit: fields, clearing, and the full set of blockers.
    let (code, v) = post_to(port, "/api/ticket/B3/edit", &h,
        r#"{"title":"Weekly hay report","code":"B3","kind":"","milestone":"M2","parent":"B4","blocked_by":["A1"],"body":"Done when: report shows.\nContext budget: docs/hay.md."}"#);
    assert_eq!(code, 201, "{v}");
    assert_eq!(v["changed"], true);
    assert!(v["warning"].is_null());
    let b3 = json("B3");
    assert_eq!(b3["title"], "Weekly hay report");
    assert_eq!(b3["milestone"], "M2");
    assert!(b3["kind"].is_null());
    let blockers = e.ok(&["show", "B3"]);
    assert!(blockers.contains("Blocked by:\n  #1  A1  doing  Animal register\n\n"), "{blockers}");
    let (_, v) = post_to(port, "/api/ticket/B3/edit", &h, r#"{"title":"Weekly hay report"}"#);
    assert_eq!(v["changed"], false);
    let (code, _) = post_to(port, "/api/ticket/B3/edit", &h, r#"{"priority":"urgent"}"#);
    assert_eq!(code, 201);
    assert_eq!(json("B3")["priority"], "urgent");
    let (code, v) = post_to(port, "/api/ticket/B3/edit", &h, r#"{"priority":"soon"}"#);
    assert_eq!(code, 400, "{v}");
    // Refusals match the CLI: a taken code, a cycle, a parent loop.
    let (code, v) = post_to(port, "/api/ticket/B3/edit", &h, r#"{"code":"b1"}"#);
    assert_eq!(code, 400);
    assert!(v["error"].as_str().unwrap().contains("already used"), "{v}");
    let (code, v) = post_to(port, "/api/ticket/A1/edit", &h, r#"{"blocked_by":["B3"]}"#);
    assert_eq!(code, 400);
    assert!(v["error"].as_str().unwrap().contains("cycle"), "{v}");
    let (code, v) = post_to(port, "/api/ticket/B4/edit", &h, r#"{"parent":"B3"}"#);
    assert_eq!(code, 400);
    assert!(v["error"].as_str().unwrap().contains("sub-tickets"), "{v}");
    let (code, _) = post_to(port, "/api/ticket/Z9/edit", &h, r#"{"title":"x"}"#);
    assert_eq!(code, 400);

    // Writes to a ticket need the same three checks.
    let (code, _) = post_to(port, "/api/ticket/B2/note", &[("Host", &host), ("Origin", "http://evil.example"), ("Content-Type", "application/json"), ("X-TK-Token", &token)], r#"{"body":"x"}"#);
    assert_eq!(code, 403);
    let (code, _) = post_to(port, "/api/ticket/B2/status", &[("Host", &host), ("Origin", &origin), ("Content-Type", "application/json")], r#"{"status":"done"}"#);
    assert_eq!(code, 403);
    assert_eq!(json("B2")["status"], "open");
    e.ok(&["check"]);
}

#[test]
fn tickets_for_people_are_left_out_of_agent_work() {
    let e = Env::new();
    e.chain();
    // Sam draws the icons; B1 needs them.
    let o = e.ok(&["add", "Barn icons", "--code", "C4", "--assignee", "Sam", "--body", "Done when: icons in assets/.\nContext budget: none."]);
    assert!(o.contains("[for Sam]"), "{o}");
    e.ok(&["block", "C4", "B1"]);
    e.ok(&["add", "Hen house photo", "--code", "C5", "--assignee", "sam"]);

    // The agent's view: A1 only, with a pointer to people's work.
    let r = e.ok(&["ready"]);
    assert!(r.contains("A1") && !r.contains("Barn icons"), "{r}");
    assert!(r.contains("2 ready for people") && r.contains("Sam: C4, C5"), "{r}");
    let r = e.ok(&["ready", "--assignee", "sam"]);
    assert!(r.contains("C4") && r.contains("C5") && !r.contains("A1"), "{r}");
    assert!(e.ok(&["ready", "--assignee", "all"]).contains("A1"));
    assert!(e.ok(&["ready", "--assignee", "claude"]).contains("A1"));
    assert!(e.ok(&["next"]).starts_with("#1"));
    assert!(e.ok(&["next", "--assignee", "Sam"]).contains("Barn icons"));
    let l = e.ok(&["list", "--assignee", "Sam"]);
    assert_eq!(l.lines().count(), 2, "{l}");

    // Session context: people's tickets listed apart, so the agent can say what waits on them.
    let c = e.ok(&["context"]);
    assert!(c.contains("For people, not for you"), "{c}");
    assert!(c.lines().any(|l| l.contains("C4") && l.contains("[for Sam]")), "{c}");
    let cj: serde_json::Value = serde_json::from_str(&e.ok(&["context", "--json"])).unwrap();
    assert_eq!(cj["for_people"].as_array().unwrap().len(), 2);
    assert!(cj["ready"].as_array().unwrap().iter().all(|t| t["assignee"].is_null()));

    // An agent cannot start a person's ticket; a person can.
    let o = e.run_in(&e.dir, &["start", "C4"], None, &[("TK_AUTHOR", "agent")]);
    assert_eq!(o.code, 1);
    assert!(o.err.contains("assigned to Sam") && o.err.contains("--assignee claude"), "{}", o.err);
    e.ok(&["start", "C4"]);
    e.ok(&["done", "C4"]);
    assert!(!e.ok(&["show", "B1"]).contains("C4  done  Barn icons  [for Sam]  [blocked"), "done blockers stop blocking");

    // Handing back to the agent clears the field; "claude" is never stored.
    e.ok(&["edit", "C5", "--assignee", "Claude"]);
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["show", "C5", "--json"])).unwrap();
    assert!(j["assignee"].is_null());
    let jsonl = std::fs::read_to_string(e.dir.join(".tk/tickets.jsonl")).unwrap();
    assert_eq!(jsonl.matches("\"assignee\"").count(), 1, "only C4 keeps one: {jsonl}");
    assert!(jsonl.lines().next().unwrap().starts_with("{\"body\""), "unassigned lines are unchanged");
    assert!(e.ok(&["show", "C4"]).contains("for: Sam"));
    e.ok(&["check"]);
}

#[test]
fn next_follows_priority_then_follow_on_then_milestone_then_unblocking() {
    let e = Env::new();
    let quiet = |args: &[&str]| e.ok(args);
    quiet(&["add", "Fence", "--code", "F1", "--milestone", "M2"]);
    quiet(&["add", "Gate", "--code", "F2", "--milestone", "M2"]);
    quiet(&["add", "Paint gate", "--code", "F3", "--milestone", "M2", "--blocked-by", "F2"]);
    quiet(&["add", "Trough", "--code", "T1", "--milestone", "M1"]);

    // M2's first ticket is older, so M2 comes first; within it, F2 unblocks F3.
    let n = e.ok(&["next"]);
    assert!(n.starts_with("#2"), "{n}");
    assert!(n.contains("Next: F2 (milestone M2, unblocks 1)."), "{n}");
    let r = e.ok(&["ready"]);
    let order: Vec<&str> = r.lines().map(|l| l.split_whitespace().nth(1).unwrap()).collect();
    assert_eq!(order, ["F2", "F1", "T1"], "{r}");

    // Priority beats everything else, and shows in lists.
    let o = e.ok(&["edit", "T1", "--priority", "HIGH"]);
    assert!(o.contains("[high]"), "{o}");
    assert!(e.ok(&["next"]).contains("Next: T1 (high priority, milestone M1)."));
    assert!(e.fails(&["edit", "T1", "--priority", "soon"]).contains("Use urgent, high, normal or low"));
    assert!(e.ok(&["show", "T1"]).contains("priority: high"));
    assert_eq!(serde_json::from_str::<serde_json::Value>(&e.ok(&["show", "F1", "--json"])).unwrap()["priority"], "normal");

    // Normal is not stored, so tickets.jsonl lines without a priority stay as they were.
    e.ok(&["edit", "T1", "--priority", "normal"]);
    assert!(!e.jsonl().contains("priority"), "{}", e.jsonl());

    // Finishing F2 makes F3 the follow-on, ahead of the older F1.
    e.ok(&["start", "F2"]);
    e.ok(&["done", "F2"]);
    assert!(e.ok(&["next"]).contains("Next: F3 (follows on from F2, milestone M2)."));
}

#[test]
fn next_asks_the_user_when_nothing_separates_ready_tickets() {
    let e = Env::new();
    for t in ["Fence", "Gate", "Trough"] {
        e.ok(&["add", t, "--milestone", "M1"]);
    }
    e.ok(&["add", "Duck pond bug"]);
    let n = e.ok(&["next"]);
    assert!(n.contains("Choose: 4 tickets are equally ready"), "{n}");
    assert!(n.contains("Ask the user which to start, recommending #1"), "{n}");
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["next", "--json"])).unwrap();
    assert_eq!(j["choice"], "ask");
    assert_eq!(j["tied_with"].as_array().unwrap().len(), 3);
    assert!(e.ok(&["context"]).contains("Nothing separates #1, #2, #3, #4"));

    // A priority settles it.
    e.ok(&["edit", "3", "--priority", "high"]);
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["next", "--json"])).unwrap();
    assert_eq!((j["id"].as_i64(), j["choice"].as_str()), (Some(3), Some("clear")));
    assert!(!e.ok(&["context"]).contains("Nothing separates"));
}

#[test]
fn done_refuses_blocked_but_cancel_does_not() {
    let e = Env::new();
    e.chain();
    let err = e.fails(&["done", "B1"]);
    assert_eq!(err.trim(), "B1 is blocked by A1 (open). Run tk show A1, or tk unblock A1 B1 if the dependency is wrong.");
    // Through a blocked parent too.
    e.ok(&["add", "Child", "--code", "K1", "--parent", "B1"]);
    assert!(e.fails(&["done", "K1"]).contains("blocked by A1"));
    // A refused done adds no note.
    assert!(!e.fails(&["done", "B2", "--note", "finished"]).is_empty());
    assert!(!e.ok(&["show", "B2"]).contains("finished"));
    // Dropping blocked work is fine.
    assert!(e.ok(&["cancel", "B5"]).contains("cancelled"));
    e.ok(&["done", "A1"]);
    e.ok(&["done", "K1"]);
    assert!(e.ok(&["done", "B1"]).contains("done"));
}

#[test]
fn blocking_a_ticket_in_progress_warns_and_counts_it_blocked() {
    let e = Env::new();
    e.ok(&["add", "Fence", "--code", "F1"]);
    e.ok(&["add", "Gate", "--code", "G1"]);
    e.ok(&["start", "G1"]);
    let o = e.run(&["block", "F1", "G1"]);
    assert_eq!(o.code, 0, "{}", o.err);
    assert!(o.err.contains("G1 is already in progress. Stop work on it until F1 is done."), "{}", o.err);
    assert!(codes(&e.ok(&["list", "--status", "blocked"])).contains(&"G1".to_string()));
    assert!(e.ok(&["show", "G1"]).contains("status: doing (blocked)"));
    // Blocking an open ticket says nothing extra.
    e.ok(&["add", "Hinge", "--code", "H1"]);
    assert!(e.run(&["block", "F1", "H1"]).err.is_empty());
}

#[test]
fn reopening_a_blocker_names_work_built_on_it() {
    let e = Env::new();
    e.chain();
    e.ok(&["done", "A1"]);
    e.ok(&["done", "B1"]);
    e.ok(&["start", "B2"]);
    let o = e.run(&["reopen", "A1"]);
    assert_eq!(o.code, 0, "{}", o.err);
    assert!(o.err.contains("A1 is open again, but B1 (done) depends on it. Check B1 still holds, or run tk reopen B1."), "{}", o.err);
    // tk check reports finished work whose blockers are unfinished.
    let c = e.run(&["check"]);
    assert_eq!(c.code, 1);
    assert!(c.out.contains("B1 is done, but its blocker A1 is open. Run tk reopen B1, or tk done A1 if it is finished."), "{}", c.out);
    e.ok(&["done", "A1"]);
    e.ok(&["check"]);
}

#[test]
fn deadlocks_through_parents_are_refused() {
    let e = Env::new();
    e.ok(&["add", "Barn", "--code", "P"]);
    e.ok(&["add", "Roof", "--code", "C", "--parent", "P"]);
    // A sub-ticket blocking its parent, or a parent blocking its sub-ticket.
    let err = e.fails(&["block", "C", "P"]);
    assert!(err.contains("would wait on each other forever: C waits for C, which blocks its parent P."), "{err}");
    assert!(e.fails(&["block", "P", "C"]).contains("would wait on each other forever"));
    // A parent's blocker that waits on one of its sub-tickets.
    e.ok(&["add", "Paint", "--code", "X"]);
    e.ok(&["block", "X", "P"]);
    let err = e.fails(&["block", "C", "X"]);
    assert!(err.contains("forever: X waits for C, which blocks it; C waits for X, which blocks its parent P."), "{err}");
    assert!(err.contains("A sub-ticket waits for its parent's blockers, and a parent for its sub-tickets."), "{err}");
    // Through tk add and tk edit too.
    assert!(e.fails(&["add", "Door", "--parent", "P", "--blocked-by", "P"]).contains("forever"));
    e.ok(&["add", "Gate", "--code", "G"]);
    e.ok(&["add", "Latch", "--code", "L", "--blocked-by", "G"]);
    assert!(e.fails(&["edit", "G", "--parent", "L"]).contains("forever"));
    // Nothing was written by the refused changes.
    assert_eq!(codes(&e.ok(&["list", "--status", "ready"])), vec!["X", "G"]);
}

#[test]
fn check_reports_deadlocks_through_parents() {
    let e = Env::new();
    e.ok(&["add", "Barn", "--code", "P"]);
    e.ok(&["add", "Roof", "--code", "C", "--parent", "P"]);
    // C blocks its parent P, written past the CLI (as a git merge could).
    let t = e.jsonl().lines().map(|l| if l.contains("\"code\":\"C\"") { l.replace("\"relations\":[]", "\"relations\":[{\"created_at\":null,\"to\":1,\"type\":\"blocks\"}]") } else { l.to_string() }).collect::<Vec<_>>().join("\n") + "\n";
    std::fs::write(e.dir.join(".tk/tickets.jsonl"), t).unwrap();
    let o = e.run(&["check"]);
    assert_eq!(o.code, 1);
    assert!(o.out.contains("Tickets wait on each other forever: C waits for C, which blocks its parent P."), "{}", o.out);
    assert!(o.err.contains("1 problems need a person's choice; see the lines above."), "{}", o.err);
}

#[test]
fn a_done_ticket_cannot_gain_unfinished_blockers() {
    let e = Env::new();
    e.ok(&["add", "Fence", "--code", "A"]);
    e.ok(&["add", "Gate", "--code", "B"]);
    e.ok(&["done", "B"]);
    let err = e.fails(&["block", "A", "B"]);
    assert_eq!(err.trim(), "B is done, so it cannot wait for A now. Run tk reopen B first if it needs A.");
    // Nor through a blocked parent.
    e.ok(&["add", "Yard", "--code", "Y", "--blocked-by", "A"]);
    assert!(e.fails(&["edit", "B", "--parent", "Y"]).contains("B is done, so it cannot wait for A now."));
    // A finished blocker is fine.
    e.ok(&["done", "A"]);
    e.ok(&["block", "A", "B"]);
    e.ok(&["check"]);
}

#[test]
fn a_parent_is_finished_only_after_its_sub_tickets() {
    let e = Env::new();
    e.ok(&["add", "Coop", "--code", "G"]);
    e.ok(&["add", "Perches", "--code", "H", "--parent", "G"]);
    let err = e.fails(&["done", "G"]);
    assert_eq!(err.trim(), "G has 1 open sub-ticket: H. Finish or cancel it first (tk tree G).");
    // Cancelling the parent is still allowed, with a note.
    let o = e.run(&["cancel", "G"]);
    assert_eq!(o.code, 0);
    assert!(o.err.contains("G still has 1 open sub-ticket. Run tk tree G."), "{}", o.err);
    e.ok(&["reopen", "G"]);
    e.ok(&["cancel", "H"]);
    e.ok(&["done", "G"]);
    // A done parent takes no new open sub-ticket.
    let err = e.fails(&["add", "Nest boxes", "--parent", "G"]);
    assert_eq!(err.trim(), "G is done, so it cannot take an open sub-ticket. Run tk reopen G first, or pick another parent.");
    e.ok(&["add", "Nest boxes", "--code", "N"]);
    assert!(e.fails(&["edit", "N", "--parent", "G"]).contains("G is done"));
    // Reopening a sub-ticket of a done parent says so, and tk check reports it.
    let o = e.run(&["reopen", "H"]);
    assert!(o.err.contains("Its parent G is done. Run tk reopen G if it is no longer finished."), "{}", o.err);
    let o = e.run(&["check"]);
    assert!(o.out.contains("G is done, but its sub-ticket H is open. Run tk reopen G, or finish or cancel H."), "{}", o.out);
}

#[test]
fn moving_a_ticket_in_progress_under_a_blocked_parent_warns() {
    let e = Env::new();
    e.ok(&["add", "Dig", "--code", "K"]);
    e.ok(&["add", "Pond", "--code", "L", "--blocked-by", "K"]);
    e.ok(&["add", "Ducks", "--code", "J"]);
    e.ok(&["start", "J"]);
    let o = e.run(&["edit", "J", "--parent", "L"]);
    assert_eq!(o.code, 0, "{}", o.err);
    assert!(o.err.contains("J is already in progress. Stop work on it until K is done."), "{}", o.err);
    // Later edits that add no blocker say nothing.
    assert!(e.run(&["edit", "J", "--title", "Ducklings"]).err.is_empty());
}

#[test]
fn an_agent_cannot_close_a_persons_ticket() {
    let e = Env::new();
    e.ok(&["add", "Shear sheep", "--code", "S", "--assignee", "Sam"]);
    for cmd in ["done", "cancel"] {
        let o = e.run_in(&e.dir, &[cmd, "S"], None, &[("TK_AUTHOR", "agent")]);
        assert_eq!(o.code, 1, "{cmd}");
        assert!(o.err.contains("S is assigned to Sam, so it is theirs to do."), "{}", o.err);
    }
    assert!(e.ok(&["done", "S"]).contains("done"));
}

#[test]
fn cancelling_a_blocker_names_the_work_it_releases() {
    let e = Env::new();
    e.ok(&["add", "Buy seed", "--code", "E"]);
    e.ok(&["add", "Sow field", "--code", "F", "--blocked-by", "E"]);
    let o = e.run(&["cancel", "E"]);
    assert_eq!(o.code, 0);
    assert!(o.err.contains("E is cancelled, so F no longer waits for it. If F still needs that work, give it another blocker or cancel it."), "{}", o.err);
    assert!(codes(&e.ok(&["ready"])).contains(&"F".to_string()));
}

fn rusqlite_set_user_version(path: &Path, v: i64) {
    let c = rusqlite::Connection::open(path).unwrap();
    c.execute_batch(&format!("PRAGMA user_version={v};")).unwrap();
}

#[test]
fn tags_are_set_normalised_and_cleared() {
    let e = Env::new();
    e.ok(&["add", "Login fix", "--code", "L1", "--tag", "Auth, billing,auth"]);
    assert!(e.jsonl().contains("\"tags\":[\"auth\",\"billing\"]"), "{}", e.jsonl());
    e.ok(&["edit", "L1", "--tag", "auth"]);
    assert!(e.jsonl().contains("\"tags\":[\"auth\"]"));
    e.ok(&["edit", "L1", "--tag", ""]);
    assert!(!e.jsonl().contains("\"tags\""));
    let err = e.fails(&["add", "Bad", "--tag", "two words"]);
    assert_eq!(err.trim(), "Tag \"two words\" must not contain spaces or commas, or start with #. Try a tag such as auth.");
    assert!(e.fails(&["add", "Bad", "--tag", "#auth"]).contains("start with #"));
}

#[test]
fn tags_old_files_load_unchanged() {
    let e = Env::new();
    e.ok(&["add", "Old ticket", "--code", "O1"]);
    let before = e.jsonl();
    assert!(!before.contains("tags"));
    // A cache from before tags: force cache version 3, then read.
    rusqlite_set_user_version(&e.dir.join(".tk/tk.db"), 3);
    e.ok(&["list"]);
    assert_eq!(e.jsonl(), before);
}

#[test]
fn check_fix_unions_tags_of_the_same_ticket() {
    // Two copies of one ticket (same id and created_at) with different tags merge to the union.
    let e = Env::new();
    e.ok(&["add", "Shared", "--code", "S1", "--tag", "auth"]);
    let line = e.jsonl();
    let other = line.replace("\"tags\":[\"auth\"]", "\"tags\":[\"billing\"]");
    std::fs::write(e.dir.join(".tk/tickets.jsonl"), format!("{line}{other}")).unwrap();
    e.run(&["check", "--fix"]);
    assert!(e.jsonl().contains("\"tags\":[\"auth\",\"billing\"]"), "{}", e.jsonl());
}

#[test]
fn tags_filter_show_json_and_search() {
    let e = Env::new();
    e.ok(&["add", "Login fix", "--code", "L1", "--tag", "auth,billing"]);
    e.ok(&["add", "Invoice PDF", "--code", "I1", "--tag", "billing"]);
    e.ok(&["add", "Untagged", "--code", "U1"]);
    assert_eq!(codes(&e.ok(&["list", "--tag", "Auth"])), vec!["L1"]);
    assert_eq!(codes(&e.ok(&["ready", "--tag", "billing"])), vec!["L1", "I1"]);
    let n = e.ok(&["next", "--tag", "auth"]);
    assert!(n.contains("Login fix") && !n.contains("Invoice PDF"), "{n}");
    assert!(e.ok(&["show", "L1"]).contains("tags: auth, billing"));
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["show", "U1", "--json"])).unwrap();
    assert_eq!(j["tags"], serde_json::json!([]));
    assert_eq!(codes(&e.ok(&["search", "auth"])), vec!["L1"]);
}

/// A running tk serve and what a page request needs: port, host and the page's token.
struct Page {
    _server: Server,
    port: u16,
    host: String,
    origin: String,
    token: String,
}

impl Page {
    fn open(e: &Env, extra: &[&str]) -> Page {
        let (server, port, _) = start_server(e, extra);
        let host = format!("127.0.0.1:{port}");
        let (_, page) = http(port, "GET", "/", &host);
        let token = page.split("name=\"tk-token\" content=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        Page { _server: server, port, origin: format!("http://{host}"), host, token }
    }
    fn state(&self) -> serde_json::Value {
        let (code, body) = http(self.port, "GET", "/api/state", &self.host);
        assert_eq!(code, 200, "{body}");
        serde_json::from_str(&body).unwrap()
    }
    fn post(&self, path: &str, body: &str) -> (u16, serde_json::Value) {
        let h = [("Host", self.host.as_str()), ("Origin", self.origin.as_str()), ("Content-Type", "application/json"), ("X-TK-Token", self.token.as_str())];
        post_to(self.port, path, &h, body)
    }
}

#[test]
fn serve_reads_and_writes_tags() {
    let e = Env::new();
    let p = Page::open(&e, &[]);
    let (code, v) = p.post("/api/tickets", r#"{"title":"Login fix","tags":["Auth","billing"]}"#);
    assert_eq!(code, 201, "{v}");
    let id = v["id"].as_i64().unwrap();
    let st = p.state();
    let t = st["tickets"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone();
    assert_eq!(t["tags"], serde_json::json!(["auth", "billing"]));
    let (code, v) = p.post(&format!("/api/ticket/{id}/edit"), r#"{"tags":[]}"#);
    assert_eq!(code, 201, "{v}");
    let st = p.state();
    assert_eq!(st["tickets"][0]["tags"], serde_json::json!([]));
    let (code, v) = p.post("/api/tickets", r#"{"title":"Bad","tags":["two words"]}"#);
    assert_eq!(code, 400);
    assert!(v["error"].as_str().unwrap().contains("must not contain spaces"), "{v}");
}

#[test]
fn serve_refusals_are_read_by_the_client() {
    // A refused POST still gets its answer: the server reads the body before closing, so the
    // client does not see a connection reset.
    let e = Env::new();
    let p = Page::open(&e, &[]);
    let big = format!(r#"{{"title":"{}"}}"#, "x".repeat(200 * 1024));
    for _ in 0..20 {
        let h = [("Host", p.host.as_str()), ("Origin", "http://evil.example"), ("Content-Type", "application/json"), ("X-TK-Token", p.token.as_str())];
        let (code, _) = post_to(p.port, "/api/tickets", &h, &big);
        assert_eq!(code, 403);
    }
}

#[test]
fn views_round_trip_and_stay_out_of_git() {
    let e = Env::new();
    e.ok(&["add", "Fence", "--code", "F1"]);
    let jsonl = e.jsonl();
    let p = Page::open(&e, &[]);
    let st = p.state();
    assert_eq!(st["views"], serde_json::json!([]));
    assert_eq!(st["views_rev"], "");
    assert!(st["views_error"].is_null());
    let key = st["project_key"].as_str().unwrap();
    assert!(key.len() == 12 && key.chars().all(|c| c.is_ascii_hexdigit()), "{key}");
    let (code, v) = p.post("/api/views", r#"{"rev":"","views":[{"name":"Fieldwork view","statuses":["doing"],"group":"status"}]}"#);
    assert_eq!(code, 201, "{v}");
    let rev = v["rev"].as_str().unwrap().to_string();
    let st = p.state();
    assert_eq!(st["views"][0]["name"], "Fieldwork view");
    assert_eq!(st["views"][0]["milestone"], "");
    assert_eq!(st["views"][0]["statuses"], serde_json::json!(["doing"]));
    assert_eq!(st["views_rev"], rev);
    assert!(e.dir.join(".tk/views.json").exists());
    let gi = std::fs::read_to_string(e.dir.join(".gitignore")).unwrap();
    assert!(gi.lines().any(|l| l == ".tk/views.json"), "{gi}");
    assert_eq!(e.jsonl(), jsonl);
    assert!(!e.ok(&["context"]).contains("Fieldwork view"));
}

#[test]
fn views_save_refuses_a_stale_rev() {
    let e = Env::new();
    let p = Page::open(&e, &[]);
    let (code, _) = p.post("/api/views", r#"{"rev":"","views":[{"name":"First"}]}"#);
    assert_eq!(code, 201);
    let (code, v) = p.post("/api/views", r#"{"rev":"","views":[{"name":"Second"}]}"#);
    assert_eq!(code, 409);
    assert!(v["error"].as_str().unwrap().contains("another tab"), "{v}");
    assert_eq!(p.state()["views"][0]["name"], "First");
}

#[test]
fn views_reject_bad_lists() {
    let e = Env::new();
    let p = Page::open(&e, &[]);
    for bad in [
        r#"[{"name":"Mine"},{"name":"mine"}]"#,
        r#"[{"name":"All tickets"}]"#,
        r#"[{"name":"Weekly","group":"week"}]"#,
        r#"[{"name":"Later","statuses":["later"]}]"#,
        r#"[{"name":"  "}]"#,
    ] {
        let (code, v) = p.post("/api/views", &format!(r#"{{"rev":"","views":{bad}}}"#));
        assert_eq!(code, 400, "{bad}: {v}");
    }
    assert!(!e.dir.join(".tk/views.json").exists());
}

#[test]
fn views_unreadable_file_is_reported_not_overwritten() {
    let e = Env::new();
    e.ok(&["add", "Fence", "--code", "F1"]);
    std::fs::write(e.dir.join(".tk/views.json"), "{not json").unwrap();
    let p = Page::open(&e, &[]);
    let st = p.state();
    assert_eq!(st["tickets"].as_array().unwrap().len(), 1);
    assert_eq!(st["views"], serde_json::json!([]));
    assert!(st["views_error"].as_str().unwrap().contains("could not be read"), "{st}");
    let rev = st["views_rev"].as_str().unwrap();
    let (code, _) = p.post("/api/views", &format!(r#"{{"rev":"{rev}","views":[{{"name":"New"}}]}}"#));
    assert_eq!(code, 409);
    assert_eq!(std::fs::read_to_string(e.dir.join(".tk/views.json")).unwrap(), "{not json");
}

#[test]
fn views_are_refused_read_only() {
    let e = Env::new();
    let p = Page::open(&e, &["--read-only"]);
    let h = [("Host", p.host.as_str()), ("Origin", p.origin.as_str()), ("Content-Type", "application/json"), ("X-TK-Token", "")];
    let (code, _) = post_to(p.port, "/api/views", &h, r#"{"rev":"","views":[]}"#);
    assert_eq!(code, 405);
}

#[test]
fn init_ignores_views_file() {
    let e = Env::new();
    let gi = std::fs::read_to_string(e.dir.join(".gitignore")).unwrap();
    assert!(gi.lines().any(|l| l == ".tk/views.json"), "{gi}");
}

#[test]
fn worktree_uses_main_checkout_tickets() {
    let e = Env::new();
    e.ok(&["add", "Feed log", "--code", "B1"]);
    e.repo();
    let wt = e.worktree("b1", false);
    let copy = std::fs::read_to_string(wt.join(".tk/tickets.jsonl")).unwrap();
    e.ok(&["add", "Added after the worktree", "--code", "C1"]);
    assert!(e.in_wt(&wt, &["list"]).contains("C1"), "the worktree reads the main checkout's tickets");
    e.in_wt(&wt, &["note", "B1", "from the worktree"]);
    assert!(e.jsonl().contains("from the worktree"), "writes land in the main checkout");
    assert_eq!(std::fs::read_to_string(wt.join(".tk/tickets.jsonl")).unwrap(), copy, "the worktree's copy is never written");
    let main = std::fs::canonicalize(&e.dir).unwrap();
    assert!(e.in_wt(&wt, &["context"]).contains(&format!("Tickets: shared with the main checkout at {}.", main.display())));
    assert!(!e.ok(&["context"]).contains("shared with the main checkout"));
}

#[test]
fn worktree_inside_the_main_checkout_uses_main_tickets() {
    let e = Env::new();
    e.ok(&["add", "Feed log", "--code", "B1"]);
    e.repo();
    let wt = e.worktree("b1", true);
    let copy = std::fs::read_to_string(wt.join(".tk/tickets.jsonl")).unwrap();
    e.in_wt(&wt, &["note", "B1", "from inside"]);
    assert!(e.jsonl().contains("from inside"));
    assert_eq!(std::fs::read_to_string(wt.join(".tk/tickets.jsonl")).unwrap(), copy);
}

#[test]
fn worktree_shares_a_project_in_a_subfolder() {
    // The repository root has no .tk/; the project lives in app/.
    let e = Env::new();
    let repo = e.dir.join("repo");
    std::fs::create_dir_all(repo.join("app")).unwrap();
    e.run_in(&repo.join("app"), &["init", "--no-claude"], None, &[]);
    e.run_in(&repo.join("app"), &["add", "Feed log", "--code", "B1"], None, &[]);
    e.git_at(&repo, &["init", "-q", "-b", "main"]);
    e.git_at(&repo, &["add", "-A"]);
    e.git_at(&repo, &["commit", "-qm", "base"]);
    let wt = e.dir.join("repo-wt");
    e.git_at(&repo, &["worktree", "add", "-q", "-b", "tk/b1", wt.to_str().unwrap()]);
    // The project lives in app/ in both checkouts: the worktree uses the main checkout's app/.tk.
    let copy = std::fs::read_to_string(wt.join("app/.tk/tickets.jsonl")).unwrap();
    e.in_wt(&wt.join("app"), &["note", "B1", "shared"]);
    assert!(std::fs::read_to_string(repo.join("app/.tk/tickets.jsonl")).unwrap().contains("shared"));
    assert_eq!(std::fs::read_to_string(wt.join("app/.tk/tickets.jsonl")).unwrap(), copy);
    let main_app = std::fs::canonicalize(repo.join("app")).unwrap();
    // From a folder that exists only on the branch, tk walks up the main checkout to app/.tk.
    let only_here = wt.join("app/new-module");
    std::fs::create_dir_all(&only_here).unwrap();
    assert!(e.in_wt(&only_here, &["context"]).contains(&format!("Tickets: shared with the main checkout at {}.", main_app.display())));
}

#[test]
fn worktree_says_when_it_uses_its_own_tickets() {
    // A project folder that exists only on the branch: tk falls back to the worktree's copy,
    // and tk context says so, naming the branch the changes land on.
    let e = Env::new();
    e.repo_empty();
    let wt = e.worktree("x1", false);
    e.run_in(&wt, &["init", "--no-claude"], None, &[]);
    let out = e.in_wt(&wt, &["context"]);
    assert!(out.contains("Tickets: this worktree's own copy; changes land on branch tk/x1."), "{out}");
}

#[test]
fn review_sits_between_doing_and_done() {
    let e = Env::new();
    e.chain(); // A1 blocks B1
    assert!(e.fails(&["review", "A1"]).contains("A1 is open. Run tk start A1 first."));
    e.ok(&["start", "A1"]);
    let out = e.run_in(&e.dir, &["review", "A1", "--note", "-"], Some("built it; 12 tests"), &[]);
    assert_eq!(out.code, 0, "{}", out.err);
    assert!(out.out.contains("review"), "{}", out.out);
    assert!(e.ok(&["show", "A1"]).contains("built it; 12 tests"));
    assert!(e.ok(&["list"]).contains("review"), "the default list shows tickets in review");
    assert_eq!(codes(&e.ok(&["list", "--status", "review"])), vec!["A1"]);
    assert!(!e.ok(&["ready"]).contains("B1"), "B1 waits until A1 is done");
    e.ok(&["start", "A1"]); // review sends it back
    assert_eq!(codes(&e.ok(&["list", "--status", "doing"])), vec!["A1"]);
    e.ok(&["review", "A1"]);
    e.ok(&["done", "A1"]);
    assert!(e.ok(&["ready"]).contains("B1"));
    assert!(e.fails(&["review", "A1"]).contains("A1 is done. Run tk reopen A1 first."));
    e.ok(&["reopen", "A1"]);
    e.ok(&["start", "A1"]);
    e.ok(&["review", "A1"]);
    e.ok(&["reopen", "A1"]);
    assert_eq!(codes(&e.ok(&["list", "--status", "open"]))[0], "A1");
    assert!(e.fails(&["list", "--status", "nope"]).contains("Use open, doing, review, done, cancelled, blocked or ready."));
}

#[test]
fn reopen_warns_about_work_in_review() {
    let e = Env::new();
    e.chain(); // A1 blocks B1
    e.ok(&["start", "A1"]);
    e.ok(&["done", "A1"]);
    e.ok(&["start", "B1"]);
    e.ok(&["review", "B1"]);
    let o = e.run(&["reopen", "A1"]);
    assert!(o.err.contains("B1 (review)"), "{}", o.err);
}

#[test]
fn start_in_a_worktree_records_the_branch() {
    let e = Env::new();
    e.ok(&["add", "Feed log", "--code", "B1"]);
    e.repo();
    let wt = e.worktree("b1", false);
    e.in_wt(&wt, &["start", "B1"]);
    assert!(e.ok(&["show", "B1"]).contains("branch: tk/b1"));
    assert!(e.ok(&["show", "B1", "--json"]).contains("\"branch\": \"tk/b1\""));
    assert!(e.jsonl().contains("\"branch\":\"tk/b1\""), "{}", e.jsonl());
    e.in_wt(&wt, &["start", "B1"]); // the same branch may start it again
    e.in_wt(&wt, &["review", "B1"]);
    e.in_wt(&wt, &["start", "B1"]); // review sends it back to its own branch
    assert_eq!(codes(&e.ok(&["list", "--status", "doing"])), vec!["B1"]);
    assert!(e.fails(&["start", "B1"]).contains(
        "B1 is already in progress on branch tk/b1. Pick another ticket, or run tk reopen B1 if nobody is working on it."
    ));
    e.ok(&["reopen", "B1"]);
    assert!(!e.ok(&["show", "B1"]).contains("branch:"));
    assert!(e.ok(&["show", "B1", "--json"]).contains("\"branch\": null"));
}

#[test]
fn second_start_from_another_worktree_is_refused() {
    let e = Env::new();
    e.ok(&["add", "Feed log", "--code", "B1"]);
    e.ok(&["add", "Egg count", "--code", "C1"]);
    e.repo();
    let (b1, b2) = (e.worktree("b1", false), e.worktree("b2", false));
    e.in_wt(&b1, &["start", "B1"]);
    let o = e.run_in(&b2, &["start", "B1"], None, &[]);
    assert_eq!(o.code, 1);
    assert!(o.err.contains("on branch tk/b1"), "{}", o.err);
    e.ok(&["start", "C1"]); // main checkout: no branch recorded
    let o = e.run_in(&b2, &["start", "C1"], None, &[]);
    assert!(o.err.contains("C1 is already in progress. Pick another ticket, or run tk reopen C1 if nobody is working on it."), "{}", o.err);
    e.ok(&["start", "C1"]); // no branch on either side counts as the same
}

#[test]
fn simultaneous_starts_one_wins() {
    let e = Env::new();
    e.ok(&["add", "Feed log", "--code", "B1"]);
    e.repo();
    let (b1, b2) = (e.worktree("b1", false), e.worktree("b2", false));
    for _ in 0..8 {
        let codes: Vec<i32> = std::thread::scope(|s| {
            let h1 = s.spawn(|| e.run_in(&b1, &["start", "B1"], None, &[]).code);
            let h2 = s.spawn(|| e.run_in(&b2, &["start", "B1"], None, &[]).code);
            vec![h1.join().unwrap(), h2.join().unwrap()]
        });
        assert_eq!(codes.iter().filter(|c| **c == 0).count(), 1, "{codes:?}");
        e.ok(&["reopen", "B1"]);
    }
}

#[test]
fn detached_worktree_records_no_branch() {
    let e = Env::new();
    e.ok(&["add", "Feed log", "--code", "B1"]);
    e.repo();
    let wt = e.dir.with_file_name(format!("{}-wt-detached", e.dir.file_name().unwrap().to_string_lossy()));
    e.git(&["worktree", "add", "-q", "--detach", wt.to_str().unwrap()]);
    e.in_wt(&wt, &["start", "B1"]);
    assert!(!e.ok(&["show", "B1"]).contains("branch:"));
    assert_eq!(codes(&e.ok(&["list", "--status", "doing"])), vec!["B1"]);
}

#[test]
fn branch_field_keeps_old_lines_unchanged() {
    let e = Env::new();
    e.ok(&["add", "Old ticket", "--code", "O1"]);
    e.ok(&["start", "O1"]);
    let before = e.jsonl();
    assert!(!before.contains("branch"));
    // A real cache from before branches: no branch column, version 4.
    {
        let c = rusqlite::Connection::open(e.dir.join(".tk/tk.db")).unwrap();
        c.execute_batch("ALTER TABLE tickets DROP COLUMN branch; PRAGMA user_version=4;").unwrap();
    }
    e.ok(&["list"]);
    e.ok(&["start", "O1"]);
    assert_eq!(e.jsonl(), before);
}

#[test]
fn context_lists_in_review_with_branches() {
    let e = Env::new();
    e.ok(&["add", "Feed log", "--code", "B1"]);
    e.ok(&["add", "Egg count", "--code", "C1"]);
    e.repo();
    let (b1, c1) = (e.worktree("b1", false), e.worktree("c1", false));
    e.in_wt(&b1, &["start", "B1"]);
    e.in_wt(&c1, &["start", "C1"]);
    e.in_wt(&c1, &["review", "C1"]);
    let out = e.ok(&["context"]);
    let (doing, review) = out.split_once("In review:").expect(&out);
    assert!(doing.contains("B1") && doing.contains("on tk/b1"), "{out}");
    assert!(review.contains("C1") && review.contains("on tk/c1"), "{out}");
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["context", "--json"])).unwrap();
    assert_eq!(j["in_review"].as_array().unwrap().len(), 1);
    assert_eq!(j["in_review"][0]["branch"], "tk/c1");
    assert_eq!(j["in_progress"][0]["branch"], "tk/b1");
}

fn git_out(cwd: &Path, args: &[&str]) -> String {
    let o = Command::new("git").args(args).current_dir(cwd).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into()
}

#[test]
fn parallel_loop_never_touches_tickets_on_branches() {
    let e = Env::new();
    e.ok(&["add", "Feed log", "--code", "B1"]);
    e.ok(&["add", "Egg count", "--code", "C1"]);
    e.repo();
    // Two builders, each in its own worktree.
    let mut wts = Vec::new();
    for (code, name) in [("B1", "b1"), ("C1", "c1")] {
        let wt = e.worktree(name, false);
        e.in_wt(&wt, &["start", code]);
        std::fs::write(wt.join(format!("{name}.txt")), "built\n").unwrap();
        e.git_at(&wt, &["add", "-A"]);
        e.git_at(&wt, &["commit", "-qm", &format!("Build {code}")]);
        e.in_wt(&wt, &["review", code, "--note", "built"]);
        let changed = git_out(&wt, &["diff", "main", "--name-only"]);
        assert!(!changed.contains(".tk/"), "{name} changed tickets on its branch: {changed}");
        wts.push(wt);
    }
    // Merge one branch at a time: rebase onto main, fast-forward, done, commit the tickets.
    for ((code, name), wt) in [("B1", "b1"), ("C1", "c1")].into_iter().zip(&wts) {
        e.git_at(wt, &["rebase", "-q", "main"]);
        e.git(&["merge", "-q", "--ff-only", &format!("tk/{name}")]);
        e.ok(&["done", code]);
        e.git(&["commit", "-qm", &format!("tk: {code} done"), "--", ".tk/tickets.jsonl"]);
    }
    assert!(e.ok(&["check"]).contains("No problems"), "{}", e.ok(&["check"]));
    let all = e.ok(&["list", "--all"]);
    assert_eq!(codes(&e.ok(&["list", "--status", "done"])), vec!["B1", "C1"], "{all}");
    assert!(e.ok(&["show", "C1"]).contains("branch: tk/c1"));
    assert_eq!(git_out(&e.dir, &["status", "--porcelain"]), "", "main checkout is clean");
    assert!(e.dir.join("b1.txt").exists() && e.dir.join("c1.txt").exists());
}

#[test]
fn serve_state_has_review_and_branch() {
    let e = Env::new();
    e.ok(&["add", "Feed log", "--code", "B1"]);
    e.ok(&["add", "Egg count", "--code", "C1"]);
    e.repo();
    let wt = e.worktree("b1", false);
    e.in_wt(&wt, &["start", "B1"]);
    e.in_wt(&wt, &["review", "B1"]);
    let p = Page::open(&e, &[]);
    let st = p.state();
    let b1 = st["tickets"].as_array().unwrap().iter().find(|t| t["code"] == "B1").unwrap().clone();
    assert_eq!(b1["status"], "review");
    assert_eq!(b1["branch"], "tk/b1");
    assert_eq!(st["counts"]["review"], 1);
    let c1 = st["tickets"].as_array().unwrap().iter().find(|t| t["code"] == "C1").unwrap()["id"].clone();
    let (code, v) = p.post(&format!("/api/ticket/{c1}/status"), r#"{"status":"review"}"#);
    assert_eq!(code, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("C1 is open. Run tk start C1 first."), "{v}");
}

#[test]
fn views_written_before_review_show_it() {
    let e = Env::new();
    let raw = r#"{"version":1,"views":[{"name":"Left","statuses":["doing","ready"],"group":"milestone"},{"name":"Done","statuses":["done"],"group":"milestone"}]}"#;
    std::fs::write(e.dir.join(".tk/views.json"), raw).unwrap();
    let p = Page::open(&e, &[]);
    let st = p.state();
    assert_eq!(st["views"][0]["statuses"], serde_json::json!(["doing", "review", "ready"]));
    assert_eq!(st["views"][1]["statuses"], serde_json::json!(["done"]));
    assert_eq!(std::fs::read_to_string(e.dir.join(".tk/views.json")).unwrap(), raw);
    // A view may list review itself, and a view saved now that leaves review out keeps it out.
    let body = format!(
        r#"{{"rev":"{}","views":[{{"name":"Review","statuses":["review"],"group":"status"}},{{"name":"Building","statuses":["doing"],"group":"status"}}]}}"#,
        st["views_rev"].as_str().unwrap()
    );
    let (code, v) = p.post("/api/views", &body);
    assert_eq!(code, 201, "{v}");
    let st = p.state();
    assert_eq!(st["views"][0]["statuses"], serde_json::json!(["review"]));
    assert_eq!(st["views"][1]["statuses"], serde_json::json!(["doing"]));
}

#[test]
fn summaries_count_tickets_in_review() {
    let e = Env::new();
    e.chain(); // A1 blocks B1..
    e.ok(&["start", "A1"]);
    e.ok(&["review", "A1"]);
    assert!(e.ok(&["context"]).contains("tk: 0 in progress, 1 in review, 0 ready"), "{}", e.ok(&["context"]));
    assert!(e.ok(&["ready"]).contains("No ready tickets. 0 in progress, 1 in review,"), "{}", e.ok(&["ready"]));
    assert!(e.ok(&["next"]).contains("In review: A1."), "{}", e.ok(&["next"]));
}

#[test]
fn a_ticket_in_review_that_gains_a_blocker_is_named() {
    let e = Env::new();
    e.ok(&["add", "Feed log", "--code", "B1"]);
    e.ok(&["add", "Scale", "--code", "S1"]);
    e.ok(&["start", "B1"]);
    e.ok(&["review", "B1"]);
    let o = e.run(&["block", "S1", "B1"]);
    assert!(o.err.contains("B1 is in review. Don't merge it until S1 is done."), "{}", o.err);
}

#[test]
fn start_during_a_rebase_counts_as_the_same_branch() {
    let e = Env::new();
    e.ok(&["add", "Feed log", "--code", "B1"]);
    std::fs::write(e.dir.join("f.txt"), "base\n").unwrap();
    e.repo();
    let wt = e.worktree("b1", false);
    e.in_wt(&wt, &["start", "B1"]);
    std::fs::write(wt.join("f.txt"), "branch\n").unwrap();
    e.git_at(&wt, &["commit", "-qam", "branch"]);
    std::fs::write(e.dir.join("f.txt"), "main\n").unwrap();
    e.git(&["commit", "-qm", "main", "--", "f.txt"]);
    let o = Command::new("git").args(["rebase", "main"]).current_dir(&wt)
        .env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@e").env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@e")
        .output().unwrap();
    assert!(!o.status.success(), "the rebase should stop on the conflict");
    e.in_wt(&wt, &["start", "B1"]); // the fixer, mid-rebase on tk/b1
}

#[test]
fn skill_install_project_in_a_worktree_writes_the_worktree() {
    let e = Env::new();
    e.repo();
    let wt = e.worktree("b1", false);
    e.in_wt(&wt, &["skill", "install", "--project"]);
    assert!(wt.join(".claude/skills/tk/SKILL.md").exists());
    assert!(!e.dir.join(".claude/skills/tk/SKILL.md").exists());
}

#[test]
fn page_undo_can_restore_the_branch() {
    let e = Env::new();
    e.ok(&["add", "Feed log", "--code", "B1"]);
    e.repo();
    let wt = e.worktree("b1", false);
    e.in_wt(&wt, &["start", "B1"]);
    let p = Page::open(&e, &[]);
    let id = p.state()["tickets"][0]["id"].clone();
    let (code, v) = p.post(&format!("/api/ticket/{id}/status"), r#"{"status":"open"}"#);
    assert_eq!(code, 201, "{v}");
    assert_eq!(v["before_branch"], "tk/b1");
    let (code, v) = p.post(&format!("/api/ticket/{id}/status"), r#"{"status":"doing","branch":"tk/b1"}"#);
    assert_eq!(code, 201, "{v}");
    assert_eq!(p.state()["tickets"][0]["branch"], "tk/b1");
    e.in_wt(&wt, &["start", "B1"]); // the builder still holds it
}

#[test]
fn help_mentions_review_and_branches() {
    let e = Env::new();
    assert!(e.ok(&["list", "--help"]).contains("open, doing and in-review tickets"));
    assert!(e.ok(&["start", "--help"]).contains("records the worktree's branch"));
    assert!(e.ok(&["reopen", "--help"]).contains("frees the ticket"));
}
