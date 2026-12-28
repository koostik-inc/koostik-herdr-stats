//! Linux: from `/proc` and `/sys`, plus `nvidia-smi` for NVIDIA, whose driver publishes no load there.

use std::{
    collections::HashMap,
    ffi::CString,
    fs, io,
    path::Path,
    process::{Child, Command, Stdio},
    thread::sleep,
    time::Duration,
};

use super::{CpuTimes, Disk, Gpu, Reading, Space, cores, host_name, output_within, short_cpu_name};

const SYS: &str = "/sys";
/// AMD's names by chip, part of Mesa's libdrm.
const AMD_NAMES: &str = "/usr/share/libdrm/amdgpu.ids";
/// AMD's figure is of the moment, so it is read this often and averaged.
const AMD_READS: u32 = 10;
/// How long `nvidia-smi` may take after the period. It wakes the driver first where nothing else holds it open.
const NVIDIA_WAIT: Duration = Duration::from_secs(5);

pub fn sample(period: Duration) -> io::Result<Reading> {
    let nvidia = Nvidia::ask(Path::new(SYS));
    let amd = amd_cards(Path::new(SYS), &fs::read_to_string(AMD_NAMES).unwrap_or_default());
    let mut busy: Vec<Vec<f64>> = vec![vec![]; amd.len()];
    let before = cpu_times(&fs::read_to_string("/proc/stat")?);
    for _ in 0..AMD_READS {
        sleep(period / AMD_READS);
        for (card, reads) in amd.iter().zip(&mut busy) {
            reads.extend(card.busy());
        }
    }
    let after = cpu_times(&fs::read_to_string("/proc/stat")?);

    let whole = |times: &Threads| times.get(&None).copied().ok_or_else(|| io::Error::other("/proc/stat has no cpu line"));
    let mut gpus: Vec<Gpu> = amd
        .into_iter()
        .zip(busy)
        .filter(|(_, reads)| !reads.is_empty())
        .map(|(card, reads)| {
            let (watts, temp) = card.power_and_heat();
            Gpu { name: card.name, pct: reads.iter().sum::<f64>() / reads.len() as f64, watts, temp }
        })
        .collect();
    gpus.extend(nvidia.answer());
    let threads = threads(&before, &after, place_of);
    let mut packages: Vec<String> = vec![]; // in the order `cores` finds them
    for (package, ..) in &threads {
        if !packages.contains(package) {
            packages.push(package.clone());
        }
    }
    let (cores, mut processors) = cores(threads);
    if processors.len() == packages.len() {
        for (processor, temp) in processors.iter_mut().zip(cpu_temps(Path::new(SYS), &packages)) {
            processor.temp = temp;
        }
    }
    Ok(Reading {
        host: host_name(),
        cpu_name: short_cpu_name(&cpu_name(&fs::read_to_string("/proc/cpuinfo").unwrap_or_default())),
        cpu: whole(&after)?.percent_since(&whole(&before)?),
        cores,
        processors,
        mem: memory(&fs::read_to_string("/proc/meminfo")?)?,
        gpus,
        disks: disks(&fs::read_to_string("/proc/self/mountinfo")?),
    })
}

/// By thread number; `None` is all of them together.
type Threads = HashMap<Option<u32>, CpuTimes>;

fn cpu_times(stat: &str) -> Threads {
    stat.lines()
        .filter_map(|line| {
            let mut words = line.strip_prefix("cpu")?.split(' ');
            let number = words.next()?;
            let number = if number.is_empty() { None } else { Some(number.parse().ok()?) };
            // user nice system idle iowait irq softirq steal; the guest times after them are already in user and nice.
            let ticks: Vec<u64> = words.filter(|w| !w.is_empty()).take(8).map_while(|w| w.parse().ok()).collect();
            let idle = ticks.get(3)? + ticks.get(4).unwrap_or(&0);
            Some((number, CpuTimes { idle, total: ticks.iter().sum() }))
        })
        .collect()
}

/// What the system says of a thread's place.
fn topology(thread: u32, file: &str) -> Option<String> {
    read_word(format!("{SYS}/devices/system/cpu/cpu{thread}/topology/{file}"))
}

/// The threads' processors and cores. Those sharing a core have the same siblings, such as `0,16`.
fn place_of(thread: u32) -> (String, String) {
    let core = topology(thread, "thread_siblings_list").unwrap_or_else(|| thread.to_string());
    (topology(thread, "physical_package_id").unwrap_or_default(), core)
}

