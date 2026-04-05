use core::{
    cmp::Ordering,
    ops::{Deref, DerefMut},
};

use alloc::boxed::Box;

use crate::{
    drivers::timer::{Instant, schedule_preempt},
    kernel::cpu_id::CpuId,
    process::{TaskState, owned::OwnedTask},
};

use super::{DEFAULT_TIME_SLICE, SCHED_WEIGHT_BASE, VT_FIXED_SHIFT};

pub struct SchedulableTask {
    pub task: Box<OwnedTask>,
    pub v_runtime: u128,
    /// Virtual time at which the task becomes eligible (v_ei).
    pub v_eligible: u128,
    /// Virtual deadline (v_di) used by the EEVDF scheduler.
    pub v_deadline: u128,
    pub exec_start: Option<Instant>,
    pub deadline: Option<Instant>,
    pub last_run: Option<Instant>,

    pub enqueue_time: Option<Instant>,
        pub first_run_time: Option<Instant>,
}

impl Deref for SchedulableTask {
    type Target = OwnedTask;

    fn deref(&self) -> &Self::Target {
        &self.task
    }
}

impl DerefMut for SchedulableTask {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.task
    }
}

impl SchedulableTask {
    pub fn new(task: Box<OwnedTask>) -> Box<Self> {
        Box::new(Self {
            task,
            v_runtime: 0,
            v_eligible: 0,
            v_deadline: 0,
            exec_start: None,
            deadline: None,
            last_run: None,
            enqueue_time: None,
            first_run_time: None,
        })
    }

    /// Re-issue a virtual deadline
    pub fn replenish_deadline(&mut self) {
        let q_ns: u128 = DEFAULT_TIME_SLICE.as_nanos();
        let v_delta = (q_ns << VT_FIXED_SHIFT) / self.weight() as u128;
        self.v_deadline = self.v_eligible + v_delta;
    }

    /// Update accounting info for this task given the latest time (EEVDF).
    /// Returns `true` when we should try to reschedule another task.
    pub fn tick(&mut self, now: Instant) -> bool {
        let dv_increment = if let Some(start) = self.exec_start {
            let delta = now - start;
            let w = self.weight() as u128;
            ((delta.as_nanos()) << VT_FIXED_SHIFT) / w
        } else {
            0
        };

        self.v_runtime = self.v_runtime.saturating_add(dv_increment);
        self.v_eligible = self.v_eligible.saturating_add(dv_increment);
        self.exec_start = Some(now);

        if self.v_eligible >= self.v_deadline {
            self.replenish_deadline();
            true
        } else {
            false
        }
    }

    /// Update accounting info for this task given the latest time (RR).
    /// Returns `true` once the task has used its full time slice.
    pub fn tick_rr(&mut self, now: Instant) -> bool {
        match self.exec_start {
            Some(start) => (now - start) >= DEFAULT_TIME_SLICE,
            None => false,
        }
    }

    /// Compute this task's scheduling weight.
    pub fn weight(&self) -> u32 {
        let w = self.priority() as i32 + SCHED_WEIGHT_BASE;
        if w <= 0 { 1 } else { w as u32 }
    }

    pub fn compare_with(&self, other: &Self) -> core::cmp::Ordering {
        if self.is_idle_task() {
            return Ordering::Greater;
        }

        if other.is_idle_task() {
            return Ordering::Less;
        }

        self.v_deadline
            .cmp(&other.v_deadline)
            .then_with(|| self.v_runtime.cmp(&other.v_runtime))
            .then_with(|| match (self.last_run, other.last_run) {
                (Some(a), Some(b)) => a.cmp(&b),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            })
    }

    /// Update accounting information when the task is about to be inserted
    /// into a runqueue.
    pub fn inserting_into_runqueue(&mut self, vclock: u128) {
        self.v_eligible = vclock;

        let q_ns: u128 = DEFAULT_TIME_SLICE.as_nanos();
        let v_delta = (q_ns << VT_FIXED_SHIFT) / self.weight() as u128;
        self.v_deadline = vclock + v_delta;

        self.exec_start = None;
    }

    /// Setup task accounting info such that it is about to be executed.
    pub fn about_to_execute(&mut self, now: Instant) {
        self.exec_start = Some(now);
        self.last_run = Some(now);
        *self.last_cpu.lock_save_irq() = CpuId::this();
        *self.state.lock_save_irq() = TaskState::Running;

        // Record first-run time for waiting-time metrics
        if self.first_run_time.is_none() {
            self.first_run_time = Some(now);
            if let Some(enqueued) = self.enqueue_time {
                let wait_ns = (now - enqueued).as_nanos();
                log::info!(
                    "[SCHED] pid={:?} first_run wait={}ns",
                    self.descriptor(),
                    wait_ns
                );
            }
        }

        // Deadline logic
        if self.deadline.is_none_or(|d| d <= now + DEFAULT_TIME_SLICE) {
            self.deadline = Some(now + DEFAULT_TIME_SLICE);
        }

        if let Some(d) = self.deadline {
            schedule_preempt(d);
        }
    }

    /// Returns how long this task waited before its first execution.
    /// Only meaningful after `about_to_execute` has been called at least once.
    pub fn waiting_time(&self) -> Option<core::time::Duration> {
        match (self.enqueue_time, self.first_run_time) {
            (Some(enqueued), Some(first_run)) => Some(first_run - enqueued),
            _ => None,
        }
    }
}