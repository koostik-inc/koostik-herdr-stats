//! One reading of the computer's load, from Win32 and the performance counters
//! Task Manager uses. No vendor SDK, so any GPU with a WDDM 2 driver works.

use std::{collections::HashMap, io, mem::size_of, ptr::null, ptr::null_mut, thread::sleep, time::Duration};

use serde::Serialize;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, FILETIME},
    Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives},
    System::{
        Performance::{
            PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
            PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery,
            PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
        },
        Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
        SystemInformation::{
            GetLogicalProcessorInformationEx, GlobalMemoryStatusEx, MEMORYSTATUSEX, RelationProcessorCore,
            SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
        },
        Threading::GetSystemTimes,
    },
};

const DRIVE_FIXED: u32 = 3;

#[derive(Serialize)]
pub struct Reading {
    /// Such as `AMD Ryzen Threadripper 2950X`; empty if Windows does not say.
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

pub fn sample(period: Duration) -> io::Result<Reading> {
    let counters = Counters::open();
    let before = CpuTimes::now()?;
    sleep(period);
    let cpu = CpuTimes::now()?.percent_since(&before);
    counters.collect();
    Ok(Reading {
        cpu_name: short_cpu_name(&cpu_name()),
        cpu,
        cores: cores(&core_masks(), &threads(Counters::values(counters.threads))),
        mem: memory()?,
        gpus: gpus(adapters().unwrap_or_default(), Counters::values(counters.engines)),
        disks: disks(),
    })
}

struct CpuTimes {
    idle: u64,
    /// Kernel (which includes idle) plus user.
    total: u64,
}

impl CpuTimes {
    fn now() -> io::Result<Self> {
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut idle, mut kernel, mut user) = (zero, zero, zero);
        // SAFETY: three valid out-pointers.
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        Ok(Self { idle: ticks(idle), total: ticks(kernel) + ticks(user) })
    }

    fn percent_since(&self, before: &Self) -> f64 {
        let total = self.total.saturating_sub(before.total);
        if total == 0 {
            return 0.0;
        }
        let idle = self.idle.saturating_sub(before.idle).min(total);
        (total - idle) as f64 / total as f64 * 100.0
    }
}

fn cpu_name() -> String {
    let key = wide(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
    let value = wide("ProcessorNameString");
    let mut name = [0u16; 128];
    let mut bytes = size_of_val(&name) as u32;
    // SAFETY: NUL-terminated names and a buffer of `bytes` bytes, which the call NUL-terminates.
    unsafe {
        let status = RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            name.as_mut_ptr().cast(),
            &mut bytes,
        );
        if status == ERROR_SUCCESS { from_wide(name.as_ptr()) } else { String::new() }
    }
}

/// Without the trademarks, core count and clock that makers add.
fn short_cpu_name(name: &str) -> String {
    let name = name.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let words: Vec<&str> = name
        .split_whitespace()
        .take_while(|word| *word != "@" && !word.ends_with("-Core"))
        .filter(|word| !matches!(*word, "CPU" | "Processor"))
        .collect();
    words.join(" ")
}

fn memory() -> io::Result<Space> {
    // SAFETY: a plain C struct for which all zeroes is valid; dwLength is set as the API requires.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Space { used: status.ullTotalPhys - status.ullAvailPhys, total: status.ullTotalPhys })
}

/// Every fixed drive with a letter. Ones that can't be read (locked) are left out.
fn disks() -> Vec<Disk> {
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(bit, _)| mask & (1 << bit) != 0)
        .filter_map(|(_, letter)| {
            let root = wide(&format!("{letter}:\\"));
            let (mut total, mut free) = (0u64, 0u64);
            // SAFETY: `root` is NUL-terminated and outlives both calls; null out-pointers are allowed.
            let read = unsafe {
                GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED
                    && GetDiskFreeSpaceExW(root.as_ptr(), null_mut(), &mut total, &mut free) != 0
            };
            read.then(|| Disk {
                name: format!("{letter}:"),
                space: Space { used: total.saturating_sub(free), total },
            })
        })
        .collect()
}

/// The two counters that need a reading at each end of the period.
struct Counters {
    query: PDH_HQUERY,
    threads: Option<PDH_HCOUNTER>,
    engines: Option<PDH_HCOUNTER>,
}

impl Counters {
    /// Takes the first reading.
    fn open() -> Self {
        let mut this = Self { query: null_mut(), threads: None, engines: None };
        // SAFETY: a valid out-pointer; Drop closes the query.
        if unsafe { PdhOpenQueryW(null(), 0, &mut this.query) } == ERROR_SUCCESS {
            this.threads = this.add(r"\Processor Information(*)\% Processor Time");
            this.engines = this.add(r"\GPU Engine(*)\Utilization Percentage");
            this.collect();
        }
        this
    }

