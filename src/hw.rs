use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, Default)]
pub struct BatteryState {
    pub present: bool,
    pub capacity: Option<u8>,
    pub status: Option<String>,
    pub power_watts: Option<f32>,
    pub health_pct: Option<f32>,
    pub cycle_count: Option<u32>,
    pub conservation_path: Option<PathBuf>,
    pub conservation_on: Option<bool>,
    pub threshold_path: Option<PathBuf>,
    pub threshold_pct: Option<u8>,
    pub charge_types_path: Option<PathBuf>,
    pub charge_type_active: Option<String>,
    pub charge_type_choices: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct BoostState {
    pub path: Option<PathBuf>,
    pub inverted: bool, // true for intel_pstate/no_turbo
    pub enabled: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct HwSnapshot {
    pub model: String,
    #[allow(dead_code)]
    pub vendor: String,
    pub cpu_temp_c: Option<f32>,
    pub battery: BatteryState,
    pub profile_path: Option<PathBuf>,
    pub profile_active: Option<String>,
    pub profile_choices: Vec<String>,
    pub boost: BoostState,
    pub epp_paths: Vec<PathBuf>,
    pub epp_active: Option<String>,
    pub epp_choices: Vec<String>,
    pub kbd_path: Option<PathBuf>,
    pub kbd_level: Option<u8>,
    pub kbd_max: u8,
    pub fn_lock_path: Option<PathBuf>,
    pub fn_lock_on: Option<bool>,
    pub usb_charge_path: Option<PathBuf>,
    pub usb_charge_on: Option<bool>,
    pub camera_path: Option<PathBuf>,
    pub camera_on: Option<bool>,
    pub tablet_switch: Option<String>,
    pub has_fwupdmgr: bool,
}

pub fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn read_u64(path: &Path) -> Option<u64> {
    read_trimmed(path)?.parse::<u64>().ok()
}

fn find_first_matching<F>(dir: &str, mut predicate: F) -> Option<PathBuf>
where
    F: FnMut(&Path) -> Option<PathBuf>,
{
    let entries = fs::read_dir(dir).ok()?;
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for p in paths {
        if let Some(found) = predicate(&p) {
            if found.exists() {
                return Some(found);
            }
        }
    }
    None
}

fn find_driver_attr(drivers: &[&str], attr: &str) -> Option<PathBuf> {
    for drv in drivers {
        let base = format!("/sys/bus/platform/drivers/{drv}");
        if let Some(p) = find_first_matching(&base, |d| {
            let candidate = d.join(attr);
            candidate.is_file().then_some(candidate)
        }) {
            return Some(p);
        }
    }
    // Fallback for VPC* platform devices (IdeaPad/Yoga/Legion)
    find_first_matching("/sys/devices/platform", |d| {
        let name = d.file_name()?.to_string_lossy();
        if !name.starts_with("VPC") {
            return None;
        }
        let direct = d.join(attr);
        if direct.is_file() {
            return Some(direct);
        }
        if let Ok(subs) = fs::read_dir(d) {
            for s in subs.filter_map(|e| e.ok().map(|e| e.path())) {
                let c = s.join(attr);
                if c.is_file() {
                    return Some(c);
                }
            }
        }
        None
    })
}

fn find_led_brightness(suffix: &str) -> Option<(PathBuf, Option<u8>)> {
    let dir = find_first_matching("/sys/class/leds", |d| {
        let name = d.file_name()?.to_string_lossy();
        if name.contains(suffix) && d.join("brightness").is_file() {
            Some(d.to_path_buf())
        } else {
            None
        }
    })?;
    let brightness = dir.join("brightness");
    let max_b = read_u64(&dir.join("max_brightness")).map(|v| v.min(255) as u8);
    Some((brightness, max_b))
}

fn find_cpu_temp_c() -> Option<f32> {
    let preferred = ["k10temp", "zenpower", "coretemp", "cpu_thermal", "acpitz"];
    let mut best: Option<(usize, f32)> = None;
    let entries = fs::read_dir("/sys/class/hwmon").ok()?;
    for entry in entries.filter_map(|e| e.ok().map(|e| e.path())) {
        let Some(name) = read_trimmed(&entry.join("name")) else {
            continue;
        };
        let rank = preferred.iter().position(|p| name == *p);
        let Some(rank) = rank else {
            continue;
        };
        if let Some(milli) = read_u64(&entry.join("temp1_input")) {
            let c = milli as f32 / 1000.0;
            if (0.0..130.0).contains(&c) && best.map_or(true, |(r, _)| rank < r) {
                best = Some((rank, c));
            }
        }
    }
    best.map(|(_, c)| c)
}

fn parse_bracketed_choices(raw: &str) -> (Option<String>, Vec<String>) {
    let mut active = None;
    let mut choices = Vec::new();
    for tok in raw.split_whitespace() {
        if let Some(inner) = tok.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            active = Some(inner.to_string());
            choices.push(inner.to_string());
        } else {
            choices.push(tok.to_string());
        }
    }
    (active, choices)
}

fn read_battery() -> BatteryState {
    let mut bs = BatteryState::default();
    let bat_dir = find_first_matching("/sys/class/power_supply", |d| {
        let name = d.file_name()?.to_string_lossy();
        (name.starts_with("BAT") && d.join("capacity").is_file()).then_some(d.to_path_buf())
    });

    if let Some(dir) = bat_dir {
        bs.present = true;
        bs.capacity = read_u64(&dir.join("capacity")).map(|v| v.min(100) as u8);
        bs.status = read_trimmed(&dir.join("status"));
        bs.cycle_count = read_u64(&dir.join("cycle_count")).map(|v| v as u32);

        if let Some(uw) = read_u64(&dir.join("power_now")) {
            bs.power_watts = Some(uw as f32 / 1_000_000.0);
        } else if let (Some(ua), Some(uv)) = (
            read_u64(&dir.join("current_now")),
            read_u64(&dir.join("voltage_now")),
        ) {
            bs.power_watts = Some((ua as f64 * uv as f64 / 1e12) as f32);
        }

        if let (Some(full), Some(design)) = (
            read_u64(&dir.join("energy_full")),
            read_u64(&dir.join("energy_full_design")),
        ) {
            if design > 0 {
                bs.health_pct = Some((full as f32 / design as f32 * 100.0).clamp(0.0, 150.0));
            }
        } else if let (Some(full), Some(design)) = (
            read_u64(&dir.join("charge_full")),
            read_u64(&dir.join("charge_full_design")),
        ) {
            if design > 0 {
                bs.health_pct = Some((full as f32 / design as f32 * 100.0).clamp(0.0, 150.0));
            }
        }

        let thresh = dir.join("charge_control_end_threshold");
        if thresh.is_file() {
            bs.threshold_pct = read_u64(&thresh).map(|v| v.clamp(20, 100) as u8);
            bs.threshold_path = Some(thresh);
        }

        let ctypes = dir.join("charge_types");
        if ctypes.is_file() {
            if let Some(raw) = read_trimmed(&ctypes) {
                let (active, choices) = parse_bracketed_choices(&raw);
                bs.charge_type_active = active;
                bs.charge_type_choices = choices;
            }
            bs.charge_types_path = Some(ctypes);
        }
    }

    if let Some(cons) = find_driver_attr(&["ideapad_acpi", "ideapad_laptop"], "conservation_mode") {
        bs.conservation_on = read_trimmed(&cons).map(|v| v == "1");
        bs.conservation_path = Some(cons);
    }

    bs
}

fn find_epp_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/devices/system/cpu") else {
        return out;
    };
    for e in entries.filter_map(|e| e.ok().map(|e| e.path())) {
        let Some(name) = e.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("cpu") || !name[3..].bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let p = e.join("cpufreq/energy_performance_preference");
        if p.is_file() {
            out.push(p);
        }
    }
    out.sort();
    out
}

