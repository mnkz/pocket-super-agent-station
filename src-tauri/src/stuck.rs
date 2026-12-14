//! Détection d'un agent enfant bloqué : session ouverte mais aucune sortie
//! terminal depuis longtemps, sans question en attente (`ask_user`). Logique
//! pure ; l'envoi (message `[station]` à l'orchestrateur, alerte) est dans `alerts`.

use crate::chat::{self, ChatMessage};
use std::collections::HashSet;

/// Silence au bout duquel un agent enfant est jugé bloqué.
pub const STUCK_MS: i64 = 10 * 60_000;

/// Une session d'agent enfant en cours, vue par le détecteur.
#[derive(Debug, Clone, Copy)]
pub struct Probe {
    pub agent_id: i64,
    pub session_id: u32,
    /// Silence du terminal ; `None` tant qu'aucune sortie n'a eu lieu.
    pub idle_ms: Option<i64>,
    /// Une question `ask_user` de l'agent attend la réponse de l'utilisateur.
    pub ask_pending: bool,
}

/// Sessions déjà signalées, pour ne prévenir qu'une fois par période de silence.
#[derive(Debug, Default)]
pub struct StuckState {
    notified: HashSet<u32>,
}

impl StuckState {
    /// Agents à signaler maintenant. Une session signalée est réarmée dès qu'elle
    /// produit de nouveau de la sortie (silence repassé sous le seuil) ou disparaît.
    pub fn update(&mut self, probes: &[Probe], threshold_ms: i64) -> Vec<i64> {
        let silent = |p: &Probe| p.idle_ms.is_some_and(|i| i >= threshold_ms);
        self.notified
            .retain(|sid| probes.iter().any(|p| p.session_id == *sid && silent(p)));
        probes
            .iter()
            .filter(|p| silent(p) && !p.ask_pending && self.notified.insert(p.session_id))
            .map(|p| p.agent_id)
            .collect()
    }
}

/// Vrai si la dernière question de l'agent n'a pas reçu de réponse : aucun message
/// de l'utilisateur ne la suit dans le chat (`msgs` du projet, par id croissant).
pub fn ask_pending(msgs: &[ChatMessage], agent_id: i64) -> bool {
    let Some(last_ask) = msgs
        .iter()
        .rev()
        .find(|m| m.kind == chat::KIND_ASK && m.agent_id == Some(agent_id))
    else {
        return false;
    };
    !msgs
        .iter()
        .any(|m| m.id > last_ask.id && m.role == chat::ROLE_USER)
}

/// Message `[station]` écrit dans la session de l'orchestrateur.
pub fn notice(name: &str, agent_id: i64, minutes: i64) -> String {
    format!(
        "[station] L'agent « {name} » (agentId {agent_id}) ne produit plus rien depuis {minutes} min : regarde avec read_compact / send_input, ou arrête-le."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(agent_id: i64, session_id: u32, idle: Option<i64>, ask: bool) -> Probe {
        Probe {
            agent_id,
            session_id,
            idle_ms: idle,
            ask_pending: ask,
        }
    }

    fn msg(id: i64, role: &str, kind: &str, agent: Option<i64>) -> ChatMessage {
        ChatMessage {
            id,
            project_id: 1,
            role: role.into(),
            text: String::new(),
            agent_id: agent,
            created_at: 0,
            kind: kind.into(),
            meta: None,
        }
    }

    #[test]
    fn une_seule_alerte_par_periode_de_silence() {
        let mut s = StuckState::default();
        let t = STUCK_MS;
        // Sous le seuil ou sans sortie : rien.
        assert!(s.update(&[probe(1, 10, Some(t - 1), false)], t).is_empty());
        assert!(s.update(&[probe(1, 10, None, false)], t).is_empty());
        // Seuil atteint : une fois.
        assert_eq!(s.update(&[probe(1, 10, Some(t), false)], t), [1]);
        assert!(s.update(&[probe(1, 10, Some(t + 5), false)], t).is_empty());
        // Sortie reprise puis nouveau silence : réarmé.
        assert!(s.update(&[probe(1, 10, Some(100), false)], t).is_empty());
        assert_eq!(s.update(&[probe(1, 10, Some(t + 1), false)], t), [1]);
        // Session disparue : oubliée.
        assert!(s.update(&[], t).is_empty());
        assert_eq!(s.update(&[probe(1, 10, Some(t), false)], t), [1]);
    }

    #[test]
    fn question_en_attente_pas_d_alerte() {
        let mut s = StuckState::default();
        let t = STUCK_MS;
        assert!(s.update(&[probe(2, 11, Some(t * 2), true)], t).is_empty());
        // Réponse reçue, toujours muet : l'alerte part.
        assert_eq!(s.update(&[probe(2, 11, Some(t * 2), false)], t), [2]);
    }

    #[test]
    fn plusieurs_agents_independants() {
        let mut s = StuckState::default();
        let t = STUCK_MS;
        let ps = [probe(1, 10, Some(t), false), probe(2, 11, Some(5), false)];
        assert_eq!(s.update(&ps, t), [1]);
    }

    #[test]
    fn question_repondue_ou_non() {
        let ask = msg(5, chat::ROLE_ORCHESTRATOR, chat::KIND_ASK, Some(3));
        let other = msg(6, chat::ROLE_ORCHESTRATOR, "", Some(3));
        assert!(!ask_pending(&[], 3));
        assert!(ask_pending(&[ask.clone(), other.clone()], 3));
        assert!(!ask_pending(&[ask.clone()], 4));
        let answer = msg(7, chat::ROLE_USER, "", None);
        assert!(!ask_pending(&[ask, other, answer], 3));
    }

    #[test]
    fn message_pour_l_orchestrateur() {
        let n = notice("dev-1", 4, 10);
        assert!(n.starts_with("[station] ") && n.contains("10 min") && n.contains("send_input"));
    }
}
