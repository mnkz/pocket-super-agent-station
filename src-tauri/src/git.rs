use serde::Serialize;
use std::path::Path;
use std::process::Command;

/// Exécute `git -C <dir> <args>` ; retourne stdout brut ou le stderr de git.
fn run_raw(dir: &Path, args: &[&str]) -> Result<String, String> {
    run_raw_env(dir, args, &[])
}

/// Comme `run_raw`, avec des variables d'environnement en plus.
fn run_raw_env(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args).envs(env.iter().copied());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Impossible de lancer git : {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("git a échoué ({})", out.status)
        } else {
            format!("git : {err}")
        })
    }
}

/// Exécute `git -C <dir> <args>` ; retourne stdout (rogné) ou le stderr de git.
pub(crate) fn run(dir: &Path, args: &[&str]) -> Result<String, String> {
    run_raw(dir, args).map(|s| s.trim().to_string())
}

pub fn is_repo(path: &Path) -> bool {
    path.is_dir() && run(path, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|s| s == "true")
}

/// Commits depuis `since_secs` (epoch) : (branche courante, branches d'agents
/// `psas/*` hors branche courante). Toute erreur git (pas un dépôt, dépôt vide) compte 0.
pub fn commit_counts(dir: &Path, since_secs: i64) -> (u64, u64) {
    let since = format!("--since={since_secs}");
    let count = |args: &[&str]| {
        let mut a = vec!["rev-list", "--count", since.as_str()];
        a.extend_from_slice(args);
        run(dir, &a).ok().and_then(|s| s.parse().ok()).unwrap_or(0)
    };
    (
        count(&["HEAD"]),
        count(&["--branches=psas/*", "--not", "HEAD"]),
    )
}

/// Garantit un dépôt git avec au moins un commit (`git init` si besoin, puis
/// commit initial vide). Les fichiers de l'utilisateur ne sont jamais commités :
/// le commit passe par un index temporaire vide. Identité passée en `-c`.
pub fn ensure_initial_commit(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("Dossier introuvable : {}", dir.display()));
    }
    if !is_repo(dir) {
        run(dir, &["init", "-q"])?;
    }
    if run(dir, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok() {
        return Ok(());
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let idx = std::env::temp_dir().join(format!("psas-init-{}-{nanos}", std::process::id()));
    let idx_s = idx.to_string_lossy().into_owned();
    let r = run_raw_env(
        dir,
        &[
            "-c",
            "user.name=PSAS",
            "-c",
            "user.email=psas@localhost",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Commit initial",
        ],
        &[("GIT_INDEX_FILE", idx_s.as_str())],
    );
    let _ = std::fs::remove_file(&idx);
    r.map(|_| ())
}

pub fn current_branch(path: &Path) -> Result<String, String> {
    ensure_initial_commit(path)?;
    let b = run(path, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if b == "HEAD" {
        return Err("Le dépôt est en HEAD détaché".to_string());
    }
    Ok(b)
}

pub fn worktree_add(repo: &Path, path: &Path, new_branch: &str, base: &str) -> Result<(), String> {
    ensure_initial_commit(repo)?;
    let p = path.to_string_lossy();
    run(repo, &["worktree", "add", "-b", new_branch, &p, base]).map(|_| ())
}

pub fn worktree_remove(repo: &Path, path: &Path, force: bool) -> Result<(), String> {
    let p = path.to_string_lossy();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&p);
    run(repo, &args).map(|_| ())
}

/// La branche locale existe-t-elle ? À n'appeler que sur un dépôt valide : un
/// échec de `rev-parse` signifie alors « branche absente ».
pub fn branch_exists(repo: &Path, branch: &str) -> bool {
    let r = format!("refs/heads/{branch}");
    run(repo, &["rev-parse", "--verify", "--quiet", &r]).is_ok()
}

pub fn branch_delete(repo: &Path, branch: &str) -> Result<(), String> {
    run(repo, &["branch", "-D", branch]).map(|_| ())
}

const MAX_PATCH: usize = 200_000;

#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffStats {
    pub files_changed: usize,
    pub insertions: usize,
    pub deletions: usize,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    pub path: String,
    pub status: FileStatus,
    pub insertions: usize,
    pub deletions: usize,
    pub patch: String,
    pub truncated: bool,
}

