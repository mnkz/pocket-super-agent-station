//! Notification Windows avec boutons pour répondre à une demande d'agent
//! (`ask_user`) sans ouvrir l'app (M9.2, idée 48).
//!
//! Le plugin `tauri-plugin-notification` n'a pas de boutons d'action sur
//! desktop : on passe par `tauri-winrt-notification` (déjà dans l'arbre de
//! dépendances via `notify-rust`, toasts WinRT, aucune dépendance réseau).
//!
//! - Question oui/non ou à choix courts (3 au plus) : un bouton par réponse ;
//!   le clic renvoie le texte à l'agent par `chat::deliver`, le même chemin
//!   que la réponse dans l'interface.
//! - Question libre : un bouton « Ouvrir » qui met l'app au premier plan sur
//!   la demande (le clic sur le corps de la notification fait pareil).
//!
//! AppUserModelID : en build de développement (`debug_assertions`) l'app n'est
//! pas installée, aucun raccourci ne porte son identifiant : on emprunte celui
//! de PowerShell (`Toast::POWERSHELL_APP_ID`), comme le plugin. Dans un build
//! installé, c'est l'identifiant de l'app (`dev.psas.station`) que
//! l'installeur enregistre. Les boutons rappellent l'app tant qu'elle tourne ;
//! si elle est fermée, un clic n'a plus d'effet (limite documentée).
//! Si le toast à boutons échoue, `alerts` retombe sur la notification simple.

use crate::chat::ChatMessage;

/// Boutons de réponse au plus (au-delà : une question libre).
pub const MAX_BUTTONS: usize = 3;
/// Longueur maximale d'une réponse proposée en bouton (en caractères).
const MAX_LABEL: usize = 24;

/// Ce que la notification propose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// Un bouton par réponse ; le texte du bouton est la réponse envoyée.
    Buttons(Vec<String>),
    /// Question libre : un bouton « Ouvrir ».
    Open,
}

/// Réponses proposées par l'agent (`options`, nettoyées) ou, à défaut, déduites
/// de la question : `(y/n)`, `[o/N]`, `(A/B/C)`, « oui ou non », « yes or no ».
/// Plus de 3 réponses, une réponse trop longue ou rien de reconnu : question libre.
pub fn parse_choice(question: &str, explicit: &[String]) -> Choice {
    if !explicit.is_empty() {
        let too_long = explicit
            .iter()
            .any(|o| o.trim().chars().count() > MAX_LABEL);
        let cleaned = clean_options(explicit);
        return if !too_long && (1..=MAX_BUTTONS).contains(&cleaned.len()) {
            Choice::Buttons(cleaned)
        } else {
            Choice::Open
        };
    }
    if let Some(opts) = bracket_options(question) {
        return Choice::Buttons(opts);
    }
    let q = question.to_lowercase();
    if contains_phrase(&q, &["oui ou non", "oui/non", "oui / non"]) {
        return Choice::Buttons(vec!["Oui".into(), "Non".into()]);
    }
    if contains_phrase(&q, &["yes or no", "yes/no", "yes / no"]) {
        return Choice::Buttons(vec!["Yes".into(), "No".into()]);
    }
    Choice::Open
}

fn contains_phrase(q: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| q.contains(p))
}

/// Réponses d'un agent : rognées, sans doublon ni vide ni réponse trop longue.
fn clean_options(opts: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for o in opts {
        let o = o.trim();
        if !o.is_empty() && o.chars().count() <= MAX_LABEL && !out.iter().any(|x| x == o) {
            out.push(o.to_string());
        }
    }
    out
}

/// Dernier groupe `(a/b)` ou `[a/b/c]` de la question dont toutes les
/// alternatives sont courtes (2 ou 3, un mot ou deux).
fn bracket_options(question: &str) -> Option<Vec<String>> {
    let mut found = None;
    for (open, close) in [('(', ')'), ('[', ']')] {
        let mut rest = question;
        while let Some(i) = rest.find(open) {
            let after = &rest[i + open.len_utf8()..];
            let Some(j) = after.find(close) else { break };
            let inner = &after[..j];
            if inner.contains('/') {
                let parts: Vec<String> = inner.split('/').map(|s| s.trim().to_string()).collect();
                let ok = (2..=MAX_BUTTONS).contains(&parts.len())
                    && parts.iter().all(|p| {
                        !p.is_empty()
                            && p.chars().count() <= MAX_LABEL
                            && p.split_whitespace().count() <= 2
                    })
                    && parts
                        .iter()
                        .enumerate()
                        .all(|(n, p)| !parts[..n].iter().any(|q| q.eq_ignore_ascii_case(p)));
                if ok {
                    let pos = question.len() - rest.len() + i;
                    if found.as_ref().is_none_or(|(p, _)| pos >= *p) {
                        found = Some((pos, parts));
                    }
                }
            }
            rest = &after[j + close.len_utf8()..];
        }
    }
    found.map(|(_, p)| p)
}

