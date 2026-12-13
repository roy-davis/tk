//! Reads git's own files to tell whether a folder is in a linked worktree. tk never runs git.

use std::fs;
use std::path::{Path, PathBuf};

/// A linked worktree: the main checkout it belongs to, and the branch it has checked out
/// (None on a detached HEAD).
pub struct Worktree {
    /// The worktree's top folder (the one holding its `.git` file).
    pub top: PathBuf,
    pub main: PathBuf,
    pub branch: Option<String>,
}

/// Some when `cwd` is inside a linked worktree, None in a main checkout, outside git, or
/// whenever git's files are not as expected.
pub fn linked_worktree(cwd: &Path) -> Option<Worktree> {
    let mut cur = cwd.to_path_buf();
    let dotgit = loop {
        let cand = cur.join(".git");
        if cand.exists() {
            break cand;
        }
        if !cur.pop() {
            return None;
        }
    };
    if dotgit.is_dir() {
        return None; // a main checkout
    }
    let text = fs::read_to_string(&dotgit).ok()?;
    let gitdir = text.lines().find_map(|l| l.strip_prefix("gitdir:")).map(str::trim)?;
    let gitdir = cur.join(gitdir); // join keeps an absolute path as it is
    let common = fs::read_to_string(gitdir.join("commondir")).ok()?;
    let common = fs::canonicalize(gitdir.join(common.trim())).ok()?;
    let main = common.parent()?.to_path_buf();
    let head = fs::read_to_string(gitdir.join("HEAD")).ok()?;
    // During a rebase HEAD is detached; the branch being rebased is named in head-name.
    let branch = head.trim().strip_prefix("ref: refs/heads/").map(str::to_string).or_else(|| {
        ["rebase-merge", "rebase-apply"].iter().find_map(|d| {
            let n = fs::read_to_string(gitdir.join(d).join("head-name")).ok()?;
            n.trim().strip_prefix("refs/heads/").map(str::to_string)
        })
    });
    Some(Worktree { top: cur, main, branch })
}