    fn add(&self, path: &str) -> Option<PDH_HCOUNTER> {
        let path = wide(path);
        let mut counter = null_mut();
        // SAFETY: an open query, a NUL-terminated path and a valid out-pointer.
        (unsafe { PdhAddEnglishCounterW(self.query, path.as_ptr(), 0, &mut counter) } == ERROR_SUCCESS).then_some(counter)
    }

    fn collect(&self) {
        // SAFETY: an open query. A failure shows up as values without data.
        unsafe { PdhCollectQueryData(self.query) };
    }

    /// Every instance of a counter; 0 for one without data (a process that came or went).
    fn values(counter: Option<PDH_HCOUNTER>) -> Vec<(String, f64)> {
        let Some(counter) = counter else { return vec![] };
        let (mut bytes, mut count) = (0u32, 0u32);
        // SAFETY: the first call only asks for the size. The buffer is then at least that big and aligned for
        // the items, whose name pointers point into it, so they are read before it is dropped.
        unsafe {
            if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, null_mut()) != PDH_MORE_DATA {
                return vec![];
            }
            let item = size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let mut buffer: Vec<PDH_FMT_COUNTERVALUE_ITEM_W> = Vec::with_capacity((bytes as usize).div_ceil(item));
            if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, buffer.as_mut_ptr())
                != ERROR_SUCCESS
            {
                return vec![];
            }
            std::slice::from_raw_parts(buffer.as_ptr(), count as usize)
                .iter()
                .map(|i| {
                    let valid = matches!(i.FmtValue.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA);
                    (from_wide(i.szName), if valid { i.FmtValue.Anonymous.doubleValue } else { 0.0 })
                })
                .collect()
        }
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        if !self.query.is_null() {
            // SAFETY: opened by PdhOpenQueryW and closed once.
            unsafe { PdhCloseQuery(self.query) };
        }
    }
}

/// Instances are `group,number`, with `_Total` ones between. In numeric order.
fn threads(instances: Vec<(String, f64)>) -> Vec<f64> {
    let mut threads: Vec<((u32, u32), f64)> = instances
        .into_iter()
        .filter_map(|(name, value)| {
            let (group, number) = name.split_once(',')?;
            Some(((group.parse().ok()?, number.parse().ok()?), value.clamp(0.0, 100.0)))
        })
        .collect();
    threads.sort_by_key(|(at, _)| *at);
    threads.into_iter().map(|(_, value)| value).collect()
}

/// Each physical core's threads, as (processor group, mask).
fn core_masks() -> Vec<(u16, usize)> {
    let mut bytes = 0u32;
    // SAFETY: the first call only asks for the size. The buffer is at least that big and aligned for the records,
    // which are walked by their own sizes. A core is always in one group, so its one mask is inside its record.
    unsafe {
        GetLogicalProcessorInformationEx(RelationProcessorCore, null_mut(), &mut bytes);
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
        let start = buffer.as_mut_ptr().cast::<u8>();
        if GetLogicalProcessorInformationEx(RelationProcessorCore, start.cast(), &mut bytes) == 0 {
            return vec![];
        }
        let mut masks = vec![];
        let mut at = 0;
        while at < bytes as usize {
            let record = start.add(at).cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>();
            let mask = (*record).Anonymous.Processor.GroupMask[0];
            masks.push((mask.Group, mask.Mask));
            at += (*record).Size as usize;
        }
        masks
    }
}

/// A core is as busy as its busiest thread, so one flat-out thread shows as a full core.
fn cores(masks: &[(u16, usize)], threads: &[f64]) -> Vec<f64> {
    let mut owners: Vec<(u16, u32, usize)> = masks
        .iter()
        .enumerate()
        .flat_map(|(core, &(group, mask))| {
            (0..usize::BITS).filter(move |bit| mask & (1 << bit) != 0).map(move |bit| (group, bit, core))
        })
        .collect();
    if owners.len() != threads.len() {
        return vec![];
    }
    owners.sort_unstable();
    let mut cores = vec![0.0f64; masks.len()];
    for ((_, _, core), value) in owners.into_iter().zip(threads) {
        cores[core] = cores[core].max(*value);
    }
    cores
}

struct Adapter {
    /// As counter instances write it, in lower case: `0x00000000_0x0000c9b2`.
    luid: String,
    name: String,
}

/// The real GPUs. Windows also counts its software renderer's work as a GPU's.
fn adapters() -> windows::core::Result<Vec<Adapter>> {
    let mut list: Vec<Adapter> = vec![];
    // SAFETY: plain DXGI calls; enumeration ends with an error past the last adapter.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        for i in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(i) else { break };
            let about = adapter.GetDesc1()?;
            let luid = format!("0x{:08x}_0x{:08x}", about.AdapterLuid.HighPart, about.AdapterLuid.LowPart);
            if about.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 && list.iter().all(|a| a.luid != luid) {
                let end = about.Description.iter().position(|&c| c == 0).unwrap_or(about.Description.len());
                list.push(Adapter { luid, name: String::from_utf16_lossy(&about.Description[..end]).trim().to_owned() });
            }
        }
    }
    Ok(list)
}