/// Action d'un clic sur la notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Bouton de réponse numéro `index` (0 = premier).
    Answer { index: usize },
    /// Mettre l'app au premier plan sur la demande.
    Open,
}

const ANSWER_PREFIX: &str = "answer:";
const OPEN_ACTION: &str = "open";

/// Argument porté par un bouton (renvoyé tel quel au clic).
pub fn action_id(action: &Action) -> String {
    match action {
        Action::Answer { index } => format!("{ANSWER_PREFIX}{index}"),
        Action::Open => OPEN_ACTION.to_string(),
    }
}

/// Lit l'argument d'un clic. Le corps de la notification (aucun argument) et
/// tout argument inconnu ouvrent l'app.
pub fn parse_action(arg: Option<&str>) -> Action {
    arg.and_then(|a| a.strip_prefix(ANSWER_PREFIX))
        .and_then(|n| n.parse::<usize>().ok())
        .map_or(Action::Open, |index| Action::Answer { index })
}

/// Description d'une notification (indépendante de la plateforme).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub title: String,
    pub body: String,
    /// (libellé, argument) par bouton.
    pub buttons: Vec<(String, String)>,
}

/// Construit la notification d'une demande. `open_label` : texte du bouton
/// « Ouvrir » (langue de l'interface).
pub fn build_spec(title: &str, body: &str, choice: &Choice, open_label: &str) -> Spec {
    let buttons = match choice {
        Choice::Buttons(opts) => opts
            .iter()
            .enumerate()
            .map(|(index, o)| (o.clone(), action_id(&Action::Answer { index })))
            .collect(),
        Choice::Open => vec![(open_label.to_string(), action_id(&Action::Open))],
    };
    Spec {
        title: title.to_string(),
        body: body.to_string(),
        buttons,
    }
}

/// Réponse choisie par le bouton `index` pour une demande donnée.
pub fn answer_text(msg: &ChatMessage, index: usize) -> Option<String> {
    match parse_choice(&msg.text, &crate::chat::ask_options(msg)) {
        Choice::Buttons(opts) => opts.get(index).cloned(),
        Choice::Open => None,
    }
}

/// Affiche la notification à boutons. `Err` : l'appelant retombe sur la
/// notification simple.
#[cfg(windows)]
pub fn show(app: &tauri::AppHandle, spec: &Spec, msg: &ChatMessage) -> Result<(), String> {
    use tauri_winrt_notification::Toast;
    let app_id = if cfg!(debug_assertions) {
        Toast::POWERSHELL_APP_ID.to_string()
    } else {
        app.config().identifier.clone()
    };
    let mut toast = Toast::new(&app_id).title(&spec.title).text1(&spec.body);
    for (label, id) in &spec.buttons {
        toast = toast.add_button(label, id);
    }
    let handle = app.clone();
    let msg = msg.clone();
    toast
        .on_activated(move |arg| {
            handle_activation(&handle, &msg, parse_action(arg.as_deref()));
            Ok(())
        })
        .show()
        .map_err(|e| e.to_string())
}

#[cfg(not(windows))]
pub fn show(_app: &tauri::AppHandle, _spec: &Spec, _msg: &ChatMessage) -> Result<(), String> {
    Err("Notifications à boutons : Windows seulement".into())
}

/// Clic sur la notification : répond à l'agent ou ouvre l'app. Une réponse
/// impossible (agent terminé) ouvre l'app sur la demande.
#[cfg(windows)]
fn handle_activation(app: &tauri::AppHandle, msg: &ChatMessage, action: Action) {
    if let Action::Answer { index } = action
        && let Some(text) = answer_text(msg, index)
        && crate::chat::deliver(app, msg.project_id, msg.agent_id, &text, false).is_ok()
    {
        return;
    }
    open_request(app, msg);
}

/// Debug seulement : joue le clic d'un bouton (`answer:<n>` ou `open`) sur la
/// demande `message_id`, comme le ferait la notification Windows.
#[tauri::command]
pub async fn debug_toast_click(
    app: tauri::AppHandle,
    message_id: i64,
    action: String,
) -> Result<String, String> {
    use tauri::Manager;
    if !cfg!(debug_assertions) {
        return Err("Réservé aux builds de debug".into());
    }
    crate::blocking(move || {
        let msg = {
            let db = app.state::<crate::projects::Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            crate::chat::get(&conn, message_id)?
        };
        let act = parse_action(Some(&action));
        if let Action::Answer { index } = &act {
            let text = answer_text(&msg, *index).ok_or("Pas de réponse pour ce bouton")?;
            crate::chat::deliver(&app, msg.project_id, msg.agent_id, &text, false)?;
            return Ok(format!("réponse envoyée : {text}"));
        }
        open_request(&app, &msg);
        Ok("ouvert".to_string())
    })
    .await
}