fn merge_base(dir: &Path, base: &str) -> Result<String, String> {
    run(dir, &["merge-base", base, "HEAD"])
}

/// Fichiers non suivis (non ignorés) avec leur contenu texte ; binaires ignorés.
fn untracked_texts(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let list = run_raw(dir, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let mut out = Vec::new();
    for p in list.split('\0').filter(|p| !p.is_empty()) {
        let Ok(bytes) = std::fs::read(dir.join(p)) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        // Fichier de consignes généré par la station : pas du travail de l'agent.
        if matches!(p, "AGENTS.md" | "GEMINI.md") && text.starts_with(crate::profiles::MARKER) {
            continue;
        }
        out.push((p.to_string(), text));
    }
    Ok(out)
}

pub fn diff_stats(dir: &Path, base: &str) -> Result<DiffStats, String> {
    let mb = merge_base(dir, base)?;
    let num = run_raw(dir, &["diff", "--numstat", "--no-renames", &mb])?;
    let mut st = DiffStats::default();
    for l in num.lines() {
        let mut it = l.splitn(3, '\t');
        let (Some(a), Some(d), Some(_)) = (it.next(), it.next(), it.next()) else {
            continue;
        };
        st.files_changed += 1;
        st.insertions += a.parse::<usize>().unwrap_or(0);
        st.deletions += d.parse::<usize>().unwrap_or(0);
    }
    for (_, text) in untracked_texts(dir)? {
        st.files_changed += 1;
        st.insertions += text.lines().count();
    }
    Ok(st)
}

fn truncate_patch(mut patch: String) -> (String, bool) {
    if patch.len() <= MAX_PATCH {
        return (patch, false);
    }
    let mut cut = MAX_PATCH;
    while !patch.is_char_boundary(cut) {
        cut -= 1;
    }
    patch.truncate(cut);
    (patch, true)
}

fn parse_section(sec: &str) -> Option<FileDiff> {
    let header = sec.lines().next()?;
    let mut status = FileStatus::Modified;
    let mut rename_to: Option<&str> = None;
    let mut plus: Option<&str> = None;
    let mut minus: Option<&str> = None;
    let (mut ins, mut del) = (0, 0);
    let mut in_hunk = false;
    for l in sec.lines().skip(1) {
        if in_hunk {
            if l.starts_with('+') {
                ins += 1;
            } else if l.starts_with('-') {
                del += 1;
            }
        } else if l.starts_with("@@") {
            in_hunk = true;
        } else if l.starts_with("new file mode") {
            status = FileStatus::Added;
        } else if l.starts_with("deleted file mode") {
            status = FileStatus::Deleted;
        } else if let Some(r) = l.strip_prefix("rename to ") {
            status = FileStatus::Renamed;
            rename_to = Some(r);
        } else if let Some(r) = l.strip_prefix("+++ b/") {
            plus = Some(r);
        } else if let Some(r) = l.strip_prefix("--- a/") {
            minus = Some(r);
        }
    }
    let path = rename_to
        .or(plus)
        .or(minus)
        .map(str::to_string)
        .or_else(|| {
            // Binaire sans ---/+++ : « a/X b/X ».
            let h = header.strip_prefix("a/")?;
            h.rsplit_once(" b/").map(|(_, p)| p.to_string())
        })?;
    let (patch, truncated) = truncate_patch(format!("diff --git {sec}"));
    Some(FileDiff {
        path,
        status,
        insertions: ins,
        deletions: del,
        patch,
        truncated,
    })
}

pub fn diff_files(dir: &Path, base: &str) -> Result<Vec<FileDiff>, String> {
    let mb = merge_base(dir, base)?;
    let raw = run_raw(
        dir,
        &[
            "-c",
            "core.quotepath=false",
            "diff",
            "-M",
            "--no-color",
            &mb,
        ],
    )?;
    let mut files: Vec<FileDiff> = Vec::new();
    if !raw.is_empty() {
        let body = raw.strip_prefix("diff --git ").unwrap_or(&raw);
        files.extend(body.split("\ndiff --git ").filter_map(parse_section));
    }
    for (path, text) in untracked_texts(dir)? {
        let n = text.lines().count();
        let mut patch = format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n"
        );
        if n > 0 {
            patch.push_str(&format!("@@ -0,0 +1,{n} @@\n"));
            for l in text.lines() {
                patch.push('+');
                patch.push_str(l);
                patch.push('\n');
            }
        }
        let (patch, truncated) = truncate_patch(patch);
        files.push(FileDiff {
            path,
            status: FileStatus::Added,
            insertions: n,
            deletions: 0,
            patch,
            truncated,
        });
    }
    Ok(files)
}

