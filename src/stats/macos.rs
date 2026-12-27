//! macOS: from the Mach kernel and `sysctl`, plus `ioreg` for the GPU, whose load only the I/O Registry has.

#[cfg(target_arch = "aarch64")]
#[path = "smc.rs"]
mod smc;
#[cfg(target_arch = "aarch64")]
#[path = "energy.rs"]
mod energy;

use std::{ffi::CStr, io, mem::size_of, process::Command, ptr::null_mut, thread::sleep, time::Duration};

use super::{CpuTimes, Disk, Gpu, Reading, Space, cores, host_name, short_cpu_name};

pub fn sample(period: Duration) -> io::Result<Reading> {
    #[cfg(target_arch = "aarch64")]
    let energy = energy::Meter::start();
    let before = threads()?;
    sleep(period);
    let after = threads()?;
    #[cfg(target_arch = "aarch64")]
    let watts = energy.and_then(energy::Meter::watts);
    let busy: Vec<f64> = after.iter().zip(&before).map(|(after, before)| after.percent_since(before)).collect();
    // Hyperthreads of a core, on Intel Macs, are numbered next to each other.
    let physical = number(c"hw.physicalcpu").unwrap_or(0) as usize;
    let per_core = busy.len().checked_div(physical).unwrap_or(1).max(1);
    // All one processor: no Mac since the 2012 Mac Pro has had two.
    #[cfg_attr(not(target_arch = "aarch64"), expect(unused_mut))]
    let (cores, mut processors) = cores(busy.iter().enumerate().map(|(thread, pct)| ((), thread / per_core, *pct)));
    #[cfg_attr(not(target_arch = "aarch64"), expect(unused_mut))]
    let mut gpus = gpus();
    #[cfg(target_arch = "aarch64")]
    {
        let temps = smc::temps();
        if let [processor] = &mut processors[..] {
            processor.temp = temps.cpu;
        }
        if let [gpu] = &mut gpus[..] {
            (gpu.watts, gpu.temp) = (watts, temps.gpu);
        }
    }
    Ok(Reading {
        host: host_name(),
        cpu_name: short_cpu_name(&text(c"machdep.cpu.brand_string").unwrap_or_default()),
        cpu: sum(&after).percent_since(&sum(&before)),
        cores,
        processors,
        mem: memory()?,
        gpus,
        disks: disk().into_iter().collect(),
    })
}

fn sum(threads: &[CpuTimes]) -> CpuTimes {
    CpuTimes { idle: threads.iter().map(|t| t.idle).sum(), total: threads.iter().map(|t| t.total).sum() }
}

fn host() -> libc::mach_port_t {
    // SAFETY: no arguments. libc would rather have this come from another crate.
    #[allow(deprecated)]
    unsafe {
        libc::mach_host_self()
    }
}

fn threads() -> io::Result<Vec<CpuTimes>> {
    let (mut count, mut info, mut words) = (0, null_mut(), 0);
    // SAFETY: valid out-pointers. On success `info` points to a load record for each of `count` threads. They are
    // never given back: a page or two, twice, in a program that ends within seconds.
    let loads = unsafe {
        let status = libc::host_processor_info(host(), libc::PROCESSOR_CPU_LOAD_INFO, &mut count, &mut info, &mut words);
        if status != libc::KERN_SUCCESS {
            return Err(io::Error::other(format!("host_processor_info failed with {status}")));
        }
        std::slice::from_raw_parts(info.cast::<libc::processor_cpu_load_info>(), count as usize)
    };
    let times = |load: &libc::processor_cpu_load_info| CpuTimes {
        idle: load.cpu_ticks[libc::CPU_STATE_IDLE as usize].into(),
        total: load.cpu_ticks.iter().map(|&ticks| u64::from(ticks)).sum(),
    };
    Ok(loads.iter().map(times).collect())
}

fn text(name: &CStr) -> Option<String> {
    let mut value = [0u8; 256];
    let mut size = value.len();
    // SAFETY: a NUL-terminated name and a buffer of `size` bytes.
    let status = unsafe { libc::sysctlbyname(name.as_ptr(), value.as_mut_ptr().cast(), &mut size, null_mut(), 0) };
    let value = CStr::from_bytes_until_nul(&value).ok()?;
    (status == 0).then(|| value.to_string_lossy().trim().to_owned())
}

/// The kernel gives these as 4 or 8 bytes. Both kinds of Mac are little-endian, so either reads right.
fn number(name: &CStr) -> Option<u64> {
    let mut value = 0u64;
    let mut size = size_of::<u64>();
    // SAFETY: a NUL-terminated name and a buffer of `size` bytes.
    let status = unsafe { libc::sysctlbyname(name.as_ptr(), (&raw mut value).cast(), &mut size, null_mut(), 0) };
    (status == 0).then_some(value)
}