/// Met la fenêtre au premier plan et demande à l'interface d'afficher la demande.
pub fn open_request(app: &tauri::AppHandle, msg: &ChatMessage) {
    use tauri::{Emitter, Manager};
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
    let _ = app.emit(
        "open-ask",
        serde_json::json!({
            "projectId": msg.project_id,
            "agentId": msg.agent_id,
            "messageId": msg.id,
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn options_explicites_en_boutons() {
        assert_eq!(
            parse_choice("Quelle branche ?", &s(&["main", " dev ", "main"])),
            Choice::Buttons(s(&["main", "dev"]))
        );
        // Plus de trois réponses, ou une trop longue : question libre.
        assert_eq!(parse_choice("?", &s(&["a", "b", "c", "d"])), Choice::Open);
        assert_eq!(
            parse_choice("?", &s(&["une réponse bien trop longue pour un bouton"])),
            Choice::Open
        );
        assert_eq!(parse_choice("?", &s(&["", "  "])), Choice::Open);
    }

    #[test]
    fn oui_non_et_choix_dans_la_question() {
        assert_eq!(
            parse_choice("Continuer (y/n) ?", &[]),
            Choice::Buttons(s(&["y", "n"]))
        );
        assert_eq!(
            parse_choice("On supprime le fichier ? [o/N]", &[]),
            Choice::Buttons(s(&["o", "N"]))
        );
        assert_eq!(
            parse_choice("Quelle base ? (sqlite / postgres / mysql)", &[]),
            Choice::Buttons(s(&["sqlite", "postgres", "mysql"]))
        );
        assert_eq!(
            parse_choice("Tu veux que je continue, oui ou non ?", &[]),
            Choice::Buttons(s(&["Oui", "Non"]))
        );
        assert_eq!(
            parse_choice("Should I proceed? Yes or no.", &[]),
            Choice::Buttons(s(&["Yes", "No"]))
        );
    }

    #[test]
    fn question_libre_ou_groupe_non_reconnu() {
        assert_eq!(
            parse_choice("Comment nommer la fonction ?", &[]),
            Choice::Open
        );
        // Quatre alternatives, un groupe sans barre, des phrases entières.
        assert_eq!(parse_choice("Lequel (a/b/c/d) ?", &[]), Choice::Open);
        assert_eq!(parse_choice("Voir la doc (page 2) ?", &[]), Choice::Open);
        assert_eq!(
            parse_choice(
                "Utiliser (la méthode longue de la doc/l'autre manière de faire) ?",
                &[]
            ),
            Choice::Open
        );
    }

    #[test]
    fn actions_aller_retour() {
        let a = Action::Answer { index: 2 };
        assert_eq!(parse_action(Some(&action_id(&a))), a);
        assert_eq!(parse_action(Some(&action_id(&Action::Open))), Action::Open);
        // Corps de la notification, argument inconnu ou abîmé : ouvrir.
        assert_eq!(parse_action(None), Action::Open);
        assert_eq!(parse_action(Some("answer:x")), Action::Open);
        assert_eq!(parse_action(Some("autre")), Action::Open);
    }

    #[test]
    fn notification_construite() {
        let spec = build_spec(
            "PSAS",
            "dev-1 attend ta réponse",
            &Choice::Buttons(s(&["Oui", "Non"])),
            "Ouvrir",
        );
        assert_eq!(
            spec.buttons,
            vec![
                ("Oui".to_string(), "answer:0".to_string()),
                ("Non".to_string(), "answer:1".to_string())
            ]
        );
        let free = build_spec("PSAS", "x", &Choice::Open, "Ouvrir");
        assert_eq!(
            free.buttons,
            vec![("Ouvrir".to_string(), "open".to_string())]
        );
    }

    #[test]
    fn reponse_d_un_bouton() {
        let msg = |text: &str, meta: Option<serde_json::Value>| ChatMessage {
            id: 1,
            project_id: 1,
            role: "orchestrator".into(),
            text: text.into(),
            agent_id: Some(2),
            created_at: 0,
            kind: "ask".into(),
            meta,
        };
        let m = msg(
            "Quelle voie ?",
            Some(serde_json::json!({"options": ["A", "B"]})),
        );
        assert_eq!(answer_text(&m, 1).as_deref(), Some("B"));
        assert_eq!(answer_text(&m, 2), None);
        let y = msg("Ok (y/n) ?", None);
        assert_eq!(answer_text(&y, 0).as_deref(), Some("y"));
        assert_eq!(answer_text(&msg("Libre ?", None), 0), None);
    }
}