/// Fichiers touchés par le travail d'un worktree depuis sa merge-base avec
/// `base` : suivis (commités ou non) et non suivis, triés, sans doublon.
pub fn changed_files(dir: &Path, base: &str) -> Result<Vec<String>, String> {
    let mb = merge_base(dir, base)?;
    let raw = run_raw(
        dir,
        &[
            "-c",
            "core.quotepath=false",
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            &mb,
        ],
    )?;
    let mut out: Vec<String> = raw
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    out.extend(untracked_texts(dir)?.into_iter().map(|(p, _)| p));
    out.sort();
    out.dedup();
    Ok(out)
}

/// Fichiers modifiés sur la branche `base` depuis la merge-base du worktree.
pub fn base_changed_files(dir: &Path, base: &str) -> Result<Vec<String>, String> {
    let mb = merge_base(dir, base)?;
    let raw = run_raw(
        dir,
        &[
            "-c",
            "core.quotepath=false",
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            &mb,
            base,
        ],
    )?;
    Ok(raw
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect())
}

/// Commit « instantané » de l'état du worktree (suivis, modifiés et non
/// suivis), parent HEAD. Passe par un index temporaire : ni l'index ni les
/// fichiers du worktree ne bougent, et aucune branche n'est créée.
pub fn snapshot_commit(dir: &Path) -> Result<String, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let idx = std::env::temp_dir().join(format!("psas-idx-{}-{nanos}", std::process::id()));
    let idx_s = idx.to_string_lossy().into_owned();
    let env = [("GIT_INDEX_FILE", idx_s.as_str())];
    let result = (|| {
        run_raw_env(dir, &["read-tree", "HEAD"], &env)?;
        run_raw_env(dir, &["add", "-A"], &env)?;
        let tree = run_raw_env(dir, &["write-tree"], &env)?.trim().to_string();
        run_raw(
            dir,
            &[
                "-c",
                "user.name=psas",
                "-c",
                "user.email=psas@localhost",
                "-c",
                "commit.gpgsign=false",
                "commit-tree",
                &tree,
                "-p",
                "HEAD",
                "-m",
                "psas snapshot",
            ],
        )
        .map(|s| s.trim().to_string())
    })();
    let _ = std::fs::remove_file(&idx);
    result
}

/// Résultat d'une fusion à blanc de deux commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeCheck {
    Clean,
    /// Fichiers en conflit.
    Conflicts(Vec<String>),
    /// `git merge-tree --write-tree` indisponible (git < 2.38) ou en échec.
    Unsupported,
}

