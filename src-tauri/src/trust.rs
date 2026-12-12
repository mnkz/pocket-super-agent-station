//! Écran de confiance des CLI (« Do you trust this folder ? »).
//!
//! Chaque agent travaille dans une nouvelle worktree : la CLI y affiche un écran
//! de confiance dont le choix par défaut ferme la session. `Watch` est une
//! machine à états pure : elle lit le début de la sortie, reconnaît l'écran
//! d'après les motifs de l'adaptateur (`[trust]`), dit quelles touches envoyer et
//! retient les saisies de l'app (brief, chat, retours de revue) tant que la CLI
//! n'est pas prête. Jamais d'écriture dans la config de la CLI.

use crate::adapters::Trust;

/// Octets de sortie gardés pour la reconnaissance (fin du flux brut).
const TAIL_CAP: usize = 16 * 1024;
/// Sortie qui suffit à conclure qu'aucun écran ne viendra.
const MAX_WATCH_BYTES: usize = 64 * 1024;
/// Délai maximal entre l'envoi des touches et la fin de l'attente.
const ACCEPT_CAP_MS: i64 = 15_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Début de session : on cherche l'écran.
    Watching,
    /// Écran vu, rien n'a été envoyé : l'utilisateur doit décider.
    Waiting,
    /// Touches envoyées : on attend que la CLI se calme.
    Accepting,
    /// Prête : les saisies retenues sont parties, plus rien n'est retenu.
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// L'écran est affiché et l'app n'a pas le droit de l'accepter.
    Needed,
    /// Écran accepté (`auto` : par le réglage du projet, sinon par l'utilisateur).
    Accepted { auto: bool },
    /// La CLI est prête ; `flushed` saisies retenues viennent d'être envoyées.
    Ready { flushed: usize },
}

/// Ce que l'appelant doit faire après un appel.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Out {
    /// Touches à envoyer, dans l'ordre, séparées par `key_delay_ms`.
    pub keys: Vec<String>,
    /// Saisies retenues à écrire maintenant, dans l'ordre.
    pub flush: Vec<String>,
    pub events: Vec<Event>,
}

pub struct Watch {
    detect: Vec<String>,
    accept: Vec<String>,
    pub key_delay_ms: u64,
    settle_ms: i64,
    window_ms: i64,
    auto: bool,
    state: State,
    raw_tail: String,
    bytes: usize,
    started: i64,
    last_out: i64,
    accepted_at: i64,
    queue: Vec<String>,
}

