//! Cooperative frame-stepped task executor (Blit `executor/` analogue):
//! named tasks stepped once per frame from `App::frame_with` (before the
//! view). A task returns `true` when finished. Tasks typically mutate
//! `Signal`s, whose change then wakes/redraws through the normal pipeline.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TaskId(pub u64);

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

type TaskFn = Box<dyn FnMut() -> bool>;

pub struct Executor {
    tasks: Vec<(TaskId, String, TaskFn)>,
    next_id: u64,
    completed: Vec<String>,
}

impl Default for Executor {
    fn default() -> Self {
        Self::new()
    }
}

impl Executor {
    pub fn new() -> Self {
        Self {
            tasks: Vec::new(),
            next_id: 1,
            completed: Vec::new(),
        }
    }

    pub fn spawn(&mut self, name: impl Into<String>, f: impl FnMut() -> bool + 'static) -> TaskId {
        let id = TaskId(self.next_id);
        self.next_id += 1;
        self.tasks.push((id, name.into(), Box::new(f)));
        id
    }

    pub fn cancel(&mut self, id: TaskId) -> bool {
        let before = self.tasks.len();
        self.tasks.retain(|(t, _, _)| *t != id);
        self.tasks.len() != before
    }

    pub fn active_count(&self) -> usize {
        self.tasks.len()
    }

    pub fn completed_names(&self) -> &[String] {
        &self.completed
    }

    /// Step every active task once; finished tasks are removed and recorded.
    /// Returns the number of tasks still active afterwards.
    pub fn step_all(&mut self) -> usize {
        let mut i = 0;
        while i < self.tasks.len() {
            let done = {
                let (_, _, f) = &mut self.tasks[i];
                f()
            };
            if done {
                let (_, name, _) = self.tasks.remove(i);
                self.completed.push(name);
            } else {
                i += 1;
            }
        }
        self.tasks.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::rc::Rc;
    use core::cell::Cell;

    #[test]
    fn tasks_step_and_complete() {
        let mut ex = Executor::new();
        let n = Rc::new(Cell::new(0));
        let n2 = Rc::clone(&n);
        let id = ex.spawn("countdown", move || {
            let v = n2.get() + 1;
            n2.set(v);
            v >= 3
        });
        assert_eq!(ex.step_all(), 1);
        assert_eq!(ex.step_all(), 1);
        assert_eq!(ex.step_all(), 0);
        assert_eq!(n.get(), 3);
        assert_eq!(ex.completed_names(), ["countdown"]);
        assert!(!ex.cancel(id), "completed task cannot be cancelled");
    }

    #[test]
    fn cancel_removes_task() {
        let mut ex = Executor::new();
        let id = ex.spawn("never", || false);
        assert!(ex.cancel(id));
        assert_eq!(ex.step_all(), 0);
        assert!(ex.completed_names().is_empty());
    }
}