/// Each thread with its processor and core, in order of number.
fn threads(before: &Threads, after: &Threads, place_of: impl Fn(u32) -> (String, String)) -> Vec<(String, String, f64)> {
    let mut threads: Vec<(u32, f64)> = after
        .iter()
        .filter_map(|(number, times)| Some(((*number)?, times.percent_since(before.get(number)?))))
        .collect();
    threads.sort_by_key(|(number, _)| *number);
    let placed = threads.into_iter().map(|(number, pct)| {
        let (processor, core) = place_of(number);
        (processor, core, pct)
    });
    placed.collect()
}

/// Each processor's temperature in degrees Celsius, by the numbers in `packages`.
fn cpu_temps(sys: &Path, packages: &[String]) -> Vec<Option<f64>> {
    let mut temps = vec![None; packages.len()];
    let mut unnumbered: Vec<(String, f64)> = vec![];
    for monitor in fs::read_dir(sys.join("class/hwmon")).into_iter().flatten().flatten().map(|entry| entry.path()) {
        let degrees = |n: u32| Some(read_word(monitor.join(format!("temp{n}_input")))?.parse::<f64>().ok()? / 1000.0);
        let labelled = |wanted: &str| {
            (1..=4).find(|n| read_word(monitor.join(format!("temp{n}_label"))).is_some_and(|label| label == wanted))
        };
        match read_word(monitor.join("name")).as_deref() {
            Some("coretemp") => {
                for (package, temp) in packages.iter().zip(&mut temps) {
                    if let Some(n) = labelled(&format!("Package id {package}")) {
                        *temp = degrees(n);
                    }
                }
            }
            // On some AMD models Tctl, for the fans, is up to 27 degrees above the real one, which is then Tdie.
            Some("k10temp" | "zenpower" | "cpu_thermal") => {
                let device = fs::canonicalize(monitor.join("device")).unwrap_or_else(|_| monitor.clone());
                unnumbered.extend(degrees(labelled("Tdie").unwrap_or(1)).map(|t| (device.to_string_lossy().into_owned(), t)));
            }
            _ => {}
        }
    }
    // AMD's sensors don't name their processor, but are in its order. Early ones have several each: the hottest counts.
    unnumbered.sort_by(|a, b| a.0.cmp(&b.0));
    if !unnumbered.is_empty() && !packages.is_empty() && unnumbered.len() % packages.len() == 0 {
        let each = unnumbered.len() / packages.len();
        for (temp, own) in temps.iter_mut().zip(unnumbered.chunks(each)) {
            *temp = own.iter().map(|(_, t)| *t).reduce(f64::max);
        }
    }
    temps
}

/// Empty on ARM, which has no such line.
fn cpu_name(cpuinfo: &str) -> String {
    let line = cpuinfo.lines().find(|line| line.starts_with("model name"));
    line.and_then(|line| line.split_once(':')).map(|(_, name)| name.trim().to_owned()).unwrap_or_default()
}

/// Used is what programs could not get, so caches count as free.
fn memory(meminfo: &str) -> io::Result<Space> {
    let bytes = |name: &str| {
        let line = meminfo.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':'));
        line.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok())
            .map(|kib| kib * 1024)
            .ok_or_else(|| io::Error::other(format!("/proc/meminfo has no {name}")))
    };
    let total = bytes("MemTotal")?;
    Ok(Space { used: total.saturating_sub(bytes("MemAvailable")?), total })
}

fn disks(mountinfo: &str) -> Vec<Disk> {
    let disk = |disk: Mounted| {
        let space = together(disk.parts.iter().filter_map(|(_, at)| used_and_available(at)));
        (space.total > 0).then_some(Disk { name: disk.at, space })
    };
    mounts(mountinfo).into_iter().filter_map(disk).collect()
}

/// Bytes, as `df` counts them: what is set aside for root is neither used nor available.
fn used_and_available(at: &str) -> Option<(u64, u64)> {
    let path = CString::new(at).ok()?;
    // SAFETY: a NUL-terminated path, and a plain C struct for which all zeroes is valid.
    let stat = unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(path.as_ptr(), &mut stat) != 0 {
            return None;
        }
        stat
    };
    // The types differ between systems.
    #[allow(clippy::unnecessary_cast)]
    let (block, blocks, free, available) =
        (stat.f_frsize as u64, stat.f_blocks as u64, stat.f_bfree as u64, stat.f_bavail as u64);
    Some((blocks.saturating_sub(free) * block, available * block))
}

