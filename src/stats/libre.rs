//! Processor temperatures from LibreHardwareMonitor, if it is running with its web server on. Windows has none itself:
//! reading them takes a driver, which that program brings. Its older WMI interface is gone since version 0.9.5.

use std::{
    fs,
    io::{Read, Write},
    mem::size_of,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::PathBuf,
    time::Duration,
};

use serde_json::Value;
use windows_sys::Win32::{
    Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
};

use super::from_wide;

const PROGRAM: &str = "librehardwaremonitor";
const PORT: u16 = 8085; // unless its settings say otherwise
const WAIT: Duration = Duration::from_millis(400);
const MAX_ANSWER: u64 = 8 << 20;

/// Degrees Celsius for each processor, in order. Empty without the program or its web server.
pub fn cpu_temps() -> Vec<Option<f64>> {
    // Nothing is asked unless the program runs: the port could be anyone's.
    let Some(exe) = running() else { return vec![] };
    let settings = exe.and_then(|exe| fs::read_to_string(exe.with_extension("config")).ok()).unwrap_or_default();
    let port = setting(&settings, "listenerPort").and_then(|port| port.parse().ok()).unwrap_or(PORT);
    // It listens on one address if told to, and on all of them if that one is gone.
    let chosen = setting(&settings, "listenerIp").and_then(|ip| ip.parse::<Ipv4Addr>().ok()).filter(|ip| !ip.is_unspecified());
    let answer = chosen.into_iter().chain([Ipv4Addr::LOCALHOST]).find_map(|ip| ask(ip, port));
    answer.map(|sensors| temps(&sensors)).unwrap_or_default()
}

/// Whether the program runs, and where it is if Windows tells.
fn running() -> Option<Option<PathBuf>> {
    // SAFETY: a plain C struct for which all zeroes is valid, with its size set as the API requires. Names end in a
    // zero, the path's length is the buffer's and becomes the path's, and both handles are closed once.
    unsafe {
        let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if list == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(list, &mut entry) != 0;
        let mut id = None;
        while more && id.is_none() {
            // Later versions may add to the name.
            if from_wide(entry.szExeFile.as_ptr()).to_ascii_lowercase().starts_with(PROGRAM) {
                id = Some(entry.th32ProcessID);
            }
            more = Process32NextW(list, &mut entry) != 0;
        }
        CloseHandle(list);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id?);
        if process.is_null() {
            return Some(None);
        }
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let told = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) != 0;
        CloseHandle(process);
        Some(told.then(|| PathBuf::from(String::from_utf16_lossy(&path[..len as usize]))))
    }
}

/// From lines such as `<add key="listenerPort" value="8085" />`.
fn setting<'a>(settings: &'a str, key: &str) -> Option<&'a str> {
    let (_, rest) = settings.split_once(&format!("key=\"{key}\""))?;
    rest.split('>').next()?.split_once("value=\"")?.1.split('"').next()
}

fn ask(ip: Ipv4Addr, port: u16) -> Option<Value> {
    let mut server = TcpStream::connect_timeout(&SocketAddr::from((ip, port)), WAIT).ok()?;
    server.set_read_timeout(Some(WAIT)).ok()?;
    server.set_write_timeout(Some(WAIT)).ok()?;
    // HTTP 1.0, so the answer comes in one piece and ends with the connection.
    write!(server, "GET /data.json HTTP/1.0\r\nHost: {ip}:{port}\r\n\r\n").ok()?;
    let mut answer = vec![];
    server.take(MAX_ANSWER).read_to_end(&mut answer).ok()?;
    let body = answer.windows(4).position(|end| end == b"\r\n\r\n")? + 4;
    // Without the right to see it (a password is set), the body is not JSON.
    serde_json::from_slice(&answer[body..]).ok()
}

