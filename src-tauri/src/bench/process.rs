//! Lancement non interactif d'une CLI : sortie capturée, délai maximal,
//! annulation (l'arbre de processus entier est arrêté).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub code: Option<i32>,
    pub timed_out: bool,
    pub cancelled: bool,
}

fn is_script(program: &Path) -> bool {
    cfg!(windows)
        && program
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

/// Les `.cmd` passent par cmd.exe avec chemin et arguments en variables
/// d'environnement (même méthode que le terminal : espaces, `&`, guillemets).
fn build(program: &Path, args: &[String], cwd: &Path) -> Command {
    let mut c = if is_script(program) {
        let shell = std::env::var_os("COMSPEC")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("cmd.exe"));
        let mut c = Command::new(shell);
        c.args(["/d", "/v:on", "/c", "%PSAS_CMDLINE%"]);
        let mut line = String::from("\"!PSAS_PROG!\"");
        c.env("PSAS_PROG", program.as_os_str());
        for (i, a) in args.iter().enumerate() {
            line.push_str(&format!(" \"!PSAS_ARG{i}!\""));
            c.env(format!("PSAS_ARG{i}"), a.replace('"', "\"\""));
        }
        c.env("PSAS_CMDLINE", line);
        c
    } else {
        let mut c = Command::new(program);
        c.args(args);
        c
    };
    c.current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

fn kill_tree(pid: u32, child: &mut std::process::Child) {
    if cfg!(windows) {
        let mut k = Command::new("taskkill");
        k.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            k.creation_flags(0x0800_0000);
        }
        let _ = k.status();
    }
    let _ = child.kill();
}

fn drain(mut r: impl Read + Send + 'static) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = r.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    })
}

pub fn run(
    program: &Path,
    args: &[String],
    cwd: &Path,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<Output, String> {
    let mut child = build(program, args, cwd)
        .spawn()
        .map_err(|e| format!("Lancement de {} : {e}", program.display()))?;
    let pid = child.id();
    let out = child.stdout.take().map(drain);
    let err = child.stderr.take().map(drain);
    let start = Instant::now();
    let mut res = Output::default();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                res.code = status.code();
                break;
            }
            Ok(None) => {}
            Err(e) => return Err(e.to_string()),
        }
        if cancel.load(Ordering::SeqCst) {
            res.cancelled = true;
            kill_tree(pid, &mut child);
            let _ = child.wait();
            break;
        }
        if start.elapsed() >= timeout {
            res.timed_out = true;
            kill_tree(pid, &mut child);
            let _ = child.wait();
            break;
        }
        thread::sleep(Duration::from_millis(40));
    }
    res.stdout = out.and_then(|h| h.join().ok()).unwrap_or_default();
    res.stderr = err.and_then(|h| h.join().ok()).unwrap_or_default();
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn sleeper() -> (PathBuf, Vec<String>) {
        if cfg!(windows) {
            (
                PathBuf::from("ping"),
                vec!["-n".into(), "30".into(), "127.0.0.1".into()],
            )
        } else {
            (PathBuf::from("sleep"), vec!["30".into()])
        }
    }

    #[test]
    fn capture_la_sortie() {
        let (p, a) = if cfg!(windows) {
            (
                std::env::var_os("COMSPEC").map(PathBuf::from).unwrap(),
                vec!["/c".into(), "echo bonjour".into()],
            )
        } else {
            (PathBuf::from("echo"), vec!["bonjour".into()])
        };
        let cancel = AtomicBool::new(false);
        let o = run(
            &p,
            &a,
            &std::env::temp_dir(),
            Duration::from_secs(20),
            &cancel,
        )
        .unwrap();
        assert!(o.stdout.contains("bonjour"));
        assert_eq!(o.code, Some(0));
        assert!(!o.cancelled && !o.timed_out);
    }

    #[test]
    fn annulation_arrete_le_processus() {
        let (p, a) = sleeper();
        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = Arc::clone(&cancel);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            c2.store(true, Ordering::SeqCst);
        });
        let t = Instant::now();
        let o = run(
            &p,
            &a,
            &std::env::temp_dir(),
            Duration::from_secs(60),
            &cancel,
        )
        .unwrap();
        assert!(o.cancelled);
        assert!(t.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn delai_depasse() {
        let (p, a) = sleeper();
        let cancel = AtomicBool::new(false);
        let o = run(
            &p,
            &a,
            &std::env::temp_dir(),
            Duration::from_millis(200),
            &cancel,
        )
        .unwrap();
        assert!(o.timed_out);
    }
}
