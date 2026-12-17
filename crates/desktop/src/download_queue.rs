//! Persistent user-requested downloads. Active transfers are owned by the worker.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum State {
    Queued,
    Paused,
    Failed(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub state: State,
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Queue {
    pub entries: Vec<Entry>,
}

impl Queue {
    pub fn enqueue(&mut self, id: &str, title: &str) -> bool {
        if self.entries.iter().any(|entry| entry.id == id) || self.entries.len() >= 500 {
            return false;
        }
        self.entries.push(Entry {
            id: id.into(),
            title: title.into(),
            state: State::Queued,
        });
        true
    }
    pub fn next(&self) -> Option<&str> {
        self.entries
            .iter()
            .find(|entry| entry.state == State::Queued)
            .map(|entry| entry.id.as_str())
    }
    pub fn set(&mut self, id: &str, state: State) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
            entry.state = state;
        }
    }
    pub fn remove(&mut self, id: &str) {
        self.entries.retain(|entry| entry.id != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue_is_ordered_and_paused_entries_survive_serialization() {
        let mut q = Queue::default();
        assert!(q.enqueue("one", "One"));
        assert!(!q.enqueue("one", "One"));
        assert!(q.enqueue("two", "Two"));
        q.set("one", State::Paused);
        let mut restored: Queue =
            serde_json::from_str(&serde_json::to_string(&q).unwrap()).unwrap();
        assert_eq!(restored.next(), Some("two"));
        restored.set("one", State::Queued);
        assert_eq!(restored.next(), Some("one"));
        restored.remove("one");
        assert_eq!(restored.next(), Some("two"));
    }
}