/// A disk's parts, each given as (used, available). Each says what it uses itself, but they share what is available,
/// of which a quota may let some have less.
fn together(parts: impl Iterator<Item = (u64, u64)>) -> Space {
    let (used, available) = parts.fold((0, 0), |(used, most), (own, available)| (used + own, most.max(available)));
    Space { used, total: used + available }
}

/// A built-in disk that is in use.
struct Mounted {
    disk: String,
    /// The shortest path it is mounted at.
    at: String,
    /// Its parts, each with one of its paths. Only a ZFS pool has several: its datasets.
    parts: Vec<(String, String)>,
}

/// Each built-in disk once, however often it is mounted (btrfs subvolumes, bind mounts).
fn mounts(mountinfo: &str) -> Vec<Mounted> {
    let mut found: Vec<Mounted> = vec![];
    for line in mountinfo.lines() {
        // id parent major:minor root MOUNT OPTIONS [tags] - TYPE SOURCE options
        let Some((mount, disk)) = line.split_once(" - ") else { continue };
        let mount: Vec<&str> = mount.split(' ').collect();
        let disk: Vec<&str> = disk.split(' ').collect();
        let ([_, _, _, _, at, options, ..], [kind, source, ..]) = (&mount[..], &disk[..]) else { continue };
        let at = unescape(at);
        let disk = match *kind {
            "zfs" => source.split('/').next().unwrap_or(source), // the pool, which its datasets share
            _ if source.starts_with("/dev/") && !source.starts_with("/dev/loop") => source,
            _ => continue,
        };
        let within = |folder: &str| at.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        let read_only = options.split(',').any(|option| option == "ro");
        if at != "/" && (read_only || ["/boot", "/efi", "/etc", "/media", "/run"].into_iter().any(within)) {
            continue;
        }
        let part = (source.to_string(), at.clone());
        match found.iter_mut().find(|other| other.disk == disk) {
            Some(known) => {
                if at.len() < known.at.len() {
                    known.at = at;
                }
                if known.parts.iter().all(|(other, _)| other != source) {
                    known.parts.push(part);
                }
            }
            None => found.push(Mounted { disk: disk.to_owned(), at, parts: vec![part] }),
        }
    }
    found.sort_by(|a, b| a.at.cmp(&b.at));
    found
}

/// Mount points have spaces and such as three octal digits: `/mnt/my\040disk`.
fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut at) = (vec![], 0);
    while at < bytes.len() {
        let code = text.get(at + 1..at + 4).filter(|_| bytes[at] == b'\\').and_then(|c| u8::from_str_radix(c, 8).ok());
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 4 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn read_word(file: impl AsRef<Path>) -> Option<String> {
    Some(fs::read_to_string(file).ok()?.trim().to_owned())
}

/// Whether a device is powered down. Asking it for its load would wake it, and drain a laptop's battery.
fn suspended(device: &Path) -> bool {
    read_word(device.join("power/runtime_status")).as_deref() == Some("suspended")
}

struct AmdCard {
    name: String,
    device: std::path::PathBuf,
}

impl AmdCard {
    fn busy(&self) -> Option<f64> {
        if suspended(&self.device) {
            return Some(0.0);
        }
        Some(read_word(self.device.join("gpu_busy_percent"))?.parse::<f64>().ok()?.clamp(0.0, 100.0))
    }

    /// Watts and degrees Celsius. Which file has the watts depends on the card.
    fn power_and_heat(&self) -> (Option<f64>, Option<f64>) {
        if suspended(&self.device) {
            return (None, None);
        }
        let monitor = fs::read_dir(self.device.join("hwmon")).into_iter().flatten().flatten().next().map(|entry| entry.path());
        let read = |file| read_word(monitor.as_ref()?.join(file))?.parse::<f64>().ok();
        (read("power1_average").or_else(|| read("power1_input")).map(|w| w / 1e6), read("temp1_input").map(|t| t / 1000.0))
    }
}

/// Cards of the `amdgpu` driver. The older `radeon` one has no load to read.
fn amd_cards(sys: &Path, names: &str) -> Vec<AmdCard> {
    let mut cards: Vec<(u32, AmdCard)> = fs::read_dir(sys.join("class/drm"))
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            // `card0`, not its connectors such as `card0-DP-1`.
            let number = entry.file_name().to_str()?.strip_prefix("card")?.parse().ok()?;
            let device = entry.path().join("device");
            if read_word(device.join("vendor"))? != "0x1002" || !device.join("gpu_busy_percent").exists() {
                return None;
            }
            let id = |file| u32::from_str_radix(read_word(device.join(file))?.trim_start_matches("0x"), 16).ok();
            let name = id("device").zip(id("revision")).and_then(|(chip, revision)| amd_name(names, chip, revision));
            Some((number, AmdCard { name: name.unwrap_or_else(|| "AMD Radeon Graphics".into()), device }))
        })
        .collect();
    cards.sort_by_key(|(number, _)| *number);
    cards.into_iter().map(|(_, card)| card).collect()
}