/// Forme comparable : sans ANSI, sans espaces, en minuscules.
pub fn normalize(s: &str) -> String {
    crate::mission::strip_ansi(s)
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Vrai si `text` (sortie brute) contient l'un des motifs de l'écran de confiance.
pub fn screen_matches(patterns: &[String], text: &str) -> bool {
    let n = normalize(text);
    patterns.iter().any(|p| !p.is_empty() && n.contains(p))
}

impl Watch {
    pub fn new(cfg: &Trust, auto: bool, now: i64) -> Watch {
        Watch {
            detect: cfg
                .detect
                .iter()
                .map(|d| normalize(d))
                .filter(|d| !d.is_empty())
                .collect(),
            accept: cfg.accept.clone(),
            key_delay_ms: cfg.key_delay_ms,
            settle_ms: cfg.settle_ms as i64,
            window_ms: cfg.window_ms as i64,
            auto,
            state: State::Watching,
            raw_tail: String::new(),
            bytes: 0,
            started: now,
            last_out: now,
            accepted_at: 0,
            queue: Vec::new(),
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn is_waiting(&self) -> bool {
        self.state == State::Waiting
    }

    /// Retient une saisie de l'app tant que la CLI n'est pas prête ; renvoie
    /// vrai si elle est retenue (à ne pas écrire).
    pub fn hold(&mut self, data: &str) -> bool {
        if self.state == State::Ready {
            return false;
        }
        self.queue.push(data.to_string());
        true
    }

    #[cfg(test)]
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Nouvelle sortie du terminal.
    pub fn feed(&mut self, text: &str, now: i64) -> Out {
        self.last_out = now;
        self.bytes += text.len();
        let mut out = Out::default();
        if self.state != State::Watching {
            return out;
        }
        self.raw_tail.push_str(text);
        if self.raw_tail.len() > TAIL_CAP {
            let mut cut = self.raw_tail.len() - TAIL_CAP;
            while !self.raw_tail.is_char_boundary(cut) {
                cut += 1;
            }
            self.raw_tail.drain(..cut);
        }
        if screen_matches(&self.detect, &self.raw_tail) {
            self.raw_tail.clear();
            if self.auto {
                self.begin_accept(now, &mut out);
                out.events.push(Event::Accepted { auto: true });
            } else {
                self.state = State::Waiting;
                out.events.push(Event::Needed);
            }
        } else if self.bytes >= MAX_WATCH_BYTES {
            self.make_ready(&mut out);
        }
        out
    }

    /// Horloge : fin de surveillance sans écran, ou fin d'attente après acceptation.
    pub fn tick(&mut self, now: i64) -> Out {
        let mut out = Out::default();
        match self.state {
            State::Watching => {
                let quiet = self.bytes > 0 && now - self.last_out >= self.settle_ms;
                if quiet || now - self.started >= self.window_ms {
                    self.make_ready(&mut out);
                }
            }
            State::Accepting => {
                if now - self.last_out >= self.settle_ms || now - self.accepted_at >= ACCEPT_CAP_MS
                {
                    self.make_ready(&mut out);
                }
            }
            State::Waiting | State::Ready => {}
        }
        out
    }

    /// Bouton « Faire confiance au dépôt » : envoie les touches si l'écran attend.
    pub fn user_accept(&mut self, now: i64) -> Out {
        let mut out = Out::default();
        if self.state == State::Waiting {
            self.begin_accept(now, &mut out);
            out.events.push(Event::Accepted { auto: false });
        }
        out
    }

    /// Saisie de l'utilisateur dans le terminal : Entrée tranche l'écran.
    pub fn user_input(&mut self, data: &str, now: i64) -> Out {
        let mut out = Out::default();
        if self.state == State::Waiting && data.contains(['\r', '\n']) {
            self.state = State::Accepting;
            self.accepted_at = now;
            self.last_out = now;
            out.events.push(Event::Accepted { auto: false });
        }
        out
    }

    fn begin_accept(&mut self, now: i64, out: &mut Out) {
        self.state = State::Accepting;
        self.accepted_at = now;
        self.last_out = now;
        out.keys = self.accept.clone();
    }

    fn make_ready(&mut self, out: &mut Out) {
        self.state = State::Ready;
        out.flush = std::mem::take(&mut self.queue);
        out.events.push(Event::Ready {
            flushed: out.flush.len(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Trust {
        Trust {
            detect: vec!["Is this a project you created or one you trust".into()],
            accept: vec!["\u{1b}[B".into(), "\r".into()],
            key_delay_ms: 10,
            settle_ms: 1500,
            window_ms: 8000,
        }
    }

    // Écran de Claude Code tel que relevé, avec couleurs, déplacements de curseur
    // à la place des espaces et un flèche de sélection.
    const SCREEN: &str = "\u{1b}[?25l\u{1b}[1mAccessing workspace:\u{1b}[22m\r\n\u{1b}[1C\u{1b}[36mD:\\w\u{1b}[39m\r\n\r\nQuick\u{1b}[1Csafety\u{1b}[1Ccheck: Is\u{1b}[1Cthis\u{1b}[1Ca\u{1b}[1Cproject\u{1b}[1Cyou\u{1b}[1Ccreated\u{1b}[1Cor\u{1b}[1Cone\u{1b}[1Cyou\u{1b}[1Ctrust?\r\n\u{1b}[34m❯ 1. No, exit\u{1b}[39m\r\n  2. Yes, I trust this folder\r\n";

    #[test]
    fn reconnait_l_ecran_malgre_ansi_et_espaces() {
        assert!(screen_matches(
            &[normalize("Is this a project you created or one you trust")],
            SCREEN
        ));
        assert!(!screen_matches(
            &[normalize("Is this a project you created or one you trust")],
            "Welcome back! ? for shortcuts"
        ));
    }

    #[test]
    fn reconnait_un_ecran_coupe_entre_deux_morceaux() {
        let mut w = Watch::new(&cfg(), false, 0);
        let (a, b) = SCREEN.split_at(SCREEN.len() / 2);
        assert!(w.feed(a, 10).events.is_empty());
        let out = w.feed(b, 20);
        assert_eq!(out.events, vec![Event::Needed]);
        assert!(w.is_waiting());
    }

    #[test]
    fn sans_reglage_attend_et_retient_le_brief() {
        let mut w = Watch::new(&cfg(), false, 0);
        let out = w.feed(SCREEN, 100);
        assert_eq!(out.events, vec![Event::Needed]);
        assert!(out.keys.is_empty());
        assert!(w.hold("brief\r"));
        assert_eq!(w.queued(), 1);
        // Le temps passe : rien ne part tant que l'utilisateur n'a pas décidé.
        assert_eq!(w.tick(60_000), Out::default());
        assert!(w.hold("autre\r"));
        // Bouton : touches envoyées, brief encore retenu.
        let out = w.user_accept(1000);
        assert_eq!(out.keys, vec!["\u{1b}[B".to_string(), "\r".to_string()]);
        assert_eq!(out.events, vec![Event::Accepted { auto: false }]);
        assert!(out.flush.is_empty());
        assert!(w.tick(1500).flush.is_empty());
        // La CLI redessine, puis se calme : le brief part, dans l'ordre.
        w.feed("\u{1b}[2Jwelcome", 2000);
        assert!(w.tick(3000).flush.is_empty());
        let out = w.tick(3500);
        assert_eq!(
            out.flush,
            vec!["brief\r".to_string(), "autre\r".to_string()]
        );
        assert_eq!(out.events, vec![Event::Ready { flushed: 2 }]);
        assert!(!w.hold("direct"));
    }

    #[test]
    fn avec_le_reglage_accepte_seul() {
        let mut w = Watch::new(&cfg(), true, 0);
        w.hold("brief\r");
        let out = w.feed(SCREEN, 100);
        assert_eq!(out.keys, vec!["\u{1b}[B".to_string(), "\r".to_string()]);
        assert_eq!(out.events, vec![Event::Accepted { auto: true }]);
        assert_eq!(w.state(), State::Accepting);
        // Une nouvelle détection n'a pas lieu (écran qui se redessine).
        assert!(w.feed(SCREEN, 200).keys.is_empty());
        assert_eq!(w.tick(1000), Out::default());
        let out = w.tick(1700);
        assert_eq!(out.flush, vec!["brief\r".to_string()]);
        assert_eq!(w.state(), State::Ready);
    }

    #[test]
    fn sans_ecran_le_brief_part_apres_le_calme() {
        let mut w = Watch::new(&cfg(), false, 0);
        assert!(w.hold("brief\r"));
        // Rien affiché : on attend la fin de la fenêtre.
        assert!(w.tick(5000).flush.is_empty());
        w.feed("Welcome to Claude Code\r\n> ", 5500);
        assert!(w.tick(6000).flush.is_empty());
        let out = w.tick(7100);
        assert_eq!(out.flush, vec!["brief\r".to_string()]);
        assert_eq!(out.events, vec![Event::Ready { flushed: 1 }]);
    }

    #[test]
    fn sans_aucune_sortie_la_fenetre_se_termine() {
        let mut w = Watch::new(&cfg(), false, 0);
        w.hold("x");
        assert!(w.tick(7999).flush.is_empty());
        assert_eq!(w.tick(8000).flush, vec!["x".to_string()]);
    }

    #[test]
    fn beaucoup_de_sortie_sans_ecran_libere() {
        let mut w = Watch::new(&cfg(), false, 0);
        w.hold("x");
        let out = w.feed(&"a".repeat(MAX_WATCH_BYTES), 10);
        assert_eq!(out.flush, vec!["x".to_string()]);
    }

    #[test]
    fn entree_de_l_utilisateur_tranche_l_ecran() {
        let mut w = Watch::new(&cfg(), false, 0);
        w.feed(SCREEN, 10);
        assert!(w.user_input("\u{1b}[B", 20).events.is_empty());
        assert!(w.is_waiting());
        let out = w.user_input("\r", 30);
        assert_eq!(out.events, vec![Event::Accepted { auto: false }]);
        assert!(out.keys.is_empty());
        assert_eq!(w.state(), State::Accepting);
    }

    #[test]
    fn l_ecran_vu_apres_le_demarrage_est_ignore() {
        let mut w = Watch::new(&cfg(), true, 0);
        w.feed("ready", 10);
        w.tick(2000);
        assert_eq!(w.state(), State::Ready);
        assert_eq!(w.feed(SCREEN, 3000), Out::default());
    }
}
