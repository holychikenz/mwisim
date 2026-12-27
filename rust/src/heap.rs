//! events/minHeap.js — heap-js 2.7.1's comparisons, transcribed (H6). Not
//! `BinaryHeap`: the array permutation fixes the order of equal-time events.

use crate::events::{stack_slot, Event, Kind};

#[derive(Default)]
pub struct MinHeap {
    pub arr: Vec<Event>,
    /// Where each stack expiry last landed, by `stack_slot`. Only a hint: nothing clears it,
    /// so a reader checks the event there and scans `arr` when it is not the one.
    pub stack_pos: Vec<u32>,
}

impl MinHeap {
    #[inline]
    fn note(&mut self, i: usize) {
        let (Kind::CurseExpiration { src, .. } | Kind::WeakenExpiration { src, .. } | Kind::FuryExpiration { src, .. }) = &self.arr[i].kind else {
            return;
        };
        let s = stack_slot(self.arr[i].ty(), src.idx as usize).expect("a stack expiry");
        match self.stack_pos.get_mut(s) {
            Some(p) => *p = i as u32,
            None => {
                self.stack_pos.resize(s + 1, u32::MAX);
                self.stack_pos[s] = i as u32;
            }
        }
    }

    pub fn push(&mut self, e: Event) {
        self.arr.push(e);
        let last = self.arr.len() - 1;
        self.sift_up(last);
    }

    pub fn pop(&mut self) -> Option<Event> {
        let last = self.arr.pop()?;
        if !self.arr.is_empty() {
            let top = std::mem::replace(&mut self.arr[0], last);
            self.sift_down(0);
            Some(top)
        } else {
            Some(last)
        }
    }

    pub fn sift_up(&mut self, mut i: usize) {
        let t = self.arr[i].time;
        while i > 0 {
            let pi = (i - 1) >> 1;
            if t < self.arr[pi].time {
                self.arr.swap(i, pi);
                self.note(i);
                i = pi;
            } else {
                break;
            }
        }
        self.note(i);
    }

    pub fn sift_down(&mut self, mut i: usize) {
        let len = self.arr.len();
        let t = self.arr[i].time;
        let mut left = 2 * i + 1;
        while left < len {
            let right = left + 1;
            let best = if right >= len || self.arr[left].time < self.arr[right].time { left } else { right };
            if self.arr[best].time < t {
                self.arr.swap(i, best);
                self.note(i);
                i = best;
                left = 2 * i + 1;
            } else {
                break;
            }
        }
        self.note(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Ty, UnitRef};

    #[test]
    fn a_stack_expiry_is_where_the_hint_says_after_any_move() {
        let mut h = MinHeap::default();
        let src = UnitRef { idx: 4, uid: 9 };
        let slot = stack_slot(Ty::FuryExpiration, 4).unwrap();
        let at = |h: &MinHeap| h.arr[h.stack_pos[slot] as usize].id;
        for (i, t) in [8.0, 3.0, 9.0, 1.0].iter().enumerate() {
            h.push(ev(*t, i as u64));
        }
        h.push(Event { time: 5.0, id: 99, kind: Kind::FuryExpiration { src, amount: 2.0 } });
        assert_eq!(at(&h), 99);
        for (i, t) in [0.5, 4.0, 6.0, 2.0].iter().enumerate() {
            h.push(ev(*t, 10 + i as u64));
            assert_eq!(at(&h), 99);
        }
        while h.arr.len() > 1 && h.arr[0].id != 99 {
            h.pop();
            assert_eq!(at(&h), 99);
        }
    }

    fn ev(time: f64, id: u64) -> Event {
        Event { time, id, kind: Kind::CooldownReady }
    }

    #[test]
    fn an_event_stays_small() {
        // Every sift copies events; the two fat payloads are boxed to keep this.
        assert!(std::mem::size_of::<Event>() <= 40, "Event is {} bytes", std::mem::size_of::<Event>());
    }

    #[test]
    fn equal_children_pick_right() {
        let mut h = MinHeap::default();
        for (i, t) in [1.0, 5.0, 5.0, 9.0].iter().enumerate() {
            h.push(ev(*t, i as u64));
        }
        // pop 1.0: last (9) goes to root; children 5(id1),5(id2) equal -> right (id2) rises.
        assert_eq!(h.pop().unwrap().id, 0);
        assert_eq!(h.arr[0].id, 2);
        assert_eq!(h.pop().unwrap().id, 2);
        assert_eq!(h.pop().unwrap().id, 1);
        assert_eq!(h.pop().unwrap().id, 3);
        assert!(h.pop().is_none());
    }
}
