//! Windows: from Win32 and the performance counters
//! Task Manager uses. No vendor SDK, so any GPU with a WDDM 2 driver works.

#[path = "libre.rs"]
mod libre;

use std::{
    collections::HashMap,
    env, io,
    mem::size_of,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    ptr::null,
    ptr::null_mut,
    thread::{self, sleep},
    time::Duration,
};


use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
use windows_sys::Wdk::Graphics::Direct3D::{
    D3DKMT_ADAPTER_PERFDATA, D3DKMT_ADAPTERADDRESS, D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYADAPTERINFO,
    D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo, KMTQAITYPE_ADAPTERADDRESS, KMTQAITYPE_ADAPTERPERFDATA,
    KMTQUERYADAPTERINFOTYPE,
};
use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, FILETIME, LUID},
    Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, QueryDosDeviceW},
    System::{
        Performance::{
            PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
            PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery,
            PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
        },
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
        SystemInformation::{
            ComputerNameDnsHostname, GROUP_AFFINITY, GetComputerNameExW, GetLogicalProcessorInformationEx, GlobalMemoryStatusEx, MEMORYSTATUSEX, LOGICAL_PROCESSOR_RELATIONSHIP,
            RelationProcessorCore, RelationProcessorPackage, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
        },
        Threading::GetSystemTimes,
    },
};

use super::{CpuTimes, Disk, Gpu, Reading, Space, cores, output_within, short_cpu_name, short_host_name};

const DRIVE_FIXED: u32 = 3;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// How long `nvidia-smi` may take after the period.
const NVIDIA_WAIT: Duration = Duration::from_secs(3);

pub fn sample(period: Duration) -> io::Result<Reading> {
    let temps = thread::spawn(libre::cpu_temps); // during the period, so it adds no time
    let nvidia = ask_nvidia();
    let counters = Counters::open();
    let before = CpuTimes::now()?;
    sleep(period);
    let mut cpu = CpuTimes::now()?.percent_since(&before);
    counters.collect();
    let core_masks = masks(RelationProcessorCore);
    let threads = threads(&masks(RelationProcessorPackage), &core_masks, &loads(Counters::values(counters.threads)));
    // With several groups, `GetSystemTimes` may only cover this program's own.
    if core_masks.iter().flatten().any(|&(group, _)| group > 0) && !threads.is_empty() {
        cpu = threads.iter().map(|(.., pct)| pct).sum::<f64>() / threads.len() as f64;
    }
    let (cores, mut processors) = cores(threads);
    let temps = temps.join().unwrap_or_default();
    if temps.len() == processors.len() {
        for (processor, temp) in processors.iter_mut().zip(temps) {
            processor.temp = temp;
        }
    }
    let adapters = adapters().unwrap_or_default();
    let nvidia = nvidia_cards(&nvidia.and_then(|child| output_within(child, NVIDIA_WAIT)).unwrap_or_default());
    let power_and_heat: Vec<_> = adapters.iter().map(|adapter| adapter.power_and_heat(&nvidia)).collect();
    let mut gpus = gpus(adapters, Counters::values(counters.engines));
    for (gpu, own) in gpus.iter_mut().zip(power_and_heat) {
        (gpu.watts, gpu.temp) = own;
    }
    Ok(Reading {
        host: host_name(),
        cpu_name: short_cpu_name(&cpu_name()),
        cpu,
        cores,
        processors,
        mem: memory()?,
        gpus,
        disks: disks(),
    })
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
}

