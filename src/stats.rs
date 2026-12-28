//! One reading of the computer's load. Each system has its own reader.

use serde::Serialize;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::sample;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::sample;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::sample;

#[derive(Serialize)]
pub struct Reading {
    /// The computer's name, without a domain; empty if the system does not say.
    host: String,
    /// Such as `AMD Ryzen Threadripper 2950X`; empty if the system does not say.
    cpu_name: String,
    /// Percent, 0 to 100.
    cpu: f64,
    /// Percent for each physical core, one processor's after another's.
    cores: Vec<f64>,
    processors: Vec<Processor>,
    mem: Space,
    gpus: Vec<Gpu>,
    disks: Vec<Disk>,
}

/// A physical processor, of which servers and some workstations have two or more.
#[derive(Serialize)]
struct Processor {
    /// Percent, 0 to 100.
    pct: f64,
    /// How many of the reading's cores are its own.
    cores: usize,
    /// Degrees Celsius, where there is a way to know: Linux and Apple silicon say, and on Windows
    /// LibreHardwareMonitor may.
    #[serde(skip_serializing_if = "Option::is_none")]
    temp: Option<f64>,
}

#[derive(Serialize)]
struct Gpu {
    name: String,
    /// Percent, 0 to 100.
    pct: f64,
    /// Watts in use, where the driver says.
    #[serde(skip_serializing_if = "Option::is_none")]
    watts: Option<f64>,
    /// Degrees Celsius, where the driver says.
    #[serde(skip_serializing_if = "Option::is_none")]
    temp: Option<f64>,
}

/// Bytes.
#[derive(Serialize)]
struct Space {
    used: u64,
    total: u64,
}

#[derive(Serialize)]
struct Disk {
    name: String,
    #[serde(flatten)]
    space: Space,
}

#[derive(Clone, Copy)]
struct CpuTimes {
    idle: u64,
    total: u64,
}

impl CpuTimes {
    fn percent_since(&self, before: &Self) -> f64 {
        let total = self.total.saturating_sub(before.total);
        if total == 0 {
            return 0.0;
        }
        let idle = self.idle.saturating_sub(before.idle).min(total);
        (total - idle) as f64 / total as f64 * 100.0
    }
}

/// `studio.local` is `studio`.
fn short_host_name(name: &str) -> String {
    name.split('.').next().unwrap_or_default().to_string()
}

/// What a program prints, unless it takes too long. A few lines fit in the pipe, so it can't be stuck waiting to be read.
#[cfg(not(target_os = "macos"))]
fn output_within(mut child: std::process::Child, limit: std::time::Duration) -> Option<String> {
    use std::io::Read;
    let start = std::time::Instant::now();
    while matches!(child.try_wait(), Ok(None)) {
        if start.elapsed() > limit {
            let _ = child.kill(); // not waited for: with a hung driver it may never end
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let mut text = String::new();
    child.stdout.take()?.read_to_string(&mut text).ok()?;
    Some(text)
}

#[cfg(unix)]
fn host_name() -> String {
    let mut name = [0u8; 256];
    // SAFETY: the buffer is as long as stated. Its last byte is left out, so it always ends in a zero.
    if unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) } != 0 {
        return String::new();
    }
    let end = name.iter().position(|b| *b == 0).unwrap_or(0);
    short_host_name(&String::from_utf8_lossy(&name[..end]))
}

/// Sorts threads, each given as (processor, core, percent), into cores and processors.
/// A core is as busy as its busiest thread, so one flat-out thread shows as a full core.
fn cores<P: PartialEq, C: PartialEq>(threads: impl IntoIterator<Item = (P, C, f64)>) -> (Vec<f64>, Vec<Processor>) {
    struct Found<P, C> {
        processor: P,
        sum: f64,
        threads: usize,
        cores: Vec<(C, f64)>,
    }
    let mut found: Vec<Found<P, C>> = vec![];
    for (processor, core, pct) in threads {
        let at = found.iter().position(|p| p.processor == processor).unwrap_or_else(|| {
            found.push(Found { processor, sum: 0.0, threads: 0, cores: vec![] });
            found.len() - 1
        });
        let own = &mut found[at];
        own.sum += pct;
        own.threads += 1;
        match own.cores.iter_mut().find(|(name, _)| *name == core) {
            Some((_, busiest)) => *busiest = busiest.max(pct),
            None => own.cores.push((core, pct)),
        }
    }
    let mut processors: Vec<Processor> =
        found.iter().map(|p| Processor { pct: p.sum / p.threads as f64, cores: p.cores.len(), temp: None }).collect();
    // Virtual machines often have a processor for every core, which says nothing about the real ones.
    if processors.len() > 1 && processors.iter().all(|p| p.cores == 1) {
        let pct = processors.iter().map(|p| p.pct).sum::<f64>() / processors.len() as f64;
        processors = vec![Processor { pct, cores: processors.len(), temp: None }];
    }
    (found.into_iter().flat_map(|p| p.cores).map(|(_, pct)| pct).collect(), processors)
}