/// From lines such as `744C, C8, AMD Radeon RX 7900 XTX`.
fn amd_name(names: &str, chip: u32, revision: u32) -> Option<String> {
    names.lines().find_map(|line| {
        let mut parts = line.splitn(3, ',').map(str::trim);
        let mut is = |wanted| Some(u32::from_str_radix(parts.next()?, 16).ok()? == wanted);
        (is(chip)? && is(revision)?).then(|| parts.next().map(str::to_owned))?
    })
}

/// `nvidia-smi` comes with NVIDIA's driver. It runs during the period, so it adds no time.
enum Nvidia {
    Asked(Child),
    Asleep,
    None,
}

impl Nvidia {
    fn ask(sys: &Path) -> Self {
        if nvidia_asleep(sys) {
            return Self::Asleep;
        }
        Command::new("nvidia-smi")
            .args(["--query-gpu=name,utilization.gpu,power.draw,temperature.gpu", "--format=csv,noheader,nounits"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_or(Self::None, Self::Asked)
    }

    fn answer(self) -> Vec<Gpu> {
        let child = match self {
            Self::Asked(child) => child,
            Self::Asleep => return vec![Gpu { name: "NVIDIA GPU".into(), pct: 0.0, watts: None, temp: None }],
            Self::None => return vec![],
        };
        nvidia_gpus(&output_within(child, NVIDIA_WAIT).unwrap_or_default())
    }
}

/// Lines such as `NVIDIA GeForce RTX 3090, 12, 254.45, 75`, with `[N/A]` for what a GPU can't say.
fn nvidia_gpus(text: &str) -> Vec<Gpu> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.rsplitn(4, ',').map(str::trim); // from the end, since a name may have commas
            let (temp, watts, pct, name) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
            let pct = pct.parse::<f64>().ok()?.clamp(0.0, 100.0);
            Some(Gpu { name: name.to_owned(), pct, watts: watts.parse().ok(), temp: temp.parse().ok() })
        })
        .collect()
}