fn host_name() -> String {
    let mut name = [0u16; 256];
    let mut len = name.len() as u32;
    // SAFETY: `len` is the buffer's length, and becomes the name's.
    if unsafe { GetComputerNameExW(ComputerNameDnsHostname, name.as_mut_ptr(), &mut len) } == 0 {
        return String::new();
    }
    short_host_name(&String::from_utf16_lossy(&name[..len as usize]))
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

fn memory() -> io::Result<Space> {
    // SAFETY: a plain C struct for which all zeroes is valid; dwLength is set as the API requires.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Space { used: status.ullTotalPhys - status.ullAvailPhys, total: status.ullTotalPhys })
}

/// Every fixed drive with a letter. Ones that can't be read (locked) are left out, and so are letters for a folder.
fn disks() -> Vec<Disk> {
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(bit, _)| mask & (1 << bit) != 0)
        .filter(|(_, letter)| !is_folder(&device_of(*letter)))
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

/// What a drive letter stands for, such as `\Device\HarddiskVolume3`. Empty if Windows doesn't say.
fn device_of(letter: char) -> String {
    let name = wide(&format!("{letter}:"));
    let mut device = [0u16; 1024];
    // SAFETY: a NUL-terminated name and a buffer of the length given, which the call NUL-terminates.
    unsafe {
        if QueryDosDeviceW(name.as_ptr(), device.as_mut_ptr(), device.len() as u32) == 0 {
            return String::new();
        }
        from_wide(device.as_ptr())
    }
}

/// Whether `subst` made the letter, for a folder on a drive that is listed itself: `\??\C:\Work`.
fn is_folder(device: &str) -> bool {
    device.strip_prefix(r"\??\").is_some_and(|path| path.as_bytes().get(1) == Some(&b':'))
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
fn loads(instances: Vec<(String, f64)>) -> Vec<f64> {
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

/// The threads of each core or processor, as (processor group, mask). More than 64 threads take several groups.
type Masks = Vec<Vec<(u16, usize)>>;

fn masks(of: LOGICAL_PROCESSOR_RELATIONSHIP) -> Masks {
    let mut bytes = 0u32;
    // SAFETY: the first call only asks for the size. The buffer is at least that big and aligned for the records,
    // which are walked by their own sizes. Each holds `GroupCount` masks, one after another.
    unsafe {
        GetLogicalProcessorInformationEx(of, null_mut(), &mut bytes);
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
        let start = buffer.as_mut_ptr().cast::<u8>();
        if GetLogicalProcessorInformationEx(of, start.cast(), &mut bytes) == 0 {
            return vec![];
        }
        let mut masks = vec![];
        let mut at = 0;
        while at < bytes as usize {
            let record = start.add(at).cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>();
            let count = (*record).Anonymous.Processor.GroupCount as usize;
            let first = (&raw const (*record).Anonymous.Processor.GroupMask).cast::<GROUP_AFFINITY>();
            masks.push((0..count).map(|i| ((*first.add(i)).Group, (*first.add(i)).Mask)).collect());
            at += (*record).Size as usize;
        }
        masks
    }
}

/// Each thread's processor, core and load. None if the loads aren't those of the cores' threads.
fn threads(processors: &Masks, cores: &Masks, loads: &[f64]) -> Vec<(usize, usize, f64)> {
    let mut places: Vec<(u16, u32, usize)> = vec![];
    for (core, masks) in cores.iter().enumerate() {
        for &(group, mask) in masks {
            places.extend((0..usize::BITS).filter(|bit| mask & (1 << bit) != 0).map(|bit| (group, bit, core)));
        }
    }
    if places.len() != loads.len() {
        return vec![];
    }
    places.sort_unstable();
    let processor = |group: u16, bit: u32| {
        processors.iter().position(|p| p.iter().any(|&(g, mask)| g == group && mask & (1usize << bit) != 0))
    };
    places.into_iter().zip(loads).map(|((group, bit, core), pct)| (processor(group, bit).unwrap_or(0), core, *pct)).collect()
}

struct Adapter {
    /// As counter instances write it, in lower case: `0x00000000_0x0000c9b2`.
    luid: String,
    id: LUID,
    name: String,
}

impl Adapter {
    /// Watts and degrees Celsius. Windows has a temperature for most, but only a share of the most they may use.
    fn power_and_heat(&self, nvidia: &[NvidiaCard]) -> (Option<f64>, Option<f64>) {
        let mut open = D3DKMT_OPENADAPTERFROMLUID { AdapterLuid: self.id, hAdapter: 0 };
        // SAFETY: a valid struct, whose handle is closed below.
        if unsafe { D3DKMTOpenAdapterFromLuid(&mut open) } != 0 {
            return (None, None);
        }
        let at = query::<D3DKMT_ADAPTERADDRESS>(open.hAdapter, KMTQAITYPE_ADAPTERADDRESS);
        let state = query::<D3DKMT_ADAPTER_PERFDATA>(open.hAdapter, KMTQAITYPE_ADAPTERPERFDATA);
        // SAFETY: the handle opened above, closed once.
        unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: open.hAdapter }) };
        let own = at.and_then(|at| nvidia.iter().find(|card| card.at == (at.BusNumber, at.DeviceNumber, at.FunctionNumber)));
        let tenths = state.map(|state| state.Temperature).filter(|&tenths| tenths > 0);
        (own.and_then(|card| card.watts), own.and_then(|card| card.temp).or(tenths.map(|tenths| f64::from(tenths) / 10.0)))
    }
}

/// `T` must be the plain struct that goes with `kind`.
fn query<T: Default>(adapter: u32, kind: KMTQUERYADAPTERINFOTYPE) -> Option<T> {
    let mut answer = T::default();
    let mut question = D3DKMT_QUERYADAPTERINFO {
        hAdapter: adapter,
        Type: kind,
        pPrivateDriverData: (&raw mut answer).cast(),
        PrivateDriverDataSize: size_of::<T>() as u32,
    };
    // SAFETY: an open adapter, and room for the answer of the size stated.
    (unsafe { D3DKMTQueryAdapterInfo(&mut question) } == 0).then_some(answer)
}

struct NvidiaCard {
    /// PCI bus, device and function.
    at: (u32, u32, u32),
    watts: Option<f64>,
    temp: Option<f64>,
}

/// `nvidia-smi` comes with NVIDIA's driver, and runs during the period. Not on battery: it would keep a laptop's GPU awake.
fn ask_nvidia() -> Option<Child> {
    // SAFETY: a plain C struct for which all zeroes is valid, and a valid out-pointer.
    let on_battery = unsafe {
        let mut power: SYSTEM_POWER_STATUS = std::mem::zeroed();
        GetSystemPowerStatus(&mut power) != 0 && power.ACLineStatus == 0
    };
    if on_battery {
        return None;
    }
    Command::new(PathBuf::from(env::var_os("SystemRoot")?).join(r"System32\nvidia-smi.exe"))
        .args(["--query-gpu=pci.bus_id,power.draw,temperature.gpu", "--format=csv,noheader,nounits"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()
}

/// Lines such as `00000000:41:00.0, 254.45, 75`, with `[N/A]` for what a card can't say.
fn nvidia_cards(text: &str) -> Vec<NvidiaCard> {
    let card = |line: &str| {
        let mut parts = line.split(',').map(str::trim);
        let mut at = parts.next()?.split([':', '.']).skip(1).map(|part| u32::from_str_radix(part, 16).ok());
        let at = (at.next()??, at.next()??, at.next()??);
        Some(NvidiaCard { at, watts: parts.next()?.parse().ok(), temp: parts.next()?.parse().ok() })
    };
    text.lines().filter_map(card).collect()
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
                let id = LUID { LowPart: about.AdapterLuid.LowPart, HighPart: about.AdapterLuid.HighPart };
                list.push(Adapter { luid, id, name: String::from_utf16_lossy(&about.Description[..end]).trim().to_owned() });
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
            Gpu { name: adapter.name, pct: own.map(|(_, v)| *v).fold(0.0, f64::max).min(100.0), watts: None, temp: None }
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
    fn threads_come_in_numeric_order_without_totals() {
        let of = |list: &[(&str, f64)]| loads(list.iter().map(|(n, v)| (n.to_string(), *v)).collect());
        let got = of(&[("0,10", 3.0), ("0,2", 2.0), ("0,_Total", 9.0), ("1,0", 4.0), ("_Total", 9.0), ("0,0", 1.0)]);
        assert_eq!(got, [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn letters_for_folders_are_not_drives() {
        assert!(is_folder(r"\??\C:\Work") && is_folder(r"\??\D:\"));
        assert!(!is_folder(r"\Device\HarddiskVolume3") && !is_folder(r"\??\Volume{0a1b}\") && !is_folder(""));
        assert!(device_of('C').starts_with(r"\Device\"));
    }

    #[test]
    fn threads_find_their_core_and_processor() {
        let cores = vec![vec![(0, 0b0011)], vec![(0, 0b0100)], vec![(1, 0b0011)]];
        let processors = vec![vec![(0, 0b0011)], vec![(0, 0b0100), (1, 0b0011)]];
        let got = threads(&processors, &cores, &[10.0, 90.0, 20.0, 5.0, 1.0]);
        assert_eq!(got, [(0, 0, 10.0), (0, 0, 90.0), (1, 1, 20.0), (1, 2, 5.0), (1, 2, 1.0)]);
        assert!(threads(&processors, &cores, &[10.0]).is_empty());
    }

    #[test]
    fn gpus_are_the_real_ones_at_their_busiest_engine() {
        let adapter = |luid: &str| Adapter { luid: format!("0x00000000_{luid}"), id: LUID::default(), name: luid.into() };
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
    fn windows_knows_temperatures_by_itself() {
        for adapter in adapters().unwrap_or_default() {
            let (watts, temp) = adapter.power_and_heat(&[]);
            println!("{}: {temp:?}", adapter.name);
            assert!(watts.is_none() && temp.is_none_or(|temp| (0.0..150.0).contains(&temp)));
        }
    }

    #[test]
    fn nvidia_cards_are_known_by_their_place() {
        let got = nvidia_cards("00000000:41:00.0, 254.45, 75\n00000000:0A:1F.1, [N/A], 60\nNo devices were found\n");
        let got: Vec<_> = got.iter().map(|card| (card.at, card.watts, card.temp)).collect();
        assert_eq!(got, [((0x41, 0, 0), Some(254.45), Some(75.0)), ((0xa, 0x1f, 1), None, Some(60.0))]);
    }
}
