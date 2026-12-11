use std::path::Path;
use std::process::Command;

/// Exécute `git -C <dir> <args>` ; retourne stdout (rogné) ou le stderr de git.
pub(crate) fn run(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Impossible de lancer git : {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("git a échoué ({})", out.status)
        } else {
            format!("git : {err}")
        })
    }
}

pub fn is_repo(path: &Path) -> bool {
    path.is_dir() && run(path, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|s| s == "true")
}

pub fn current_branch(path: &Path) -> Result<String, String> {
    let b = run(path, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if b == "HEAD" {
        return Err("Le dépôt est en HEAD détaché".to_string());
    }
    Ok(b)
}

pub fn worktree_add(repo: &Path, path: &Path, new_branch: &str, base: &str) -> Result<(), String> {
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

pub fn branch_delete(repo: &Path, branch: &str) -> Result<(), String> {
    run(repo, &["branch", "-D", branch]).map(|_| ())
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
