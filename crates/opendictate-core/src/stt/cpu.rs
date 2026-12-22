use std::collections::HashSet;

pub const MAX_STT_THREADS: usize = 32;

/// Number of available logical hardware threads.
pub fn logical_cores() -> usize {
    std::thread::available_parallelism()
        .map(|p| p.get())
        .unwrap_or(1)
}

/// Parses /proc/cpuinfo text to count unique (physical_id, core_id) pairs.
pub fn parse_cpuinfo_physical_cores(cpuinfo: &str) -> Option<usize> {
    let mut cores = HashSet::new();
    let mut cur_phys_id: Option<String> = None;
    let mut cur_core_id: Option<String> = None;

    for line in cpuinfo.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if let (Some(phys), Some(core)) = (cur_phys_id.take(), cur_core_id.take()) {
                cores.insert((phys, core));
            }
            continue;
        }

        if let Some((key, val)) = trimmed.split_once(':') {
            let key = key.trim().to_lowercase();
            let val = val.trim().to_string();
            if key == "physical id" {
                cur_phys_id = Some(val);
            } else if key == "core id" {
                cur_core_id = Some(val);
            }
        }
    }

    if let (Some(phys), Some(core)) = (cur_phys_id, cur_core_id) {
        cores.insert((phys, core));
    }

    if cores.is_empty() {
        None
    } else {
        Some(cores.len())
    }
}

/// Detects physical CPU cores this process may use, avoiding logical
/// hyperthreading oversubscription that causes cache thrashing in ONNX Runtime
/// inference. Never more than [`logical_cores`], which honours CPU affinity
/// and cgroup quotas (a container limited to 2 CPUs on a 16-core host).
pub fn physical_cores() -> usize {
    physical_cores_on_host().min(logical_cores()).max(1)
}

/// Physical cores of the whole machine, ignoring limits on this process.
fn physical_cores_on_host() -> usize {
    #[cfg(target_os = "linux")]
    {
        if let Ok(content) = std::fs::read_to_string("/proc/cpuinfo") {
            if let Some(count) = parse_cpuinfo_physical_cores(&content) {
                if count >= 1 {
                    return count;
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        // On macOS, sysctl -n hw.physicalcpu gives physical cores directly.
        if let Ok(output) = std::process::Command::new("sysctl")
            .arg("-n")
            .arg("hw.physicalcpu")
            .output()
        {
            if output.status.success() {
                if let Ok(s) = std::str::from_utf8(&output.stdout) {
                    if let Ok(n) = s.trim().parse::<usize>() {
                        if n >= 1 {
                            return n;
                        }
                    }
                }
            }
        }
    }

    // Conservative cross-platform fallback: if logical count is >= 4 and even,
    // SMT/hyperthreading is common.
    let logical = logical_cores();
    if logical >= 4 && logical % 2 == 0 {
        logical / 2
    } else {
        logical
    }
}

pub(crate) fn benchmark_cpu_key() -> String {
    #[cfg(target_os = "linux")]
    let model = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|info| {
            info.lines()
                .filter_map(|line| line.split_once(':'))
                .find_map(|(key, value)| {
                    matches!(key.trim(), "model name" | "Hardware").then(|| value.trim().to_owned())
                })
        });
    #[cfg(target_os = "macos")]
    let model = std::process::Command::new("sysctl")
        .args(["-n", "machdep.cpu.brand_string"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
    #[cfg(target_os = "windows")]
    let model = std::env::var("PROCESSOR_IDENTIFIER").ok();
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    let model: Option<String> = None;

    format!(
        "{}:{}:{}",
        std::env::consts::ARCH,
        logical_cores(),
        model.unwrap_or_default()
    )
}

/// Computes the optimal intra-op STT thread count based on physical cores,
/// scaling up to 32 threads on high-end hardware without SMT thrashing.
/// `logical` is the number of hardware threads available to this process.
pub fn compute_optimal_stt_threads(physical: usize, logical: usize) -> usize {
    physical.min(logical).clamp(1, MAX_STT_THREADS)
}

/// Returns optimal thread count for offline STT models (Whisper, Parakeet CTC/TDT).
pub fn optimal_stt_threads() -> i32 {
    compute_optimal_stt_threads(physical_cores(), logical_cores()) as i32
}

/// Returns optimal thread count for streaming STT models.
/// Small audio chunks sequentially decoded suffer synchronization overhead beyond 6 threads.
pub fn optimal_streaming_threads() -> i32 {
    physical_cores().clamp(1, 6) as i32
}

/// Returns the thread count for the live-caption model. Measured on a 4-core CPU,
/// 2 threads decode it faster than 4, and they leave the rest to the main model.
pub fn optimal_caption_threads() -> i32 {
    physical_cores().clamp(1, 2) as i32
}

/// Returns the thread count for keyword spotting (KWS). The model is 3.3M and
/// listens all the time, so it should not hold a second core during a decode.
pub fn optimal_kws_threads() -> i32 {
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_physical_cores_bounds() {
        let physical = physical_cores();
        let logical = logical_cores();
        assert!(physical >= 1);
        assert!(logical >= physical);
    }

    #[test]
    fn test_parse_proc_cpuinfo_cores() {
        let fake_cpuinfo = "
processor	: 0
physical id	: 0
core id		: 0

processor	: 1
physical id	: 0
core id		: 1

processor	: 2
physical id	: 0
core id		: 0

processor	: 3
physical id	: 0
core id		: 1
";
        let count = parse_cpuinfo_physical_cores(fake_cpuinfo);
        assert_eq!(count, Some(2));
    }

    #[test]
    fn test_optimal_threads_scaling() {
        assert_eq!(compute_optimal_stt_threads(1, 1), 1);
        assert_eq!(compute_optimal_stt_threads(4, 8), 4);
        assert_eq!(compute_optimal_stt_threads(16, 32), 16);
        assert_eq!(compute_optimal_stt_threads(64, 128), 32); // capped at MAX_STT_THREADS (32)
    }

    #[test]
    fn thread_counts_respect_the_cpus_this_process_may_use() {
        // A 16-core host whose process is limited to 4 CPUs (affinity or a
        // cgroup quota) gets 4 threads, not 16.
        assert_eq!(compute_optimal_stt_threads(16, 4), 4);
        assert_eq!(compute_optimal_stt_threads(8, 1), 1);
        assert_eq!(compute_optimal_stt_threads(0, 0), 1);
        assert!(physical_cores() <= logical_cores());
        assert!(physical_cores() <= physical_cores_on_host());
        assert!(optimal_stt_threads() as usize <= logical_cores());
    }

    #[test]
    fn test_optimal_streaming_and_kws_threads() {
        assert!(optimal_streaming_threads() >= 1 && optimal_streaming_threads() <= 6);
        assert_eq!(optimal_kws_threads(), 1);
        assert!(optimal_caption_threads() >= 1 && optimal_caption_threads() <= 2);
    }
}