fn find_tablet_switch() -> Option<String> {
    let entries = fs::read_dir("/sys/class/input").ok()?;
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for p in paths {
        let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !fname.starts_with("input") {
            continue;
        }
        if let Some(name) = read_trimmed(&p.join("name")) {
            let low = name.to_lowercase();
            if low.contains("tablet mode") || low.contains("tabletmode") {
                return Some(name);
            }
        }
    }
    None
}

fn command_exists(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| {
        let candidate = dir.join(bin);
        candidate.is_file()
    })
}

pub fn collect_snapshot() -> HwSnapshot {
    let vendor = read_trimmed(Path::new("/sys/class/dmi/id/sys_vendor")).unwrap_or_default();
    let model = read_trimmed(Path::new("/sys/class/dmi/id/product_version"))
        .or_else(|| read_trimmed(Path::new("/sys/class/dmi/id/product_name")))
        .unwrap_or_else(|| "Linux Laptop".to_string());

    let profile_path = PathBuf::from("/sys/firmware/acpi/platform_profile");
    let (profile_path, profile_active, profile_choices) = if profile_path.is_file() {
        let active = read_trimmed(&profile_path);
        let choices = read_trimmed(Path::new("/sys/firmware/acpi/platform_profile_choices"))
            .map(|s| s.split_whitespace().map(|x| x.to_string()).collect())
            .unwrap_or_default();
        (Some(profile_path), active, choices)
    } else {
        (None, None, Vec::new())
    };

    let boost = {
        let amd = PathBuf::from("/sys/devices/system/cpu/cpufreq/boost");
        let intel = PathBuf::from("/sys/devices/system/cpu/intel_pstate/no_turbo");
        if amd.is_file() {
            BoostState {
                enabled: read_trimmed(&amd).map(|v| v == "1"),
                path: Some(amd),
                inverted: false,
            }
        } else if intel.is_file() {
            BoostState {
                enabled: read_trimmed(&intel).map(|v| v == "0"),
                path: Some(intel),
                inverted: true,
            }
        } else {
            BoostState::default()
        }
    };

    let epp_paths = find_epp_paths();
    let epp_active = epp_paths.first().and_then(|p| read_trimmed(p));
    let epp_choices = read_trimmed(Path::new(
        "/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_available_preferences",
    ))
    .map(|s| s.split_whitespace().map(|x| x.to_string()).collect())
    .unwrap_or_default();

    let (kbd_path, kbd_level, kbd_max) = match find_led_brightness("kbd_backlight") {
        Some((p, max)) => {
            let lvl = read_u64(&p).map(|v| v.min(255) as u8);
            (Some(p), lvl, max.unwrap_or(2))
        }
        None => (None, None, 2),
    };

    let fn_lock_path = find_driver_attr(&["ideapad_acpi", "ideapad_laptop"], "fn_lock")
        .or_else(|| find_led_brightness("fnlock").map(|(p, _)| p));
    let fn_lock_on = fn_lock_path
        .as_deref()
        .and_then(read_trimmed)
        .map(|v| v == "1");

    let usb_charge_path = find_driver_attr(&["ideapad_acpi", "ideapad_laptop"], "usb_charging");
    let usb_charge_on = usb_charge_path
        .as_deref()
        .and_then(read_trimmed)
        .map(|v| v == "1");

    let camera_path = find_driver_attr(&["ideapad_acpi", "ideapad_laptop"], "camera_power");
    let camera_on = camera_path
        .as_deref()
        .and_then(read_trimmed)
        .map(|v| v == "1");

    HwSnapshot {
        model,
        vendor,
        cpu_temp_c: find_cpu_temp_c(),
        battery: read_battery(),
        profile_path,
        profile_active,
        profile_choices,
        boost,
        epp_paths,
        epp_active,
        epp_choices,
        kbd_path,
        kbd_level,
        kbd_max,
        fn_lock_path,
        fn_lock_on,
        usb_charge_path,
        usb_charge_on,
        camera_path,
        camera_on,
        tablet_switch: find_tablet_switch(),
        has_fwupdmgr: command_exists("fwupdmgr"),
    }
}

