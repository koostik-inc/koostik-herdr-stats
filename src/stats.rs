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
    /// Percent for each physical core.
    cores: Vec<f64>,
    mem: Space,
    gpus: Vec<Gpu>,
    disks: Vec<Disk>,
}

#[derive(Serialize)]
struct Gpu {
    name: String,
    /// Percent, 0 to 100.
    pct: f64,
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

/// Without the trademarks, core count, clock and built-in graphics that makers add.
fn short_cpu_name(name: &str) -> String {
    let name = name.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let words: Vec<&str> = name
        .split_whitespace()
        .take_while(|word| !matches!(*word, "@" | "w/" | "with") && !word.ends_with("-Core"))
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
        assert!(r.mem.used > 0 && r.mem.used < r.mem.total);
        assert!(r.disks.iter().any(|d| d.name == if cfg!(windows) { "C:" } else { "/" }));
        assert!(r.disks.iter().all(|d| d.space.used <= d.space.total));
    }
}
