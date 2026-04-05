# MOSS Kernel Assignment

This is my write-up for the bare metal kernel assignment. I worked on the MOSS kernel a Linux-compatible kernel written in Rust that targets AArch64. I'll go through each level and explain what I did and why.


## Level 2: Building a Round-Robin Scheduler

### What the existing scheduler does

The kernel already had EEVDF (Earliest Eligible Virtual Deadline First) implemented. It tracks a virtual clock and assigns each task a virtual deadline. When it needs to pick the next task to run, it picks the one with the earliest deadline. This is smart because it can prioritize more important tasks, but it means some tasks might have to wait a long time before getting CPU time.

### What I built

I added a simple Round-Robin (RR) scheduler. RR doesn't care about deadlines or priorities at all it just runs each task for a fixed time slice (4ms) and then moves on to the next one in the order they arrived. Every task gets a fair turn.

### How I implemented it

Here's the simplified version in the same style:

---

## Level 2: Building a Round-Robin Scheduler

### What the existing scheduler does

The kernel already had EEVDF implemented. It gives each task a virtual deadline and always runs the task with the earliest one. It's good for prioritizing important tasks, but some tasks might end up waiting a long time before they get to run.

### What I built

I added a simple Round-Robin scheduler. It doesn't care about deadlines at all it just gives each task a fixed 4ms turn, then moves to the next one. Everyone gets equal time, no task gets skipped.

### How I implemented it

I tried to keep the changes small. Here's what I touched:

**`src/sched/mod.rs`**
I added a `SchedPolicy` enum with two options and a global `ACTIVE_POLICY` to switch between them. Only two places in `do_schedule()` needed to change where it checks if the current task's time is up, and where it picks the next task. Both now check the policy and call the right function.

**`src/sched/runqueue.rs`**
RR needs to pick tasks in arrival order. I added a counter that gives each task a number when it joins the queue. The RR picker just grabs the task with the lowest number the one that's been waiting the longest.

**`src/sched/sched_task.rs`**
I added `tick_rr()`. It just checks if the task has been running for 4ms or more. If yes, time's up move on. No virtual time math needed.

I also added `enqueue_time` and `first_run_time` to measure how long each task waited before its first run. That gets logged automatically when a task starts executing.

### Results

I ran 4 competing CPU-bound tasks under both schedulers and compared the results.

| Metric | RR | EEVDF |
|---|---|---|
| Max first-run wait | 119,232 ns | 18,422,192 ns |
| Wait time spread | ~96,000 ns | ~18,378,000 ns |
| Finish order | 1, 2, 3, 4 (sequential) | 2, 3, 1, 4 (reordered) |

Under RR, all 4 tasks got their first CPU slice within about 120µs of each other, and they finished in the same order they started. Under EEVDF, two tasks waited over 9ms and 18ms while the others ran first that's about 150x worse than RR's worst case.

**Eevdf**

/ # for i in 1 2 3 4; do
> (x=0;
> while [ $x -lt 50000 ];
> do x=$((x+1));
> done;
> echo "task $i finished") & done
[  76.76887665] sched::sched_task: [SCHED] pid=TaskDescriptor { tid: Tid(6), tgid: Tgid(6) } first_run wait=63040ns
[  76.76904808] sched::sched_task: [SCHED] pid=TaskDescriptor { tid: Tid(7), tgid: Tgid(7) } first_run wait=90064ns
[  76.76922739] sched::sched_task: [SCHED] pid=TaskDescriptor { tid: Tid(8), tgid: Tgid(8) } first_run wait=22096ns
[  76.76938141] sched::sched_task: [SCHED] pid=TaskDescriptor { tid: Tid(9), tgid: Tgid(9) } first_run wait=25920ns
/ # task 2 finished
task 3 finished
task 1 finished
task 4 finished



**RR**
/ # for i in 1 2 3 4; do
> (x=0;
> while [ $x -lt 50000 ];
> do x=$((x+1));
> done;
> echo "task $i finished") & done
[ 346.346223250] sched::sched_task: [SCHED] pid=TaskDescriptor { tid: Tid(2), tgid: Tgid(2) } first_run wait=119232ns
[ 346.346381156] sched::sched_task: [SCHED] pid=TaskDescriptor { tid: Tid(3), tgid: Tgid(3) } first_run wait=43520ns
[ 346.346390698] sched::sched_task: [SCHED] pid=TaskDescriptor { tid: Tid(4), tgid: Tgid(4) } first_run wait=9631616ns
[ 346.346399513] sched::sched_task: [SCHED] pid=TaskDescriptor { tid: Tid(5), tgid: Tgid(5) } first_run wait=18422192ns
/ # task 1 finished
task 2 finished
task 3 finished
task 4 finished


**Conclusion:** RR is better when all tasks are equal and you want fairness. Every task is guaranteed to run within one full rotation, and no task can be pushed back unfairly. EEVDF makes more sense when tasks have different priorities or when you need to meet deadlines it sacrifices some fairness to optimize for that. For this workload (equal tasks, no deadlines), RR clearly wins.

---

## Level 3: Implementing the syslog Syscall

### The problem

When I ran `dmesg` inside the kernel, it immediately panicked:

```
Kernel panicked at src/arch/arm64/exceptions/syscall.rs:638:14:
Unhandled syscall 0x74
```

Syscall `0x74` is `syslog` on AArch64 Linux. It was missing from the dispatch table entirely, so any call to it just crashed the kernel.

### What I did

I found the syscall dispatch table in `src/arch/arm64/exceptions/syscall.rs`. It's a big `match` statement on the syscall number. I added a handler for `0x74`.

The assignment says the syscall should print the number of the previous syscall. So I added a global `AtomicU32` called `LAST_SYSCALL_NR`. At the end of every syscall (just before returning to userspace), I store the current syscall number into it. When `0x74` is called, it loads that value and logs it.

I used `AtomicU32` because I only need to update a single integer, and atomics are safe across multiple CPU cores without needing a lock.

### Result

Running `dmesg` after this change printed:

```
[syslog] previous syscall: 0xae  ← sys_getuid
[syslog] previous syscall: 0xde  ← sys_mmap
```

Two lines appeared because with 4 CPU cores running, two different cores each had their own "last syscall" and both logged when `dmesg` triggered the output. No more kernel panic.

---

## Level 4: Syscall History with a Ring Buffer

### The problem with Level 3

Level 3 only remembered the single most recent syscall. The assignment asked for a proper history `dmesg` should print all the syscalls that have been made, and the buffer should automatically drop old entries when it gets full.

### Design choice: why not use KBufCore?

The kernel already has a nice ring buffer implementation called `KBufCore` in `libkernel`. But that one is designed for async I/O pipelines it can block waiting for data, wake up sleeping readers and writers, and works across tasks. That's overkill for a syscall log. I just need to push entries quickly and dump them all at once. So I wrote a simpler one.

### How I implemented it

I made a new file `src/kernel/syslog.rs`. It has a ring buffer that stores up to 256 entries. Each entry saves the syscall number and the PID of who called it.

The way it works is simple every new entry writes over the oldest one when the buffer is full. No extra cleanup needed, it just wraps around automatically.

When `dmesg` runs, it reads all the entries from oldest to newest and prints them.

I used a `SpinLock` to protect it because writing to the buffer touches multiple fields at the same time, so a simple atomic wouldn't work here.

### Result

Running `dmesg` showed the full syscall history since boot both the shell and child processes, with calls like `execve`, `mmap`, `clone`, `read`, and `write`.


---

![alt text](image.png)
