//! Cooperative frame-stepped task executor (Blit `executor/` analogue):
//! named tasks stepped once per frame from `App::frame_with` (before the
//! view). A task returns `true` when finished. Tasks typically mutate
//! `Signal`s, whose change then wakes/redraws through the normal pipeline.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

/// Handle to a task spawned on an [`Executor`], used to cancel it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TaskId(pub u64);

type TaskFn = Box<dyn FnMut() -> bool>;

/// Runs named tasks one step per frame. See the module docs.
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
    /// An executor with no tasks.
    pub fn new() -> Self {
        Self {
            tasks: Vec::new(),
            next_id: 1,
            completed: Vec::new(),
        }
    }
    /// Adds a task that runs once per frame until it returns `true`.
    pub fn spawn(&mut self, name: impl Into<String>, f: impl FnMut() -> bool + 'static) -> TaskId {
        let id = TaskId(self.next_id);
        self.next_id += 1;
        self.tasks.push((id, name.into(), Box::new(f)));
        id
    }
    /// Removes a task before it finishes. Returns whether it was still active.
    pub fn cancel(&mut self, id: TaskId) -> bool {
        let before = self.tasks.len();
        self.tasks.retain(|(t, _, _)| *t != id);
        self.tasks.len() != before
    }
    /// Number of tasks still running.
    pub fn active_count(&self) -> usize {
        self.tasks.len()
    }
    /// Names of finished tasks, oldest first.
    pub fn completed_names(&self) -> &[String] {
        &self.completed
    }
    /// Step every active task once; finished tasks are removed and recorded.
    /// Returns the number of tasks still active afterwards.
    pub fn step_all(&mut self) -> usize {
        let mut i = 0;
        while i < self.tasks.len() {
            if (self.tasks[i].2)() {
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
    fn step_complete_and_cancel() {
        let mut ex = Executor::new();
        let n = Rc::new(Cell::new(0));
        let n2 = Rc::clone(&n);
        let id = ex.spawn("countdown", move || {
            n2.set(n2.get() + 1);
            n2.get() >= 3
        });
        assert_eq!((ex.step_all(), ex.step_all(), ex.step_all()), (1, 1, 0));
        assert_eq!(ex.completed_names(), ["countdown"]);
        assert_eq!((n.get(), ex.cancel(id)), (3, false));
        let id2 = ex.spawn("never", || false);
        assert!(ex.cancel(id2) && ex.step_all() == 0);
    }
}