/// Without the trademarks, core count, clock and built-in graphics that makers add.
fn short_cpu_name(name: &str) -> String {
    let name = name.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let words: Vec<&str> = name
        .split_whitespace()
        .take_while(|word| !matches!(*word, "@" | "w/" | "with") && !word.ends_with("-Core") && !word.ends_with("-Cores"))
        .filter(|word| !matches!(*word, "CPU" | "Processor"))
        .collect();
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn cpu_is_the_share_of_time_not_idle() {
        let before = CpuTimes { idle: 100, total: 200 };
        assert_eq!(CpuTimes { idle: 175, total: 300 }.percent_since(&before), 25.0);
        assert_eq!(CpuTimes { idle: 100, total: 200 }.percent_since(&before), 0.0);
    }

    #[test]
    fn cpu_names_lose_their_padding() {
        for (full, short) in [
            ("AMD Ryzen Threadripper 2950X 16-Core Processor  ", "AMD Ryzen Threadripper 2950X"),
            ("AMD Ryzen Threadripper PRO 5995WX 64-Cores     ", "AMD Ryzen Threadripper PRO 5995WX"),
            ("Intel(R) Core(TM) i7-9700K CPU @ 3.60GHz", "Intel Core i7-9700K"),
            ("13th Gen Intel(R) Core(TM) i9-13900K", "13th Gen Intel Core i9-13900K"),
            ("AMD Ryzen 7 7840U w/ Radeon 780M Graphics", "AMD Ryzen 7 7840U"),
            ("AMD Ryzen 7 5700G with Radeon Graphics", "AMD Ryzen 7 5700G"),
            ("", ""),
        ] {
            assert_eq!(short_cpu_name(full), short);
        }
    }

    #[test]
    fn threads_are_sorted_into_cores_and_processors() {
        let sorted = |threads: &[(u32, u32, f64)]| {
            let (cores, processors) = cores(threads.iter().copied());
            (cores, processors.iter().map(|p| (p.pct, p.cores)).collect::<Vec<_>>())
        };
        // Many servers number their threads by turns: one on the first processor, one on the second.
        let two = [(0, 0, 10.0), (1, 0, 80.0), (0, 1, 30.0), (1, 1, 0.0), (0, 0, 50.0), (1, 0, 100.0), (0, 1, 30.0), (1, 1, 20.0)];
        assert_eq!(sorted(&two), (vec![50.0, 30.0, 100.0, 20.0], vec![(30.0, 2), (50.0, 2)]));
        assert_eq!(sorted(&[(0, 0, 10.0), (1, 0, 30.0)]), (vec![10.0, 30.0], vec![(20.0, 2)]));
        assert_eq!(sorted(&[]), (vec![], vec![]));
    }

    #[test]
    fn host_names_lose_their_domain() {
        for (full, short) in [("studio.local", "studio"), ("dev-pc", "dev-pc"), ("", "")] {
            assert_eq!(short_host_name(full), short);
        }
    }

    #[test]
    fn reads_this_computer() {
        let r = sample(Duration::from_millis(200)).unwrap();
        assert!(!r.host.is_empty());
        assert!((0.0..=100.0).contains(&r.cpu));
        let threads: usize = std::thread::available_parallelism().unwrap().into();
        assert!(!r.cores.is_empty() && r.cores.len() <= threads);
        assert_eq!(r.processors.iter().map(|p| p.cores).sum::<usize>(), r.cores.len());
        assert!(r.processors.iter().all(|p| (0.0..=100.0).contains(&p.pct)));
        assert!(r.mem.used > 0 && r.mem.used < r.mem.total);
        assert!(r.disks.iter().any(|d| d.name == if cfg!(windows) { "C:" } else { "/" }));
        assert!(r.disks.iter().all(|d| d.space.used <= d.space.total));
    }
}
