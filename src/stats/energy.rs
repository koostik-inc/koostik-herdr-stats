//! The watts an Apple silicon GPU uses, from the energy counters behind `powermetrics`. Apple doesn't document their
//! library, so it is looked up while running: without it there are no watts, but everything else works.

use std::{ffi::CStr, ffi::c_char, ffi::c_void, mem::transmute, ptr::null, time::Instant};

type Ref = *const c_void;
const UTF8: u32 = 0x0800_0100;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(allocator: Ref, text: *const c_char, encoding: u32) -> Ref;
    fn CFStringGetCString(string: Ref, buffer: *mut c_char, size: isize, encoding: u32) -> u8;
    fn CFDictionaryCreateMutableCopy(allocator: Ref, capacity: isize, dictionary: Ref) -> Ref;
    fn CFDictionaryGetValue(dictionary: Ref, key: Ref) -> Ref;
    fn CFArrayGetCount(array: Ref) -> isize;
    fn CFArrayGetValueAtIndex(array: Ref, index: isize) -> Ref;
}

type CopyChannels = unsafe extern "C" fn(Ref, Ref, u64, u64, u64) -> Ref;
type Subscribe = unsafe extern "C" fn(Ref, Ref, *mut Ref, u64, Ref) -> Ref;
type Sample = unsafe extern "C" fn(Ref, Ref, Ref) -> Ref;
type Text = unsafe extern "C" fn(Ref) -> Ref;
type Number = unsafe extern "C" fn(Ref, i32) -> i64;

/// Measures from `start` to `watts`. What the library makes is never given back: the program ends within seconds.
pub struct Meter {
    library: *mut c_void,
    subscription: Ref,
    channels: Ref,
    before: Ref,
    since: Instant,
}

impl Meter {
    pub fn start() -> Option<Self> {
        // SAFETY: NUL-terminated names, and functions called as monitoring tools do, with results checked for null.
        unsafe {
            let library = libc::dlopen(c"/usr/lib/libIOReport.dylib".as_ptr(), libc::RTLD_LAZY);
            if library.is_null() {
                return None;
            }
            let copy_channels: CopyChannels = transmute(find(library, c"IOReportCopyChannelsInGroup")?);
            let subscribe: Subscribe = transmute(find(library, c"IOReportCreateSubscription")?);
            let sample: Sample = transmute(find(library, c"IOReportCreateSamples")?);
            let all = some(copy_channels(string(c"Energy Model"), null(), 0, 0, 0))?;
            let wanted = some(CFDictionaryCreateMutableCopy(null(), 0, all))?;
            let mut channels = null();
            let subscription = some(subscribe(null(), wanted, &mut channels, 0, null()))?;
            let before = some(sample(subscription, some(channels)?, null()))?;
            Some(Self { library, subscription, channels, before, since: Instant::now() })
        }
    }

    pub fn watts(self) -> Option<f64> {
        // SAFETY: as above. The channels are only read while `used` holds them.
        unsafe {
            let sample: Sample = transmute(find(self.library, c"IOReportCreateSamples")?);
            let delta: Sample = transmute(find(self.library, c"IOReportCreateSamplesDelta")?);
            let name: Text = transmute(find(self.library, c"IOReportChannelGetChannelName")?);
            let unit: Text = transmute(find(self.library, c"IOReportChannelGetUnitLabel")?);
            let number: Number = transmute(find(self.library, c"IOReportSimpleGetIntegerValue")?);
            let after = some(sample(self.subscription, self.channels, null()))?;
            let seconds = self.since.elapsed().as_secs_f64();
            let used = some(delta(self.before, after, null()))?;
            let list = some(CFDictionaryGetValue(used, string(c"IOReportChannels")))?;
            let channels = (0..CFArrayGetCount(list)).map(|i| CFArrayGetValueAtIndex(list, i));
            // Chips made of two halves may have one for each.
            let joules = channels.filter(|&channel| text(name(channel)).ends_with("GPU Energy")).filter_map(|channel| {
                Some(number(channel, 0) as f64 * per_joule(text(unit(channel)).trim())?)
            });
            let joules: Vec<f64> = joules.collect();
            (!joules.is_empty() && seconds > 0.0).then(|| joules.iter().sum::<f64>().max(0.0) / seconds)
        }
    }
}

fn per_joule(unit: &str) -> Option<f64> {
    Some(match unit {
        "mJ" => 1e-3,
        "uJ" => 1e-6,
        "nJ" => 1e-9,
        _ => return None,
    })
}

fn some(it: Ref) -> Option<Ref> {
    (!it.is_null()).then_some(it)
}

/// # Safety
/// `library` must come from `dlopen`.
unsafe fn find(library: *mut c_void, name: &CStr) -> Option<*mut c_void> {
    let found = unsafe { libc::dlsym(library, name.as_ptr()) };
    (!found.is_null()).then_some(found)
}

fn string(text: &CStr) -> Ref {
    // SAFETY: a NUL-terminated text.
    unsafe { CFStringCreateWithCString(null(), text.as_ptr(), UTF8) }
}

/// # Safety
/// `string` must be a CFString or null.
unsafe fn text(string: Ref) -> String {
    let mut buffer = [0u8; 128];
    if string.is_null() || unsafe { CFStringGetCString(string, buffer.as_mut_ptr().cast(), buffer.len() as isize, UTF8) } == 0 {
        return String::new();
    }
    CStr::from_bytes_until_nul(&buffer).map(|text| text.to_string_lossy().into_owned()).unwrap_or_default()
}