/// Whether there are GPUs on NVIDIA's own driver and all are powered down.
fn nvidia_asleep(sys: &Path) -> bool {
    let mut gpus = fs::read_dir(sys.join("bus/pci/devices"))
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|device| {
            read_word(device.join("vendor")).as_deref() == Some("0x10de")
                && read_word(device.join("class")).is_some_and(|class| class.starts_with("0x03"))
                && fs::read_link(device.join("driver")).is_ok_and(|driver| driver.ends_with("nvidia"))
        })
        .peekable();
    gpus.peek().is_some() && gpus.all(|device| suspended(&device))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A made-up `/sys`, deleted when dropped.
    struct FakeSys(PathBuf);

    impl FakeSys {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("herdr-stats-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }

        fn device(&self, at: &str, files: &[(&str, &str)]) {
            for (file, text) in files {
                let file = self.0.join(at).join(file);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, format!("{text}\n")).unwrap();
            }
        }
    }

    impl Drop for FakeSys {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn cpu_and_cores_come_from_the_difference() {
        let before = cpu_times("cpu  10 0 10 80 0 0 0 0 0 0\ncpu0 0 0 0 0 0 0 0 0 0 0\ncpu1 0 0 0 0 0 0 0 0 0 0\ncpu10 0 0 0 0 0 0 0 0 0 0\nintr 5\n");
        // Waiting for a disk is idle, and guest time is not counted twice.
        let after = cpu_times("cpu  60 0 10 100 30 0 0 0 50 0\ncpu0 10 0 0 90 0 0 0 0 0 0\ncpu1 80 0 0 20 0 0 0 0 0 0\ncpu10 0 0 25 75 0 0 0 0 0 0\nintr 9\n");
        assert_eq!(after[&None].percent_since(&before[&None]), 50.0);
        let place = |thread| ("0".into(), if thread == 10 { "10".into() } else { "0-1".into() });
        let (cores, processors) = cores(threads(&before, &after, place));
        assert_eq!((cores, processors[0].cores), (vec![80.0, 25.0], 2));
    }

    #[test]
    fn memory_counts_caches_as_free() {
        let got = memory("MemTotal:       1000 kB\nMemFree:         100 kB\nMemAvailable:    600 kB\n").unwrap();
        assert_eq!((got.used, got.total), (400 * 1024, 1000 * 1024));
        assert!(memory("MemTotal: 1000 kB\n").is_err());
    }

    #[test]
    fn cpu_name_is_absent_on_arm() {
        assert_eq!(cpu_name("processor\t: 0\nmodel name\t: Some CPU: X\nmodel name\t: Other\n"), "Some CPU: X");
        assert_eq!(cpu_name("processor\t: 0\nBogoMIPS\t: 108.00\n"), "");
    }

    #[test]
    fn each_built_in_disk_is_listed_once() {
        let line = |at: &str, options: &str, kind: &str, source: &str| {
            format!("85 69 8:48 / {at} {options},relatime shared:1 - {kind} {source} rw\n")
        };
        let info = [
            line("/home", "rw", "btrfs", "/dev/nvme0n1p2"), // a subvolume of the root disk
            line("/", "rw", "btrfs", "/dev/nvme0n1p2"),
            line("/boot/efi", "rw", "vfat", "/dev/nvme0n1p1"),
            line("/mnt/my\\040disk", "rw", "ext4", "/dev/mapper/data"),
            line("/snap/core/1", "ro", "squashfs", "/dev/loop3"),
            line("/run/media/me/USB", "rw", "exfat", "/dev/sdc1"),
            line("/usr/src/headers", "ro", "ext4", "/dev/sdb"),
            line("/proc", "rw", "proc", "proc"),
            line("/mnt/share", "rw", "nfs4", "server:/share"),
            line("/tank/photos", "rw", "zfs", "tank/photos"),
            line("/tank", "rw", "zfs", "tank"),
            line("/bootcamp", "rw", "ntfs3", "/dev/sdd1"),
        ];
        let at = |info: &str| mounts(info).into_iter().map(|disk| disk.at).collect::<Vec<_>>();
        assert_eq!(at(&info.concat()), ["/", "/bootcamp", "/mnt/my disk", "/tank"]);
        // A root that can't be written still counts.
        assert_eq!(at(&line("/", "ro", "ext4", "/dev/sda1")), ["/"]);
    }

    #[test]
    fn a_pool_is_as_full_as_its_datasets_together() {
        let line = |at: &str, kind: &str, source: &str| format!("85 69 0:48 / {at} rw shared:1 - {kind} {source} rw\n");
        let info = [
            line("/tank/photos", "zfs", "tank/photos"),
            line("/srv/photos", "zfs", "tank/photos"), // the same one again
            line("/tank", "zfs", "tank"),
            line("/home", "btrfs", "/dev/sda2"),
            line("/", "btrfs", "/dev/sda2"),
        ];
        let got = mounts(&info.concat());
        let parts = |i: usize| got[i].parts.iter().map(|(_, at)| at.as_str()).collect::<Vec<_>>();
        assert_eq!((got.len(), parts(0), parts(1)), (2, vec!["/home"], vec!["/tank/photos", "/tank"]));

        let space = |parts: &[(u64, u64)]| {
            let space = together(parts.iter().copied());
            (space.used, space.total)
        };
        assert_eq!(space(&[(1, 100), (800, 100), (99, 20)]), (900, 1000));
        assert_eq!(space(&[(30, 70)]), (30, 100));
        assert_eq!(space(&[]), (0, 0));
    }

    #[test]
    fn mount_points_are_unescaped() {
        assert_eq!(unescape(r"/a\040b\134c"), r"/a b\c");
        assert_eq!(unescape(r"/é\04"), r"/é\04");
    }

    #[test]
    fn amd_cards_have_names_and_loads() {
        let sys = FakeSys::new("amd");
        let amd = |chip, busy, power| {
            [("vendor", "0x1002"), ("device", chip), ("revision", "0xc8"), ("gpu_busy_percent", busy), ("power/runtime_status", power)]
        };
        sys.device("class/drm/card10/device", &amd("0x744c", "37", "active"));
        sys.device("class/drm/card2/device", &amd("0x9999", "99", "suspended"));
        sys.device("class/drm/card0/device", &[("vendor", "0x8086")]);
        sys.device("class/drm/card1/device", &[("vendor", "0x1002")]); // the radeon driver
        sys.device("class/drm/card10-DP-1", &[("status", "connected")]);
        let cards = amd_cards(&sys.0, "# Names\n1.0.0\n744C,\tCC,\tAMD Radeon RX 7900 XT\n744C,\tC8,\tAMD Radeon RX 7900 XTX\n");
        let got: Vec<_> = cards.iter().map(|card| (card.name.as_str(), card.busy())).collect();
        assert_eq!(got, [("AMD Radeon Graphics", Some(0.0)), ("AMD Radeon RX 7900 XTX", Some(37.0))]);
        assert_eq!(cards[1].power_and_heat(), (None, None));
        let monitor = |at, watts| sys.device(at, &[(watts, "254000000"), ("temp1_input", "75000")]);
        monitor("class/drm/card10/device/hwmon/hwmon4", "power1_average");
        monitor("class/drm/card2/device/hwmon/hwmon5", "power1_input");
        assert_eq!(cards[1].power_and_heat(), (Some(254.0), Some(75.0)));
        assert_eq!(cards[0].power_and_heat(), (None, None), "asleep");
        assert!(amd_cards(Path::new("/nowhere"), "").is_empty());
    }

    #[test]
    fn intel_processors_find_their_temperature_by_number() {
        let sys = FakeSys::new("coretemp");
        let intel = |label, input| [("name", "coretemp"), ("temp1_label", label), ("temp1_input", input), ("temp2_label", "Core 0"), ("temp2_input", "99000")];
        sys.device("class/hwmon/hwmon2", &intel("Package id 1", "51000"));
        sys.device("class/hwmon/hwmon3", &intel("Package id 0", "43500"));
        sys.device("class/hwmon/hwmon0", &[("name", "nvme"), ("temp1_input", "70000")]);
        let packages = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        assert_eq!(cpu_temps(&sys.0, &packages(&["0", "1", "2"])), [Some(43.5), Some(51.0), None]);
        assert_eq!(cpu_temps(Path::new("/nowhere"), &packages(&["0"])), [None]);
    }

    #[test]
    fn amd_processors_take_their_temperatures_in_order() {
        let sys = FakeSys::new("k10temp");
        let one = ["0".to_string()];
        sys.device("class/hwmon/hwmon1", &[("name", "k10temp"), ("temp1_label", "Tctl"), ("temp1_input", "77000"), ("temp2_label", "Tdie"), ("temp2_input", "50000")]);
        assert_eq!(cpu_temps(&sys.0, &one), [Some(50.0)]);
        sys.device("class/hwmon/hwmon2", &[("name", "k10temp"), ("temp1_label", "Tctl"), ("temp1_input", "62000")]);
        assert_eq!(cpu_temps(&sys.0, &one), [Some(62.0)]);
        assert_eq!(cpu_temps(&sys.0, &["0".to_string(), "1".to_string()]), [Some(50.0), Some(62.0)]);
    }

    #[test]
    fn nvidia_lines_become_gpus() {
        let got = nvidia_gpus("NVIDIA GeForce RTX 3090, 12, 254.45, 75\nTesla, odd name, 100, [N/A], 60\nNVIDIA Old, [N/A], 9, 9\nNo devices were found\n");
        let got: Vec<_> = got.iter().map(|gpu| (gpu.name.as_str(), gpu.pct, gpu.watts, gpu.temp)).collect();
        let odd = ("Tesla, odd name", 100.0, None, Some(60.0));
        assert_eq!(got, [("NVIDIA GeForce RTX 3090", 12.0, Some(254.45), Some(75.0)), odd]);
    }

    #[test]
    fn nvidia_is_left_alone_only_when_all_of_it_sleeps() {
        let sys = FakeSys::new("nvidia");
        let add = |at: &str, class, power| {
            let at = format!("bus/pci/devices/{at}");
            sys.device(&at, &[("vendor", "0x10de"), ("class", class), ("power/runtime_status", power)]);
            std::os::unix::fs::symlink("../../../bus/pci/drivers/nvidia", sys.0.join(at).join("driver")).unwrap();
        };
        assert!(!nvidia_asleep(&sys.0), "none is not asleep");
        add("0000:01:00.0", "0x030000", "suspended");
        add("0000:01:00.1", "0x040300", "active"); // its sound
        assert!(nvidia_asleep(&sys.0));
        add("0000:02:00.0", "0x030200", "active");
        assert!(!nvidia_asleep(&sys.0));
    }
}
