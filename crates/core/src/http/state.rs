use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::oneshot;
use zeroize::Zeroizing;

use super::{MAX_KEPT, MAX_KEPT_BYTES, MAX_SENDS};

/// A response body as received and decoded, unredacted, for "Save body".
pub struct Kept {
    pub bytes: Zeroizing<Vec<u8>>,
    pub file_name: String,
}

#[derive(Default)]
struct Store {
    list: VecDeque<(String, Arc<Kept>)>,
    /// Bumped by `clear`: a send that started before keeps nothing.
    epoch: u64,
}

/// The last responses, in memory only. Never logged or persisted.
#[derive(Default)]
pub struct Responses(Mutex<Store>);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Responses {
    /// To pass to `keep` by a send that starts now.
    pub fn epoch(&self) -> u64 {
        lock(&self.0).epoch
    }

    /// `None` (and the body dropped) when `clear` ran since `epoch` was read.
    pub fn keep(&self, kept: Kept, epoch: u64) -> Option<String> {
        let mut all = lock(&self.0);
        if all.epoch != epoch {
            return None;
        }
        let id = uuid::Uuid::new_v4().to_string();
        all.list.push_back((id.clone(), Arc::new(kept)));
        while all.list.len() > MAX_KEPT
            || (all.list.len() > 1
                && all.list.iter().map(|(_, k)| k.bytes.len()).sum::<usize>() > MAX_KEPT_BYTES)
        {
            all.list.pop_front();
        }
        Some(id)
    }

    pub fn get(&self, id: &str) -> Option<Arc<Kept>> {
        lock(&self.0)
            .list
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, k)| k.clone())
    }

    pub fn drop_one(&self, id: &str) {
        lock(&self.0).list.retain(|(i, _)| i != id);
    }

    pub fn clear(&self) {
        let mut all = lock(&self.0);
        all.list.clear();
        all.epoch += 1;
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        lock(&self.0).list.len()
    }
}

struct Running {
    token: u64,
    cancel: oneshot::Sender<()>,
}

/// The sends in flight, by the `sendId` the frontend chose.
#[derive(Default)]
pub struct Sends {
    running: Arc<Mutex<HashMap<String, Running>>>,
    next: AtomicU64,
}

/// Removes its send from the registry when dropped, however the send ended.
pub struct SendGuard {
    running: Arc<Mutex<HashMap<String, Running>>>,
    id: String,
    token: u64,
    pub cancelled: oneshot::Receiver<()>,
}

impl Drop for SendGuard {
    fn drop(&mut self) {
        let mut running = lock(&self.running);
        if running.get(&self.id).is_some_and(|r| r.token == self.token) {
            running.remove(&self.id);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    /// A send with this id is still running.
    Running,
    /// `MAX_SENDS` sends are running.
    TooMany,
}

impl Sends {
    pub fn begin(&self, id: &str) -> Result<SendGuard, Busy> {
        let mut running = lock(&self.running);
        if running.contains_key(id) {
            return Err(Busy::Running);
        }
        if running.len() >= MAX_SENDS {
            return Err(Busy::TooMany);
        }
        let token = self.next.fetch_add(1, Ordering::Relaxed);
        let (cancel, cancelled) = oneshot::channel();
        running.insert(id.to_owned(), Running { token, cancel });
        Ok(SendGuard {
            running: self.running.clone(),
            id: id.to_owned(),
            token,
            cancelled,
        })
    }

    pub fn cancel(&self, id: &str) {
        if let Some(r) = lock(&self.running).remove(id) {
            let _ = r.cancel.send(());
        }
    }

    pub fn cancel_all(&self) {
        for (_, r) in lock(&self.running).drain() {
            let _ = r.cancel.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_last_responses_only() {
        let r = Responses::default();
        let ids: Vec<String> = (0..MAX_KEPT + 2)
            .map(|i| {
                r.keep(
                    Kept {
                        bytes: Zeroizing::new(vec![i as u8]),
                        file_name: "response".into(),
                    },
                    r.epoch(),
                )
                .unwrap()
            })
            .collect();
        assert_eq!(r.len(), MAX_KEPT);
        assert!(r.get(&ids[0]).is_none());
        assert!(r.get(&ids[1]).is_none());
        assert_eq!(*r.get(&ids[2]).unwrap().bytes, vec![2]);
        r.drop_one(&ids[2]);
        assert!(r.get(&ids[2]).is_none());
        r.clear();
        assert_eq!(r.len(), 0);
    }

    #[test]
    fn kept_bodies_stay_under_the_byte_cap() {
        let r = Responses::default();
        let big = MAX_KEPT_BYTES / 2 + 1;
        let keep = |n: usize| {
            r.keep(
                Kept {
                    bytes: Zeroizing::new(vec![0; n]),
                    file_name: "response".into(),
                },
                r.epoch(),
            )
            .unwrap()
        };
        let first = keep(big);
        let second = keep(big);
        assert!(r.get(&first).is_none());
        assert!(r.get(&second).is_some());
        let huge = keep(MAX_KEPT_BYTES + 1);
        assert_eq!(r.len(), 1, "the newest stays even above the cap");
        assert!(r.get(&huge).is_some());
    }

    #[test]
    fn one_send_per_id_and_cancel_reaches_it() {
        let s = Sends::default();
        let mut g = s.begin("a").unwrap();
        assert_eq!(s.begin("a").err(), Some(Busy::Running));
        s.cancel("a");
        assert!(g.cancelled.try_recv().is_ok());
        let again = s.begin("a").unwrap();
        // The first guard must not remove the second send.
        drop(g);
        assert_eq!(s.begin("a").err(), Some(Busy::Running));
        drop(again);
        let mut b = s.begin("b").unwrap();
        s.cancel_all();
        assert!(b.cancelled.try_recv().is_ok());
        s.cancel("unknown");
    }

    #[test]
    fn a_body_received_after_a_clear_is_not_kept() {
        let r = Responses::default();
        let epoch = r.epoch();
        r.clear();
        let kept = Kept {
            bytes: Zeroizing::new(vec![1]),
            file_name: "response".into(),
        };
        assert!(r.keep(kept, epoch).is_none());
        assert_eq!(r.len(), 0);
        let kept = Kept {
            bytes: Zeroizing::new(vec![1]),
            file_name: "response".into(),
        };
        assert!(r.keep(kept, r.epoch()).is_some());
    }

    #[test]
    fn at_most_max_sends_run_at_once() {
        let s = Sends::default();
        let guards: Vec<_> = (0..MAX_SENDS)
            .map(|i| s.begin(&i.to_string()).unwrap())
            .collect();
        assert_eq!(s.begin("one more").err(), Some(Busy::TooMany));
        drop(guards);
        assert!(s.begin("one more").is_ok());
    }
}