pub fn write_sysfs(path: &Path, value: &str) -> Result<(), String> {
    let payload = format!("{}\n", value.trim());
    if fs::write(path, &payload).is_ok() {
        return Ok(());
    }

    let priv_bin = if command_exists("pkexec") {
        "pkexec"
    } else if command_exists("sudo") {
        "sudo"
    } else {
        return Err(format!("Permission denied writing {}", path.display()));
    };

    let mut child = Command::new(priv_bin)
        .arg("tee")
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to run {priv_bin}: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload.as_bytes());
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("Failed waiting for {priv_bin}: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if msg.is_empty() {
            Err("Authentication canceled or denied.".to_string())
        } else {
            Err(msg)
        }
    }
}

pub fn write_sysfs_batch(paths: &[PathBuf], value: &str) -> Result<(), String> {
    let val = value.trim();
    let payload = format!("{val}\n");
    let mut remaining = Vec::new();
    for p in paths {
        if fs::write(p, &payload).is_err() {
            remaining.push(p);
        }
    }
    if remaining.is_empty() {
        return Ok(());
    }

    let priv_bin = if command_exists("pkexec") {
        "pkexec"
    } else if command_exists("sudo") {
        "sudo"
    } else {
        return Err("Permission denied writing CPU EPP sysfs files".to_string());
    };

    let quoted: Vec<String> = remaining
        .iter()
        .map(|p| format!("'{}'", p.display().to_string().replace('\'', "'\\''")))
        .collect();
    let script = format!("printf '%s\\n' '{}' | tee {} >/dev/null", val, quoted.join(" "));
    let output = Command::new(priv_bin)
        .args(["sh", "-c", &script])
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Failed to run {priv_bin}: {e}"))?;

    if output.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if msg.is_empty() {
            Err("Authentication canceled or denied.".to_string())
        } else {
            Err(msg)
        }
    }
}

pub fn check_firmware_updates() -> String {
    match Command::new("fwupdmgr").arg("get-updates").output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            if !stdout.is_empty() {
                stdout
            } else if !stderr.is_empty() {
                stderr
            } else {
                "No firmware update output returned.".to_string()
            }
        }
        Err(e) => format!("Failed to run fwupdmgr: {e}"),
    }
}
