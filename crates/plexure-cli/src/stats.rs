//! Measuring the memory used by plexure and its Python workers (Linux).

use std::io::ErrorKind;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The least time between asking about GPU memory.
const GPU_INTERVAL: Duration = Duration::from_secs(2);

/// `VmRSS` of `/proc/<pid>/status`, in bytes.
fn parse_rss(status: &str) -> Option<u64> {
    let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
    let kib: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kib * 1024)
}

/// The RAM a process occupies; `pid` may be `self`.
pub fn ram(pid: &str) -> Option<u64> {
    parse_rss(&std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?)
}

/// The bytes the processes `pids` use, from the lines `pid, MiB` that
/// `nvidia-smi` writes, one per process and GPU.
fn parse_gpu(output: &str, pids: &[u32]) -> u64 {
    output
        .lines()
        .filter_map(|line| {
            let (pid, mib) = line.split_once(',')?;
            let pid: u32 = pid.trim().parse().ok()?;
            let mib: u64 = mib.trim().parse().ok()?;
            pids.contains(&pid).then_some(mib << 20)
        })
        .sum()
}

/// What `command` (`nvidia-smi`) says `pids` use. `Err(true)` if there is no such
/// command.
fn query_gpu(command: &str, pids: &[u32]) -> Result<u64, bool> {
    let output = Command::new(command)
        .args([
            "--query-compute-apps=pid,used_memory",
            "--format=csv,noheader,nounits",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| e.kind() == ErrorKind::NotFound)?;
    if !output.status.success() {
        return Err(false);
    }
    Ok(parse_gpu(&String::from_utf8_lossy(&output.stdout), pids))
}

#[derive(Default)]
struct State {
    /// What the latest answer was about, and what it said.
    answer: Option<(Vec<u32>, u64)>,
    asked: Option<Instant>,
    busy: bool,
    /// There is no `nvidia-smi`.
    absent: bool,
}

/// GPU memory, as far as `nvidia-smi` knows (NVIDIA only). Asking takes a while, so
/// it happens on a thread of its own and the answer is that of a moment ago.
#[derive(Clone, Default)]
pub struct Gpu {
    state: Arc<Mutex<State>>,
}

impl Gpu {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What the processes `pids` used, and asks anew if that was a while ago.
    pub fn used(&self, pids: &[u32]) -> Option<u64> {
        self.used_by("nvidia-smi", pids)
    }

    fn used_by(&self, command: &'static str, pids: &[u32]) -> Option<u64> {
        if pids.is_empty() {
            return None;
        }
        let mut state = self.lock();
        let due = state.asked.is_none_or(|t| t.elapsed() >= GPU_INTERVAL);
        if due && !state.busy && !state.absent {
            state.busy = true;
            state.asked = Some(Instant::now());
            let (gpu, pids) = (self.clone(), pids.to_vec());
            std::thread::spawn(move || {
                let answer = query_gpu(command, &pids);
                let mut state = gpu.lock();
                state.busy = false;
                state.absent = answer == Err(true);
                state.answer = answer.ok().map(|bytes| (pids, bytes));
            });
        }
        let (about, bytes) = state.answer.as_ref()?;
        (about == pids).then_some(*bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_resident_size() {
        let status = "Name:\tpython3\nVmPeak:\t  999 kB\nVmRSS:\t   2048 kB\nThreads:\t1\n";
        assert_eq!(parse_rss(status), Some(2 << 20));
        assert_eq!(parse_rss("Name:\tzombie\n"), None);
        assert!(ram("self").unwrap() > 0);
    }

    #[test]
    fn adds_up_the_gpu_memory_of_the_processes() {
        let output = "12, 100\n34, 7\n12, 20\n56, [N/A]\n";
        assert_eq!(parse_gpu(output, &[12, 56]), 120 << 20);
        assert_eq!(parse_gpu(output, &[1]), 0);
    }

    #[test]
    fn without_nvidia_smi_there_is_no_telling() {
        let gpu = Gpu::default();
        assert_eq!(gpu.used_by("/nonexistent/nvidia-smi", &[1]), None);
        let started = Instant::now();
        while gpu.lock().busy && started.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(gpu.lock().absent);
        assert_eq!(gpu.used_by("/nonexistent/nvidia-smi", &[1]), None);
    }
}
