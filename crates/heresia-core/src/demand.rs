//! What the user can see, so per-process detail is gathered for it and for nothing else.
//!
//! Every process always gets the cheap identity and counters the tree, the sort and the
//! aggregates need. Measurements that cost a file read or more per process (disk I/O,
//! GPU accounting) are gathered only for the processes in [`Demand::processes`], unless a
//! sort or an aggregate needs one for every process. A measurement that was not gathered
//! is reported as not measured, never as zero and never as an old value.
use crate::ProcessKey;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// How widely one per-process measurement is gathered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    /// Every process: the measurement is sorted by or aggregated over all of them.
    #[default]
    All,
    /// Only the processes in [`Demand::processes`].
    Visible,
    /// No process: nothing shows, sorts or aggregates by this measurement.
    Nothing,
}

impl Coverage {
    // Only the Linux collector reads per-process detail selectively; other platforms gather everything.
    #[cfg(any(target_os = "linux", target_os = "android", test))]
    fn includes(self, demanded: bool) -> bool {
        match self {
            Self::All => true,
            Self::Visible => demanded,
            Self::Nothing => false,
        }
    }
}

/// The processes the interface shows or acts on, and which measurements it shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Demand {
    /// Processes with a row on screen (including the members of an application row that is
    /// on screen), the selected process and the target of an open menu or request.
    pub processes: HashSet<ProcessKey>,
    /// Disk read and write bytes.
    pub io: Coverage,
    /// GPU utilization and memory.
    pub gpu: Coverage,
}

impl Demand {
    /// Gather every measurement for every process: the default before an interface says
    /// what it shows, and for one-shot snapshots.
    pub fn everything() -> Self {
        Self {
            processes: HashSet::new(),
            io: Coverage::All,
            gpu: Coverage::All,
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android", test))]
    pub(crate) fn wants_io(&self, key: ProcessKey) -> bool {
        self.io.includes(self.processes.contains(&key))
    }

    #[cfg(any(target_os = "linux", target_os = "android", test))]
    pub(crate) fn wants_gpu(&self, key: ProcessKey) -> bool {
        self.gpu.includes(self.processes.contains(&key))
    }

    /// Whether the process is on screen, so its executable is rechecked promptly.
    #[cfg(any(target_os = "linux", target_os = "android", test))]
    pub(crate) fn watches(&self, key: ProcessKey) -> bool {
        self.processes.contains(&key)
    }
}

impl Default for Demand {
    fn default() -> Self {
        Self::everything()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(pid: u32) -> ProcessKey {
        ProcessKey { pid, start_time: 1 }
    }

    #[test]
    fn coverage_decides_which_processes_are_measured() {
        let mut demand = Demand::everything();
        assert!(demand.wants_io(key(1)) && demand.wants_gpu(key(1)));
        demand.processes.insert(key(2));
        demand.io = Coverage::Visible;
        demand.gpu = Coverage::Nothing;
        assert!(demand.wants_io(key(2)));
        assert!(!demand.wants_io(key(1)), "off screen and not sorted by");
        assert!(!demand.wants_gpu(key(2)), "no GPU column: nothing is read");
        assert!(demand.watches(key(2)) && !demand.watches(key(1)));
        // A reused PID is a different process with the same number.
        assert!(!demand.wants_io(ProcessKey {
            start_time: 2,
            ..key(2)
        }));
    }
}