/// Used is what Activity Monitor calls so: app memory, wired and compressed. Cached files count as free.
fn memory() -> io::Result<Space> {
    let total = number(c"hw.memsize").ok_or_else(io::Error::last_os_error)?;
    // SAFETY: a plain C struct for which all zeroes is valid, and its size in the words the call counts in.
    let (pages, size) = unsafe {
        let mut pages: libc::vm_statistics64 = std::mem::zeroed();
        let mut words = libc::HOST_VM_INFO64_COUNT;
        let status = libc::host_statistics64(host(), libc::HOST_VM_INFO64, (&raw mut pages).cast(), &mut words);
        if status != libc::KERN_SUCCESS {
            return Err(io::Error::other(format!("host_statistics64 failed with {status}")));
        }
        (pages, libc::sysconf(libc::_SC_PAGESIZE) as u64)
    };
    let app = u64::from(pages.internal_page_count).saturating_sub(pages.purgeable_count.into());
    let used = (app + u64::from(pages.wire_count) + u64::from(pages.compressor_page_count)) * size;
    Ok(Space { used: used.min(total), total })
}

/// The built-in disk. Its volumes (system, data, swap) share one space, so what is not free is used, by any of them.
fn disk() -> Option<Disk> {
    // SAFETY: a NUL-terminated path, and a plain C struct for which all zeroes is valid.
    let stat = unsafe {
        let mut stat: libc::statfs = std::mem::zeroed();
        if libc::statfs(c"/".as_ptr(), &mut stat) != 0 {
            return None;
        }
        stat
    };
    let block = u64::from(stat.f_bsize);
    let (total, free) = (stat.f_blocks * block, stat.f_bavail * block);
    Some(Disk { name: "/".into(), space: Space { used: total.saturating_sub(free), total } })
}

fn gpus() -> Vec<Gpu> {
    // By its full path, since an app opened from Finder has a short PATH.
    let out = Command::new("/usr/sbin/ioreg").args(["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"]).output();
    out.map(|out| registry_gpus(&String::from_utf8_lossy(&out.stdout))).unwrap_or_default()
}

/// One entry per GPU, each starting `+-o AGXAcceleratorG13X  <class ...>`, with lines such as
/// `"model" = "Apple M1 Pro"` and `"PerformanceStatistics" = {"Device Utilization %"=5,...}`.
fn registry_gpus(registry: &str) -> Vec<Gpu> {
    registry
        .split("+-o ")
        .skip(1)
        .filter_map(|entry| {
            let (_, load) = entry.split_once("\"Device Utilization %\"=")?;
            let digits = load.split(|c: char| !c.is_ascii_digit()).next()?;
            let model = entry.lines().find_map(|line| line.trim_start_matches([' ', '|']).strip_prefix("\"model\" = "));
            let name = model.map(|model| model.trim().trim_matches(['<', '>', '"']).to_owned()).unwrap_or_else(|| {
                // Intel Macs keep the model elsewhere, but the driver's name tells the maker.
                let maker = ["AMD", "Intel", "NV"].into_iter().find(|maker| entry.starts_with(maker));
                match maker { Some("NV") => "NVIDIA GPU".into(), Some(maker) => format!("{maker} GPU"), None => "GPU".into() }
            });
            Some(Gpu { name, pct: digits.parse::<f64>().ok()?.min(100.0), watts: None, temp: None })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpus_come_from_the_registry() {
        let registry = r#"+-o AGXAcceleratorG13X  <class AGXAcceleratorG13X, id 0x1000005a7, registered, matched, active, busy 0 (0 ms), retain 90>
    {
      "model" = "Apple M1 Pro"
      "PerformanceStatistics" = {"In use system memory"=1,"Renderer Utilization %"=40,"Device Utilization %"=37,"Tiler Utilization %"=9}
    }

+-o AMDRadeonX6000_AMDNavi14GraphicsAccelerator  <class AMDRadeonX6000_AMDNavi14GraphicsAccelerator, id 0x2>
  | {
  |   "PerformanceStatistics" = {"Device Utilization %"=100}
  | }

+-o IntelAccelerator  <class IntelAccelerator, id 0x3>
    {
      "PerformanceStatistics" = {}
    }
"#;
        let got = registry_gpus(registry);
        let got: Vec<_> = got.iter().map(|gpu| (gpu.name.as_str(), gpu.pct)).collect();
        assert_eq!(got, [("Apple M1 Pro", 37.0), ("AMD GPU", 100.0)]);
        assert!(registry_gpus("").is_empty());
    }
}
