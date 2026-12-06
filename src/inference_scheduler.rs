//! Non-preemptive, bounded-priority inference admission. No extra model requests.
use std::{collections::VecDeque, sync::Mutex};
use tokio::sync::Notify;

const MAX_PRIORITY_BURST: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lane { Report, Background }

#[derive(Default)]
struct State {
    active: usize,
    next: u64,
    waiting: VecDeque<(u64, Lane)>,
    burst: usize,
}

pub(crate) struct Scheduler {
    limit: usize,
    state: Mutex<State>,
    changed: Notify,
}

pub(crate) struct Permit<'a>(&'a Scheduler);
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().active -= 1;
        self.0.changed.notify_waiters();
    }
}
struct Waiter<'a> { scheduler: &'a Scheduler, id: u64, admitted: bool }
impl Drop for Waiter<'_> {
    fn drop(&mut self) {
        if !self.admitted {
            self.scheduler.state.lock().unwrap().waiting.retain(|(id,_)| *id != self.id);
            self.scheduler.changed.notify_waiters();
        }
    }
}

impl Scheduler {
    pub(crate) fn new(limit: usize) -> Self {
        Self { limit: limit.max(1), state: Mutex::new(State::default()), changed: Notify::new() }
    }
    pub(crate) async fn acquire(&self, lane: Lane) -> Permit<'_> {
        let id = {
            let mut state = self.state.lock().unwrap();
            let id = state.next;
            state.next = state.next.wrapping_add(1);
            state.waiting.push_back((id,lane));
            id
        };
        let mut waiter = Waiter { scheduler:self, id, admitted:false };
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let admitted = {
                let mut state = self.state.lock().unwrap();
                let report = state.waiting.iter().position(|(_,lane)| *lane == Lane::Report);
                let background = state.waiting.iter().position(|(_,lane)| *lane == Lane::Background);
                let chosen = match (report,background) {
                    (Some(r),Some(b)) => Some(if state.burst >= MAX_PRIORITY_BURST {b} else {r}),
                    (r,b) => r.or(b),
                };
                if state.active < self.limit && chosen.is_some_and(|i| state.waiting[i].0 == id) {
                    let (_,lane) = state.waiting.remove(chosen.unwrap()).unwrap();
                    state.active += 1;
                    state.burst = if lane == Lane::Report {
                        state.burst.saturating_add(1).min(MAX_PRIORITY_BURST)
                    } else { 0 };
                    true
                } else { false }
            };
            if admitted {
                waiter.admitted = true;
                self.changed.notify_waiters();
                return Permit(self);
            }
            changed.await;
        }
    }
    // Interactive calls never jump either durable lane.
    pub(crate) async fn acquire_idle(&self) -> Permit<'_> {
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let admitted = {
                let mut state = self.state.lock().unwrap();
                if state.active < self.limit && state.waiting.is_empty() {
                    state.active += 1;
                    true
                } else { false }
            };
            if admitted { return Permit(self); }
            changed.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc,time::Duration};
    use tokio::sync::mpsc;
    async fn queued(s:&Scheduler,n:usize) {
        tokio::time::timeout(Duration::from_secs(2),async {
            while s.state.lock().unwrap().waiting.len()!=n { tokio::task::yield_now().await; }
        }).await.unwrap();
    }
    #[tokio::test]
    async fn report_priority_is_bounded_and_fifo_within_lane() {
        let s=Arc::new(Scheduler::new(1));
        let active=s.acquire(Lane::Background).await;
        let (tx,mut rx)=mpsc::channel(8);
        let mut tasks=Vec::new();
        for (i,lane) in [Lane::Background,Lane::Report,Lane::Report,Lane::Report,Lane::Report].into_iter().enumerate() {
            let s2=s.clone();let tx2=tx.clone();
            tasks.push(tokio::spawn(async move { let _permit=s2.acquire(lane).await;tx2.send(i).await.unwrap(); }));
            queued(&s,i+1).await;
        }
        drop(active);
        for expected in [1,2,3,0,4] {
            assert_eq!(tokio::time::timeout(Duration::from_secs(2),rx.recv()).await.unwrap(),Some(expected));
        }
        for task in tasks {task.await.unwrap();}
    }
    #[tokio::test]
    async fn cancelled_waiter_does_not_block_other_jobs() {
        let s=Arc::new(Scheduler::new(1));
        let active=s.acquire(Lane::Background).await;
        let s2=s.clone();
        let task=tokio::spawn(async move {let _permit=s2.acquire(Lane::Report).await;});
        queued(&s,1).await;
        task.abort();let _=task.await;
        queued(&s,0).await;
        drop(active);
        let _permit=tokio::time::timeout(Duration::from_secs(2),s.acquire(Lane::Background)).await.unwrap();
    }
}