/// Instances are one per process and engine (`pid_4_luid_0x00000000_0x0000C9B2_phys_0_eng_0_engtype_3D`).
/// As in Task Manager, a GPU is as busy as its busiest engine, summed over processes.
fn gpus(adapters: Vec<Adapter>, instances: Vec<(String, f64)>) -> Vec<Gpu> {
    let mut engines: HashMap<String, f64> = HashMap::new();
    for (name, value) in instances {
        if let Some((_, engine)) = name.to_ascii_lowercase().split_once("_luid_") {
            *engines.entry(engine.to_owned()).or_default() += value;
        }
    }
    if engines.is_empty() {
        return vec![]; // no counters, which is not the same as idle
    }
    adapters
        .into_iter()
        .map(|adapter| {
            let own = engines.iter().filter(|(engine, _)| engine.starts_with(&adapter.luid));
            Gpu { name: adapter.name, pct: own.map(|(_, v)| *v).fold(0.0, f64::max).min(100.0) }
        })
        .collect()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// # Safety
/// `p` must point to a NUL-terminated UTF-16 string.
unsafe fn from_wide(p: *const u16) -> String {
    unsafe {
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_is_the_share_of_time_not_idle() {
        let before = CpuTimes { idle: 100, total: 200 };
        assert_eq!(CpuTimes { idle: 175, total: 300 }.percent_since(&before), 25.0);
        assert_eq!(CpuTimes { idle: 100, total: 200 }.percent_since(&before), 0.0);
    }

    #[test]
    fn threads_come_in_numeric_order_without_totals() {
        let of = |list: &[(&str, f64)]| threads(list.iter().map(|(n, v)| (n.to_string(), *v)).collect());
        let got = of(&[("0,10", 3.0), ("0,2", 2.0), ("0,_Total", 9.0), ("1,0", 4.0), ("_Total", 9.0), ("0,0", 1.0)]);
        assert_eq!(got, [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn a_core_is_as_busy_as_its_busiest_thread() {
        let masks = [(0, 0b0011), (0, 0b0100), (1, 0b0011)];
        assert_eq!(cores(&masks, &[10.0, 90.0, 20.0, 5.0, 1.0]), [90.0, 20.0, 5.0]);
        assert!(cores(&masks, &[10.0]).is_empty());
    }

    #[test]
    fn gpus_are_the_real_ones_at_their_busiest_engine() {
        let adapter = |luid: &str| Adapter { luid: format!("0x00000000_{luid}"), name: luid.into() };
        let real = || vec![adapter("0x0000000a"), adapter("0x0000000c")];
        let instances = [
            ("pid_1_luid_0x00000000_0x0000000A_phys_0_eng_0_engtype_3D", 30.0),
            ("pid_2_luid_0x00000000_0x0000000A_phys_0_eng_0_engtype_3D", 25.0),
            ("pid_1_luid_0x00000000_0x0000000A_phys_0_eng_1_engtype_Copy", 50.0),
            ("pid_1_luid_0x00000000_0x0000000B_phys_0_eng_0_engtype_3D", 99.0),
        ];
        let got = gpus(real(), instances.iter().map(|(n, v)| (n.to_string(), *v)).collect());
        assert_eq!(got.iter().map(|g| g.pct).collect::<Vec<_>>(), [55.0, 0.0]);
        assert!(gpus(real(), vec![]).is_empty());
    }

    #[test]
    fn cpu_names_lose_their_padding() {
        for (full, short) in [
            ("AMD Ryzen Threadripper 2950X 16-Core Processor  ", "AMD Ryzen Threadripper 2950X"),
            ("Intel(R) Core(TM) i7-9700K CPU @ 3.60GHz", "Intel Core i7-9700K"),
            ("13th Gen Intel(R) Core(TM) i9-13900K", "13th Gen Intel Core i9-13900K"),
            ("", ""),
        ] {
            assert_eq!(short_cpu_name(full), short);
        }
    }

    #[test]
    fn reads_this_computer() {
        let r = sample(Duration::from_millis(200)).unwrap();
        assert!((0.0..=100.0).contains(&r.cpu));
        let threads: usize = std::thread::available_parallelism().unwrap().into();
        assert!(!r.cores.is_empty() && r.cores.len() <= threads);
        assert!(r.mem.used > 0 && r.mem.used < r.mem.total);
        assert!(r.disks.iter().any(|d| d.name == "C:" && d.space.used <= d.space.total));
    }
}