/// Sensors are at any depth, with ids such as `/amdcpu/0/temperature/2`.
fn temps(sensors: &Value) -> Vec<Option<f64>> {
    fn collect<'a>(node: &'a Value, found: &mut Vec<(usize, &'a str, f64)>) {
        let sensor = || {
            let mut id = node["SensorId"].as_str()?.trim_start_matches('/').split('/');
            let (maker, number, kind) = (id.next()?, id.next()?, id.next()?);
            let ours = maker.ends_with("cpu") && kind == "temperature";
            Some((number.parse().ok().filter(|_| ours)?, node["Text"].as_str()?, celsius(node["Value"].as_str()?)?))
        };
        found.extend(sensor());
        node["Children"].as_array().into_iter().flatten().for_each(|child| collect(child, found));
    }
    let mut found = vec![];
    collect(sensors, &mut found);
    let mut numbers: Vec<usize> = found.iter().map(|(number, ..)| *number).collect();
    numbers.sort_unstable();
    numbers.dedup();
    let temp = |number: usize| {
        let own = || found.iter().filter(move |(n, ..)| *n == number);
        // The whole processor's, best first. Tctl, for the fans, is above the real one on some AMD models.
        let whole = ["CPU Package", "Core (Tdie)", "Core (Tctl/Tdie)", "CPU Cores", "Core Max", "Core (Tctl)"];
        let whole = whole.iter().find_map(|name| own().find(|(_, text, _)| text == name).map(|(.., temp)| *temp));
        // How far a core is from its limit is listed as a temperature too.
        whole.or_else(|| own().filter(|(_, text, _)| !text.contains("Distance")).map(|(.., temp)| *temp).reduce(f64::max))
    };
    numbers.into_iter().map(temp).collect()
}

/// `45.5 °C`, `45,5 °C` or `113.9 °F`, as the program's user has it. Without its driver it may say 0.
fn celsius(text: &str) -> Option<f64> {
    let (number, unit) = text.trim().split_once(char::is_whitespace)?;
    let number: f64 = number.replace(',', ".").parse().ok()?;
    let degrees = match unit.trim() {
        "°C" => number,
        "°F" => (number - 32.0) / 1.8,
        _ => return None,
    };
    (degrees > 0.0 && degrees < 150.0).then_some(degrees)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sensor(id: &str, name: &str, value: &str) -> Value {
        json!({ "Text": name, "SensorId": id, "Value": value, "Children": [] })
    }

    #[test]
    fn each_processor_has_its_best_sensor() {
        let sensors = json!({ "Text": "Sensor", "Children": [{ "Text": "PC", "Children": [
            { "Text": "Xeon", "Children": [{ "Text": "Temperatures", "Children": [
                sensor("/intelcpu/1/temperature/0", "CPU Core #1", "70.0 °C"),
                sensor("/intelcpu/1/temperature/9", "CPU Package", "61.0 °C"),
            ]}]},
            sensor("/intelcpu/0/temperature/0", "CPU Core #1", "44.0 °C"),
            sensor("/intelcpu/0/temperature/1", "CPU Core #2", "48.0 °C"),
            sensor("/intelcpu/0/temperature/2", "CPU Core #2 Distance to TjMax", "52.0 °C"),
            sensor("/intelcpu/0/load/0", "CPU Total", "99.0 %"),
            sensor("/gpu-nvidia/0/temperature/0", "GPU Core", "80.0 °C"),
        ]}]});
        assert_eq!(temps(&sensors), [Some(48.0), Some(61.0)]);
        let amd = json!({ "Children": [
            sensor("/amdcpu/0/temperature/0", "Core (Tctl)", "77.0 °C"),
            sensor("/amdcpu/0/temperature/1", "Core (Tdie)", "50.0 °C"),
        ]});
        assert_eq!(temps(&amd), [Some(50.0)]);
        assert!(temps(&json!({ "Children": [] })).is_empty());
    }

    #[test]
    fn temperatures_are_read_as_the_user_has_them() {
        assert_eq!(celsius("45.5 °C"), Some(45.5));
        assert_eq!(celsius("45,5 °C"), Some(45.5));
        assert_eq!(celsius("122.0 °F"), Some(50.0));
        assert_eq!([celsius("0.0 °C"), celsius("-"), celsius(""), celsius("12 V")], [None; 4]);
    }

    #[test]
    fn settings_are_found_by_key() {
        let settings = r#"<appSettings><add key="listenerIp" value="?" /><add key="listenerPort" value="9000" /></appSettings>"#;
        assert_eq!(setting(settings, "listenerPort"), Some("9000"));
        assert_eq!(setting(settings, "listenerIp"), Some("?"));
        assert_eq!(setting("", "listenerPort"), None);
    }
}
