//! The processor's and GPU's temperatures on Apple silicon, from the System Management Controller. Apple doesn't document it, but
//! any program may read it, and monitoring tools such as Stats and macmon do. Its sensors' names differ between chips.

use std::{ffi::CStr, ffi::c_char, ffi::c_void, mem::size_of};

/// As the driver lays it out: 80 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Message {
    key: u32,
    version: [u16; 4],
    power_limits: [u32; 4],
    size: u32,
    kind: u32,
    attributes: u8,
    gap: [u8; 3],
    result: u8,
    status: u8,
    command: u8,
    index: u32,
    value: [u8; 32],
}
const _: () = assert!(size_of::<Message>() == 80);

const HANDLE: u32 = 2; // the driver's one method
const READ: u8 = 5;
const KEY_AT: u8 = 8;
const ABOUT: u8 = 9;
const FLOAT: u32 = u32::from_be_bytes(*b"flt ");

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingService(port: u32, matching: *mut c_void) -> u32;
    fn IOServiceOpen(service: u32, task: u32, kind: u32, connection: *mut u32) -> i32;
    fn IOServiceClose(connection: u32) -> i32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IOConnectCallStructMethod(connection: u32, method: u32, input: *const c_void, input_size: usize, output: *mut c_void, output_size: *mut usize) -> i32;
}

/// Degrees Celsius, each averaged over its cores. None on chips whose cores go by other names.
#[derive(Default)]
pub struct Temps {
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
}

pub fn temps() -> Temps {
    let sensors = sensors().unwrap_or_default();
    // Efficiency cores alone would pass for a cool processor.
    Temps { cpu: average(&sensors, b"ep", b'p'), gpu: average(&sensors, b"g", b'g') }
}

fn sensors() -> Option<Vec<([u8; 4], f64)>> {
    let smc = Smc::open()?;
    let count = u32::from_be_bytes(smc.read(*b"#KEY")?.value[..4].try_into().ok()?);
    // The keys are in order, and there are thousands, so look for the first of ours.
    let (mut first, mut end) = (0, count);
    while first < end {
        let middle = first + (end - first) / 2;
        if smc.key_at(middle)? < *b"Te\0\0" { first = middle + 1 } else { end = middle }
    }
    let ours = (first..count).map_while(|index| smc.key_at(index)).take_while(|key| *key < *b"Tq\0\0");
    let sensors = ours.filter(|key| is_core(*key)).filter_map(|key| {
        let answer = smc.read(key)?;
        (answer.kind == FLOAT).then(|| (key, f32::from_le_bytes([answer.value[0], answer.value[1], answer.value[2], answer.value[3]]).into()))
    });
    Some(sensors.collect())
}

/// `Te` are efficiency cores, `Tp` performance ones and `Tg` the GPU's. `Tpx0` and such repeat the highest of several others.
fn is_core(key: [u8; 4]) -> bool {
    matches!(key[..2], [b'T', b'e' | b'g' | b'p']) && key[2] != b'x'
}

/// Of the `kinds` of sensor, if there is one of the kind `needed`. That of a sleeping core may give 0.
fn average(sensors: &[([u8; 4], f64)], kinds: &[u8], needed: u8) -> Option<f64> {
    let real: Vec<_> = sensors.iter().filter(|(key, temp)| kinds.contains(&key[1]) && (10.0..150.0).contains(temp)).collect();
    real.iter().any(|(key, _)| key[1] == needed).then(|| real.iter().map(|(_, temp)| temp).sum::<f64>() / real.len() as f64)
}

struct Smc(u32);

impl Smc {
    fn open() -> Option<Self> {
        let name: &CStr = c"AppleSMC";
        let mut connection = 0;
        // SAFETY: a NUL-terminated name and a valid out-pointer. The search takes over what `IOServiceMatching` made,
        // and the service is released once.
        #[allow(deprecated)]
        let status = unsafe {
            let service = IOServiceGetMatchingService(0, IOServiceMatching(name.as_ptr()));
            if service == 0 {
                return None;
            }
            let status = IOServiceOpen(service, libc::mach_task_self(), 0, &mut connection);
            IOObjectRelease(service);
            status
        };
        (status == 0).then_some(Self(connection))
    }

    fn call(&self, message: Message) -> Option<Message> {
        let mut answer = Message::default();
        let mut size = size_of::<Message>();
        // SAFETY: an open connection, and two messages of the sizes given.
        let status = unsafe {
            IOConnectCallStructMethod(self.0, HANDLE, (&raw const message).cast(), size, (&raw mut answer).cast(), &mut size)
        };
        (status == 0 && answer.result == 0).then_some(answer)
    }

    fn key_at(&self, index: u32) -> Option<[u8; 4]> {
        Some(self.call(Message { command: KEY_AT, index, ..Message::default() })?.key.to_be_bytes())
    }

    /// The value, with its kind.
    fn read(&self, key: [u8; 4]) -> Option<Message> {
        let key = u32::from_be_bytes(key);
        let about = self.call(Message { key, command: ABOUT, ..Message::default() })?;
        let answer = self.call(Message { key, command: READ, size: about.size, ..Message::default() })?;
        Some(Message { kind: about.kind, ..answer })
    }
}

impl Drop for Smc {
    fn drop(&mut self) {
        // SAFETY: opened by IOServiceOpen and closed once.
        unsafe { IOServiceClose(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_awake_cores_count() {
        let cpu = |sensors: &[_]| average(sensors, b"ep", b'p');
        let awake = [(*b"Te05", 40.0), (*b"Tg05", 90.0), (*b"Tp01", 60.0), (*b"Tp05", 0.0)];
        assert_eq!((cpu(&awake), average(&awake, b"g", b'g')), (Some(50.0), Some(90.0)));
        assert_eq!(cpu(&[(*b"Te05", 40.0), (*b"Tp01", 0.0)]), None);
        assert_eq!(cpu(&[]), None);
        assert!(is_core(*b"Tp0a") && is_core(*b"Te05"));
        assert!(!is_core(*b"Tpx0") && !is_core(*b"Tf05") && !is_core(*b"TPD0"));
    }

    #[test]
    fn finds_every_core_sensor_of_this_computer() {
        // Virtual Macs have no controller.
        let Some(smc) = Smc::open() else { return };
        let Some(count) = smc.read(*b"#KEY") else { return };
        let count = u32::from_be_bytes(count.value[..4].try_into().unwrap());
        let keys: Vec<_> = (0..count).filter_map(|index| smc.key_at(index)).collect();
        assert!(keys.is_sorted(), "the search needs them in order");
        let by_search = sensors().unwrap().len();
        let one_by_one = keys.iter().filter(|key| is_core(**key) && smc.read(**key).is_some_and(|answer| answer.kind == FLOAT));
        assert_eq!(by_search, one_by_one.count());
    }
}
