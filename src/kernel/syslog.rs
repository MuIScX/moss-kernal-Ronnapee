use crate::sync::SpinLock;
use alloc::string::String;
use core::fmt::Write;

const SYSLOG_CAPACITY: usize = 256;

struct SyscallEntry {
    nr: u32,
    pid: u32,
}

struct SyslogBuf {
    entries: [SyscallEntry; SYSLOG_CAPACITY],
    head: usize,
    count: usize,
}

impl SyslogBuf {
    const fn new() -> Self {
        Self {
            entries: [const { SyscallEntry { nr: 0, pid: 0 } }; SYSLOG_CAPACITY],
            head: 0,
            count: 0,
        }
    }

    fn push(&mut self, nr: u32, pid: u32) {
        self.entries[self.head] = SyscallEntry { nr, pid };
        self.head = (self.head + 1) % SYSLOG_CAPACITY;
        if self.count < SYSLOG_CAPACITY {
            self.count += 1;
        }
    }

    fn format_all(&self) -> String {
        let mut out = String::new();
        let start = if self.count < SYSLOG_CAPACITY {
            0
        } else {
            self.head
        };
        for i in 0..self.count {
            let idx = (start + i) % SYSLOG_CAPACITY;
            let e = &self.entries[idx];
            let _ = write!(out, "[syscall] pid={} nr=0x{:x}\n", e.pid, e.nr);
        }
        out
    }
}

static SYSLOG: SpinLock<SyslogBuf> = SpinLock::new(SyslogBuf::new());

pub fn syslog_record(nr: u32, pid: u32) {
    SYSLOG.lock_save_irq().push(nr, pid);
}

pub fn syslog_dump() -> String {
    SYSLOG.lock_save_irq().format_all()
}
