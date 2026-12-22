//! Lightweight system status readers (clock, battery, Wi-Fi/network) with zero subprocesses.
//!
//! Reads directly from libc local time, `/sys/class/power_supply`, `/proc/net/wireless`, and
//! `/sys/class/net`.
use crate::i18n::Lang;
use std::fs;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WifiState {
    Connected(u8),
    Ethernet,
    Disconnected,
}

impl WifiState {
    /// Returns 0..=3 active signal bars for drawing compact status icons.
    pub fn bars(self) -> u8 {
        match self {
            WifiState::Disconnected => 0,
            WifiState::Ethernet => 3,
            WifiState::Connected(pct) => {
                if pct <= 33 {
                    1
                } else if pct <= 66 {
                    2
                } else {
                    3
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatteryInfo {
    pub percent: u8,
    pub charging: bool,
    pub full: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SysStatus {
    pub time_str: String,
    pub date_str: String,
    pub battery: Option<BatteryInfo>,
    pub wifi: WifiState,
}

impl Default for SysStatus {
    fn default() -> Self {
        SysStatus {
            time_str: "--:--".to_string(),
            date_str: "--/--".to_string(),
            battery: None,
            wifi: WifiState::Disconnected,
        }
    }
}

impl SysStatus {
    pub fn sample(lang: Lang) -> Self {
        let (time_str, date_str) = read_local_clock(lang);
        let battery = read_battery_from(Path::new("/sys/class/power_supply"));
        let wireless_text = fs::read_to_string("/proc/net/wireless").ok();
        let wifi = read_wifi_from(wireless_text.as_deref(), Path::new("/sys/class/net"));
        SysStatus {
            time_str,
            date_str,
            battery,
            wifi,
        }
    }
}

#[repr(C)]
struct Tm {
    tm_sec: i32,
    tm_min: i32,
    tm_hour: i32,
    tm_mday: i32,
    tm_mon: i32,
    tm_year: i32,
    tm_wday: i32,
    tm_yday: i32,
    tm_isdst: i32,
    tm_gmtoff: isize,
    tm_zone: *const std::ffi::c_char,
}

extern "C" {
    fn time(tloc: *mut isize) -> isize;
    fn localtime_r(timep: *const isize, result: *mut Tm) -> *mut Tm;
}

pub fn format_clock(hour: i32, min: i32, day: i32, month: i32, lang: Lang) -> (String, String) {
    let h = hour.clamp(0, 23);
    let m = min.clamp(0, 59);
    let d = day.clamp(1, 31);
    let mo = month.clamp(1, 12);
    let time_str = format!("{h:02}:{m:02}");
    let date_str = match lang {
        Lang::Es => format!("{d:02}/{mo:02}"),
        Lang::En => format!("{mo:02}/{d:02}"),
    };
    (time_str, date_str)
}

fn read_local_clock(lang: Lang) -> (String, String) {
    // SAFETY: `time` and `localtime_r` are standard POSIX libc functions; `tm` is zeroed
    // and we verify the returned pointer is non-null before reading its fields.
    unsafe {
        let now = time(std::ptr::null_mut());
        let mut tm = std::mem::zeroed::<Tm>();
        if localtime_r(&now, &mut tm).is_null() {
            return ("--:--".to_string(), "--/--".to_string());
        }
        format_clock(tm.tm_hour, tm.tm_min, tm.tm_mday, tm.tm_mon + 1, lang)
    }
}

fn read_trimmed(path: &Path) -> Option<String> {
    let s = fs::read_to_string(path).ok()?;
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

fn read_u64(path: &Path) -> Option<u64> {
    read_trimmed(path)?.parse::<u64>().ok()
}

pub fn read_battery_from(power_supply_dir: &Path) -> Option<BatteryInfo> {
    let Ok(rd) = fs::read_dir(power_supply_dir) else {
        return None;
    };
    let mut sum_pct: u64 = 0;
    let mut count: u64 = 0;
    let mut any_charging = false;
    let mut all_full = true;

    for entry in rd.flatten() {
        let p = entry.path();
        if read_trimmed(&p.join("type")).as_deref() != Some("Battery") {
            continue;
        }
        // Ignore peripheral/device batteries (mice, keyboards, headsets, etc.).
        if read_trimmed(&p.join("scope"))
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("Device"))
        {
            continue;
        }
        if read_trimmed(&p.join("present")).as_deref() == Some("0") {
            continue;
        }

        let pct = read_u64(&p.join("capacity"))
            .map(|c| c.min(100))
            .or_else(|| {
                let now = read_u64(&p.join("energy_now")).or_else(|| read_u64(&p.join("charge_now")))?;
                let full = read_u64(&p.join("energy_full")).or_else(|| read_u64(&p.join("charge_full")))?;
                (full > 0).then(|| ((now.saturating_mul(100)) / full).min(100))
            });
        let Some(pct) = pct else {
            continue;
        };

        let status = read_trimmed(&p.join("status")).unwrap_or_default();
        if status.eq_ignore_ascii_case("Charging") {
            any_charging = true;
            all_full = false;
        } else if !status.eq_ignore_ascii_case("Full") {
            all_full = false;
        }

        sum_pct += pct;
        count += 1;
    }

    if count == 0 {
        return None;
    }
    Some(BatteryInfo {
        percent: ((sum_pct + count / 2) / count).min(100) as u8,
        charging: any_charging,
        full: all_full,
    })
}

pub fn parse_proc_net_wireless(text: &str) -> Vec<(String, u8)> {
    let mut out = Vec::new();
    for line in text.lines().skip(2) {
        let Some((raw_iface, rest)) = line.split_once(':') else {
            continue;
        };
        let iface = raw_iface.trim();
        if iface.is_empty() {
            continue;
        }
        let mut cols = rest.split_whitespace();
        let _status = cols.next();
        let link = cols
            .next()
            .and_then(|s| s.trim_end_matches('.').parse::<f32>().ok());
        let level = cols
            .next()
            .and_then(|s| s.trim_end_matches('.').parse::<f32>().ok());
        let pct = match (link, level) {
            (Some(l), _) if l > 0.0 => ((l * 100.0) / 70.0).round().clamp(0.0, 100.0) as u8,
            (_, Some(dbm)) if dbm < 0.0 => (((dbm + 95.0) / 55.0) * 100.0).round().clamp(0.0, 100.0) as u8,
            _ => continue,
        };
        out.push((iface.to_string(), pct));
    }
    out
}

fn is_virtual_iface(name: &str) -> bool {
    name == "lo"
        || name.starts_with("docker")
        || name.starts_with("virbr")
        || name.starts_with("veth")
        || name.starts_with("br-")
        || name.starts_with("tun")
        || name.starts_with("tap")
        || name.starts_with("wg")
        || name.starts_with("tailscale")
}

pub fn read_wifi_from(proc_wireless_text: Option<&str>, net_dir: &Path) -> WifiState {
    if let Some(text) = proc_wireless_text {
        for (iface, pct) in parse_proc_net_wireless(text) {
            let oper = read_trimmed(&net_dir.join(&iface).join("operstate"));
            if oper.is_none() || oper.as_deref() == Some("up") {
                return WifiState::Connected(pct);
            }
        }
    }

    let Ok(rd) = fs::read_dir(net_dir) else {
        return WifiState::Disconnected;
    };
    let mut has_ethernet = false;
    for entry in rd.flatten() {
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if is_virtual_iface(name) {
            continue;
        }
        let p = entry.path();
        let is_up = read_trimmed(&p.join("operstate")).as_deref() == Some("up");
        if !is_up {
            continue;
        }
        if p.join("wireless").is_dir() || p.join("phy80211").is_dir() {
            return WifiState::Connected(75);
        }
        has_ethernet = true;
    }

    if has_ethernet {
        WifiState::Ethernet
    } else {
        WifiState::Disconnected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir()
            .join("glassdock-tests")
            .join(format!("sysinfo-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn clock_formats_for_english_and_spanish() {
        assert_eq!(
            format_clock(9, 5, 20, 12, Lang::Es),
            ("09:05".to_string(), "20/12".to_string())
        );
        assert_eq!(
            format_clock(23, 59, 4, 7, Lang::En),
            ("23:59".to_string(), "07/04".to_string())
        );
        assert_eq!(
            format_clock(99, -3, 0, 42, Lang::Es),
            ("23:00".to_string(), "01/12".to_string())
        );
    }

    #[test]
    fn battery_reader_skips_device_batteries_and_averages_system_ones() {
        let d = tmp_dir("bat");
        assert!(read_battery_from(&d).is_none());
        assert!(read_battery_from(&d.join("missing")).is_none());

        // Peripheral mouse battery (should be ignored)
        let mouse = d.join("hidpp_battery_0");
        fs::create_dir_all(&mouse).unwrap();
        fs::write(mouse.join("type"), "Battery\n").unwrap();
        fs::write(mouse.join("scope"), "Device\n").unwrap();
        fs::write(mouse.join("capacity"), "20\n").unwrap();
        fs::write(mouse.join("status"), "Discharging\n").unwrap();
        assert!(read_battery_from(&d).is_none());

        // System battery via energy_now / energy_full
        let bat0 = d.join("BAT0");
        fs::create_dir_all(&bat0).unwrap();
        fs::write(bat0.join("type"), "Battery\n").unwrap();
        fs::write(bat0.join("present"), "1\n").unwrap();
        fs::write(bat0.join("energy_now"), "4000\n").unwrap();
        fs::write(bat0.join("energy_full"), "5000\n").unwrap();
        fs::write(bat0.join("status"), "Charging\n").unwrap();
        assert_eq!(
            read_battery_from(&d),
            Some(BatteryInfo {
                percent: 80,
                charging: true,
                full: false
            })
        );

        // Absent battery ignored
        let bat1 = d.join("BAT1");
        fs::create_dir_all(&bat1).unwrap();
        fs::write(bat1.join("type"), "Battery\n").unwrap();
        fs::write(bat1.join("present"), "0\n").unwrap();
        fs::write(bat1.join("capacity"), "10\n").unwrap();
        assert_eq!(read_battery_from(&d).unwrap().percent, 80);

        // Second present system battery averaged
        let bat2 = d.join("BAT2");
        fs::create_dir_all(&bat2).unwrap();
        fs::write(bat2.join("type"), "Battery\n").unwrap();
        fs::write(bat2.join("capacity"), "100\n").unwrap();
        fs::write(bat2.join("status"), "Full\n").unwrap();
        assert_eq!(
            read_battery_from(&d),
            Some(BatteryInfo {
                percent: 90,
                charging: true,
                full: false
            })
        );
    }

    #[test]
    fn wireless_parser_and_wifi_reader_handle_all_states() {
        let sample = "\
Inter-| sta-|   Quality        |   Discarded packets               | Missed | WE
 face | tus | link level noise |  nwid  crypt   frag  retry   misc | beacon | 22
  wlo1: 0000   37.  -73.  -256        0      0      0      0   4910        0
";
        let parsed = parse_proc_net_wireless(sample);
        assert_eq!(parsed, vec![("wlo1".to_string(), 53)]);

        let d = tmp_dir("net");
        let wlo1 = d.join("wlo1");
        fs::create_dir_all(wlo1.join("wireless")).unwrap();
        fs::write(wlo1.join("operstate"), "up\n").unwrap();
        assert_eq!(read_wifi_from(Some(sample), &d), WifiState::Connected(53));
        assert_eq!(WifiState::Connected(53).bars(), 2);
        assert_eq!(WifiState::Connected(20).bars(), 1);
        assert_eq!(WifiState::Connected(90).bars(), 3);

        // Wi-Fi down, ethernet up
        fs::write(wlo1.join("operstate"), "down\n").unwrap();
        let eth = d.join("enp3s0");
        fs::create_dir_all(&eth).unwrap();
        fs::write(eth.join("operstate"), "up\n").unwrap();
        assert_eq!(read_wifi_from(Some(sample), &d), WifiState::Ethernet);

        // Virtual interface alone should count as disconnected
        fs::write(eth.join("operstate"), "down\n").unwrap();
        let docker = d.join("docker0");
        fs::create_dir_all(&docker).unwrap();
        fs::write(docker.join("operstate"), "up\n").unwrap();
        assert_eq!(read_wifi_from(None, &d), WifiState::Disconnected);
        assert_eq!(WifiState::Disconnected.bars(), 0);
    }
}