/// Essaie de fusionner `a` et `b` sans toucher à rien (`git merge-tree
/// --write-tree`, git >= 2.38) : code 0 = propre, 1 = conflits.
pub fn merge_check(dir: &Path, a: &str, b: &str) -> MergeCheck {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args([
        "merge-tree",
        "--write-tree",
        "--name-only",
        "--no-messages",
        a,
        b,
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(out) = cmd.output() else {
        return MergeCheck::Unsupported;
    };
    match out.status.code() {
        Some(0) => MergeCheck::Clean,
        Some(1) => {
            let text = String::from_utf8_lossy(&out.stdout);
            // 1re ligne : arbre résultant ; puis les fichiers en conflit, jusqu'à une ligne vide.
            let mut files: Vec<String> = text
                .lines()
                .skip(1)
                .take_while(|l| !l.is_empty())
                .map(str::to_string)
                .collect();
            files.sort();
            files.dedup();
            MergeCheck::Conflicts(files)
        }
        _ => MergeCheck::Unsupported,
    }
}

/// Le dépôt n'a aucun changement non commité sur des fichiers suivis (les
/// fichiers non suivis ne comptent pas).
pub fn is_clean(repo: &Path) -> Result<bool, String> {
    run(repo, &["status", "--porcelain", "--untracked-files=no"]).map(|s| s.is_empty())
}

/// Le worktree n'a rien d'à perdre : ni modification, ni fichier non suivi (hors
/// fichiers de consignes générés par la station et fichiers ignorés).
pub fn is_pristine(dir: &Path) -> Result<bool, String> {
    let out = run_raw(dir, &["status", "--porcelain"])?;
    Ok(out.lines().all(|l| {
        matches!(
            l.trim_end(),
            "?? AGENTS.md" | "?? GEMINI.md" | "?? CLAUDE.md"
        )
    }))
}

/// Branches locales déjà fusionnées dans la branche courante de `repo`.
pub fn merged_branches(repo: &Path) -> Result<Vec<String>, String> {
    run_raw(
        repo,
        &["branch", "--merged", "HEAD", "--format=%(refname:short)"],
    )
    .map(|s| {
        s.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    })
}

/// Supprime une branche seulement si elle est fusionnée (`git branch -d`).
pub fn branch_delete_merged(repo: &Path, branch: &str) -> Result<(), String> {
    run(repo, &["branch", "-d", branch]).map(|_| ())
}

/// Commite tout le travail en cours d'un worktree (suivi, modifié et nouveau),
/// sauf les fichiers de consignes générés par la station. Retourne `false` s'il
/// n'y avait rien à commiter.
pub fn commit_all(dir: &Path, message: &str) -> Result<bool, String> {
    // Fichiers de consignes générés, jamais suivis : à ne pas embarquer.
    let generated: Vec<&str> = ["AGENTS.md", "GEMINI.md"]
        .into_iter()
        .filter(|f| {
            std::fs::read_to_string(dir.join(f))
                .is_ok_and(|t| t.starts_with(crate::profiles::MARKER))
                && run(dir, &["ls-files", "--error-unmatch", f]).is_err()
        })
        .collect();
    run(dir, &["add", "-A"])?;
    for f in generated {
        run(dir, &["reset", "-q", "--", f])?;
    }
    if run(dir, &["diff", "--cached", "--name-only"])?.is_empty() {
        return Ok(false);
    }
    run(dir, &["commit", "-q", "-m", message]).map(|_| true)
}

/// Commite seulement `paths` (relatifs à `dir`). Retourne `false` s'il n'y avait
/// rien à commiter dans ces chemins.
pub fn commit_paths(dir: &Path, paths: &[&str], message: &str) -> Result<bool, String> {
    let mut add = vec!["add", "--"];
    add.extend_from_slice(paths);
    run(dir, &add)?;
    let mut staged = vec!["diff", "--cached", "--name-only", "--"];
    staged.extend_from_slice(paths);
    if run(dir, &staged)?.is_empty() {
        return Ok(false);
    }
    let mut commit = vec!["commit", "-q", "-m", message, "--"];
    commit.extend_from_slice(paths);
    run(dir, &commit).map(|_| true)
}

/// Fusionne `branch` dans la branche courante de `repo`, toujours avec un
/// commit de fusion (`--no-ff`). En cas d'échec la fusion est annulée.
pub fn merge_branch(repo: &Path, branch: &str, message: &str) -> Result<(), String> {
    run(repo, &["merge", "--no-ff", "-m", message, branch])
        .map(|_| ())
        .inspect_err(|_| {
            let _ = run(repo, &["merge", "--abort"]);
        })
}

#[cfg(test)]
pub mod test_util {
    use super::run;
    use std::path::PathBuf;

    /// Dépôt temporaire avec un commit.
    pub fn temp_repo(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("psas-git-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        run(&d, &["init", "-q"]).unwrap();
        std::fs::write(d.join("a.txt"), "a").unwrap();
        run(&d, &["add", "."]).unwrap();
        run(
            &d,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        )
        .unwrap();
        d
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::temp_repo;
    use super::*;

    fn commit(d: &Path, msg: &str) {
        run(d, &["add", "."]).unwrap();
        run(
            d,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                msg,
            ],
        )
        .unwrap();
    }

    fn worktree_sur_depot_vide(init: bool) {
        let d = std::env::temp_dir().join(format!("psas-git-vide{init}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        if init {
            run(&d, &["init", "-q"]).unwrap();
        }
        std::fs::write(d.join("u.txt"), "u").unwrap();
        let base = current_branch(&d).unwrap();
        let wt = d.with_extension("wt");
        let _ = std::fs::remove_dir_all(&wt);
        worktree_add(&d, &wt, "psas/x", &base).unwrap();
        assert!(wt.is_dir());
        // Les fichiers de l'utilisateur ne sont pas commités.
        assert!(!wt.join("u.txt").exists());
        assert_eq!(diff_stats(&wt, &base).unwrap().files_changed, 0);
        let _ = std::fs::remove_dir_all(&wt);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn worktree_sur_dossier_vide() {
        worktree_sur_depot_vide(false);
    }

    #[test]
    fn worktree_sur_depot_sans_commit() {
        worktree_sur_depot_vide(true);
    }

    #[test]
    fn diff_commite_non_commite_et_non_suivi() {
        let d = temp_repo("diff");
        let base = current_branch(&d).unwrap();
        assert_eq!(diff_stats(&d, &base).unwrap(), DiffStats::default());
        assert!(diff_files(&d, &base).unwrap().is_empty());

        run(&d, &["checkout", "-q", "-b", "feat"]).unwrap();
        std::fs::write(d.join("a.txt"), "a\nb\n").unwrap();
        commit(&d, "modif");
        std::fs::write(d.join("a.txt"), "a\nb\nc\n").unwrap();
        std::fs::write(d.join("new.txt"), "x\ny\n").unwrap();
        std::fs::write(d.join("bin.dat"), [0u8, 1, 2]).unwrap();

        let st = diff_stats(&d, &base).unwrap();
        assert_eq!(
            st,
            DiffStats {
                files_changed: 2,
                insertions: 5,
                deletions: 1
            }
        );
        let files = diff_files(&d, &base).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "a.txt");
        assert_eq!(files[0].status, FileStatus::Modified);
        assert_eq!((files[0].insertions, files[0].deletions), (3, 1));
        assert!(files[0].patch.starts_with("diff --git a/a.txt b/a.txt"));
        assert!(files[0].patch.contains("+c"));
        assert_eq!(files[1].path, "new.txt");
        assert_eq!(files[1].status, FileStatus::Added);
        assert_eq!(files[1].insertions, 2);
        assert!(files[1].patch.contains("+y"));
        assert!(!files[1].truncated);
    }

    #[test]
    fn diff_suppression_et_troncature() {
        let d = temp_repo("diff2");
        let base = current_branch(&d).unwrap();
        run(&d, &["checkout", "-q", "-b", "feat"]).unwrap();
        std::fs::remove_file(d.join("a.txt")).unwrap();
        std::fs::write(d.join("big.txt"), "z".repeat(300_000)).unwrap();
        let files = diff_files(&d, &base).unwrap();
        assert_eq!(files[0].path, "a.txt");
        assert_eq!(files[0].status, FileStatus::Deleted);
        assert_eq!(files[0].deletions, 1);
        assert!(files[1].truncated);
        assert!(files[1].patch.len() <= MAX_PATCH);
    }
}
