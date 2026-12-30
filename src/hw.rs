use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

extern "C" {
    fn ioctl(fd: std::ffi::c_int, request: std::ffi::c_ulong, ...) -> std::ffi::c_int;
}

const SW_TABLET_MODE: usize = 0x01;
const EVIOCGSW_8: std::ffi::c_ulong = (2 << 30) | (8 << 16) | ((b'E' as std::ffi::c_ulong) << 8) | 0x1b;

#[derive(Clone, Debug)]
pub enum TabletState {
    Laptop,
    Tablet,
    PermissionDenied,
}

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
    pub scaling_governor: Option<String>,
    pub kbd_path: Option<PathBuf>,
    pub kbd_level: Option<u8>,
    pub kbd_max: u8,
    pub fn_lock_path: Option<PathBuf>,
    pub fn_lock_on: Option<bool>,
    pub usb_charge_path: Option<PathBuf>,
    pub usb_charge_on: Option<bool>,
    pub camera_path: Option<PathBuf>,
    pub camera_on: Option<bool>,
    pub touchpad_inhibit_paths: Vec<PathBuf>,
    pub touchpad_disabled: Option<bool>,
    pub flip_boot_path: Option<PathBuf>,
    pub flip_boot_on: Option<bool>,
    pub flip_boot_readable: bool,
    pub charge_in_battery_path: Option<PathBuf>,
    pub charge_in_battery_on: Option<bool>,
    pub charge_in_battery_readable: bool,
    pub foolproof_fn_path: Option<PathBuf>,
    pub foolproof_fn_on: Option<bool>,
    pub foolproof_fn_readable: bool,
    pub tablet_switch: Option<String>,
    pub tablet_state: Option<TabletState>,
    pub has_fwupdmgr: bool,
    pub rules_installed: bool,
    pub admin_group: String,
    pub is_nixos: bool,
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

fn cpu_index(path: &Path) -> u32 {
    path.ancestors()
        .find_map(|p| {
            let name = p.file_name()?.to_str()?;
            name.strip_prefix("cpu")?.parse::<u32>().ok()
        })
        .unwrap_or(u32::MAX)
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
        if !name.starts_with("cpu") || name.len() == 3 || !name[3..].bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let p = e.join("cpufreq/energy_performance_preference");
        if p.is_file() {
            out.push(p);
        }
    }
    out.sort_by_key(|p| cpu_index(p));
    out
}

fn find_touchpad_inhibit_paths() -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir("/sys/class/input") else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();

    // First locate built-in touchpad input device(s) and group sibling nodes sharing the same parent HID device.
    let mut parents = Vec::new();
    let mut direct = Vec::new();
    for p in &paths {
        let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !fname.starts_with("input") {
            continue;
        }
        let Some(name) = read_trimmed(&p.join("name")) else {
            continue;
        };
        if !name.to_lowercase().contains("touchpad") {
            continue;
        }
        let inhibit = p.join("inhibited");
        if inhibit.is_file() {
            direct.push(inhibit);
            if let Ok(canon) = fs::canonicalize(p) {
                if let Some(parent) = canon.parent() {
                    let is_virtual = parent.to_string_lossy().contains("/virtual/");
                    if !is_virtual && !parents.contains(&parent.to_path_buf()) {
                        parents.push(parent.to_path_buf());
                    }
                }
            }
        }
    }

    if parents.is_empty() {
        return direct;
    }

    let mut out = Vec::new();
    for p in &paths {
        let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !fname.starts_with("input") {
            continue;
        }
        let inhibit = p.join("inhibited");
        if !inhibit.is_file() {
            continue;
        }
        if let Ok(canon) = fs::canonicalize(p) {
            if let Some(parent) = canon.parent() {
                if parents.iter().any(|par| par == parent) {
                    out.push(inhibit);
                }
            }
        }
    }
    if out.is_empty() {
        direct
    } else {
        out
    }
}

fn find_tablet_switch() -> (Option<String>, Option<TabletState>) {
    let Ok(entries) = fs::read_dir("/sys/class/input") else {
        return (None, None);
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for p in paths {
        let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !fname.starts_with("input") {
            continue;
        }
        let Some(name) = read_trimmed(&p.join("name")) else {
            continue;
        };
        let low = name.to_lowercase();
        if !low.contains("tablet mode") && !low.contains("tabletmode") {
            continue;
        }
        // Find associated event* node and query SW_TABLET_MODE via EVIOCGSW
        let mut state = None;
        if let Ok(subs) = fs::read_dir(&p) {
            for s in subs.filter_map(|e| e.ok().map(|e| e.path())) {
                let Some(ev_name) = s.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !ev_name.starts_with("event") {
                    continue;
                }
                let dev_path = format!("/dev/input/{ev_name}");
                match File::open(&dev_path) {
                    Ok(file) => {
                        let mut buf = [0u8; 8];
                        let rc = unsafe { ioctl(file.as_raw_fd(), EVIOCGSW_8, buf.as_mut_ptr()) };
                        if rc >= 0 {
                            let is_tablet = (buf[SW_TABLET_MODE / 8] & (1 << (SW_TABLET_MODE % 8))) != 0;
                            state = Some(if is_tablet {
                                TabletState::Tablet
                            } else {
                                TabletState::Laptop
                            });
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                        state = Some(TabletState::PermissionDenied);
                    }
                    Err(_) => {}
                }
                break;
            }
        }
        return (Some(name), state);
    }
    (None, None)
}

pub fn is_valid_admin_group(group: &str) -> bool {
    matches!(group, "wheel" | "sudo" | "adm")
}

fn validate_sysfs_path(path: &Path) -> Result<(), String> {
    if !path.starts_with("/sys/") {
        return Err(format!("Refusing to access non-sysfs path: {}", path.display()));
    }
    Ok(())
}

fn validate_sysfs_value(value: &str) -> Result<String, String> {
    let val = value.trim();
    if val.is_empty() || val.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r') {
        return Err("Invalid sysfs value.".to_string());
    }
    Ok(val.to_string())
}

pub fn read_privileged(path: &Path) -> Result<String, String> {
    validate_sysfs_path(path)?;
    if let Ok(s) = fs::read_to_string(path) {
        return Ok(s.trim().to_string());
    }
    let priv_bin = if command_exists("pkexec") {
        "pkexec"
    } else if command_exists("sudo") {
        "sudo"
    } else {
        return Err(format!("Permission denied reading {}", path.display()));
    };
    let output = Command::new(priv_bin)
        .arg("cat")
        .arg(path)
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Failed to run {priv_bin}: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let msg = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if msg.is_empty() {
            "Authentication canceled or denied.".to_string()
        } else {
            msg
        })
    }
}

fn command_exists(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| {
        let candidate = dir.join(bin);
        fs::metadata(&candidate)
            .map_or(false, |m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
    })
}

fn cached_admin_group() -> &'static str {
    static GROUP: OnceLock<String> = OnceLock::new();
    GROUP.get_or_init(detect_admin_group).as_str()
}

fn cached_is_nixos() -> bool {
    static IS_NIXOS: OnceLock<bool> = OnceLock::new();
    *IS_NIXOS.get_or_init(|| Path::new("/etc/NIXOS").exists())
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

    let scaling_governor = read_trimmed(Path::new("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor"));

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

    let touchpad_inhibit_paths = find_touchpad_inhibit_paths();
    let touchpad_disabled = if touchpad_inhibit_paths.is_empty() {
        None
    } else {
        Some(
            touchpad_inhibit_paths
                .iter()
                .any(|p| read_trimmed(p).as_deref() == Some("1")),
        )
    };

    let read_thinklmi_bool = |attr: &str| -> (Option<PathBuf>, Option<bool>, bool) {
        let p = PathBuf::from(format!(
            "/sys/class/firmware-attributes/thinklmi/attributes/{attr}/current_value"
        ));
        if !p.exists() {
            return (None, None, false);
        }
        match fs::read_to_string(&p) {
            Ok(raw) => {
                let low = raw.trim().to_lowercase();
                (
                    Some(p),
                    Some(low == "enable" || low == "enabled" || low == "1"),
                    true,
                )
            }
            Err(_) => (Some(p), None, false),
        }
    };

    let (flip_boot_path, flip_boot_on, flip_boot_readable) = read_thinklmi_bool("FlipBoot");
    let (charge_in_battery_path, charge_in_battery_on, charge_in_battery_readable) =
        read_thinklmi_bool("ChargeInBattery");
    let (foolproof_fn_path, foolproof_fn_on, foolproof_fn_readable) =
        read_thinklmi_bool("FoolProofFnCtrl");

    let (tablet_switch, tablet_state) = find_tablet_switch();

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
        scaling_governor,
        kbd_path,
        kbd_level,
        kbd_max,
        fn_lock_path,
        fn_lock_on,
        usb_charge_path,
        usb_charge_on,
        camera_path,
        camera_on,
        touchpad_inhibit_paths,
        touchpad_disabled,
        flip_boot_path,
        flip_boot_on,
        flip_boot_readable,
        charge_in_battery_path,
        charge_in_battery_on,
        charge_in_battery_readable,
        foolproof_fn_path,
        foolproof_fn_on,
        foolproof_fn_readable,
        tablet_switch,
        tablet_state,
        has_fwupdmgr: command_exists("fwupdmgr"),
        rules_installed: Path::new("/etc/udev/rules.d/99-wattdeck.rules").exists(),
        admin_group: cached_admin_group().to_string(),
        is_nixos: cached_is_nixos(),
    }
}

pub fn write_sysfs(path: &Path, value: &str) -> Result<(), String> {
    validate_sysfs_path(path)?;
    let val = validate_sysfs_value(value)?;
    let payload = format!("{val}\n");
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
    let val = validate_sysfs_value(value)?;
    let payload = format!("{val}\n");
    let mut remaining = Vec::new();
    for p in paths {
        validate_sysfs_path(p)?;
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
        return Err("Permission denied writing sysfs files.".to_string());
    };

    let mut child = Command::new(priv_bin)
        .arg("tee")
        .args(&remaining)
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

pub fn detect_admin_group() -> String {
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            Command::new("id")
                .arg("-un")
                .output()
                .ok()
                .and_then(|o| o.status.success().then_some(o.stdout))
                .map(|b| String::from_utf8_lossy(&b).trim().to_string())
                .filter(|s| !s.is_empty())
        });

    let primary_gid = user.as_deref().and_then(|u| {
        let passwd = fs::read_to_string("/etc/passwd").ok()?;
        for line in passwd.lines() {
            let mut cols = line.split(':');
            if cols.next() == Some(u) {
                return cols.nth(2).map(|g| g.to_string());
            }
        }
        None
    });

    let Ok(group_file) = fs::read_to_string("/etc/group") else {
        return "wheel".to_string();
    };

    let candidates = ["wheel", "sudo", "adm"];
    let mut existing = Vec::new();
    for line in group_file.lines() {
        let mut cols = line.split(':');
        let Some(name) = cols.next() else { continue };
        let _pw = cols.next();
        let Some(gid) = cols.next() else { continue };
        let members = cols.next().unwrap_or("");
        if !candidates.contains(&name) {
            continue;
        }
        existing.push(name.to_string());
        let is_primary = primary_gid.as_deref() == Some(gid);
        let is_member = user
            .as_deref()
            .map_or(false, |u| members.split(',').any(|m| m.trim() == u));
        if is_primary || is_member {
            return name.to_string();
        }
    }
    for c in ["wheel", "sudo"] {
        if existing.iter().any(|g| g == c) {
            return c.to_string();
        }
    }
    "wheel".to_string()
}

pub fn build_udev_rules(group: &str) -> Result<String, String> {
    if !is_valid_admin_group(group) {
        return Err(format!("Refusing unsupported admin group: {group}"));
    }
    // Zero '$' shell variables: systemd-udevd treats unescaped '$' in RUN+= as a substitution token.
    // Explicit PATH ensures chgrp/chmod/find work under udev's minimal execution environment.
    // Optional attribute checks use if/then/fi so missing files exit 0 without log noise.
    let path_env = "PATH=/usr/bin:/bin:/usr/sbin:/sbin:/run/current-system/sw/bin";
    Ok(format!(
        r#"# /etc/udev/rules.d/99-wattdeck.rules
# Generated by WattDeck for passwordless laptop hardware controls ('{group}' group)

# IdeaPad / Yoga / Legion ACPI attributes
SUBSYSTEM=="platform", DRIVER=="ideapad_acpi|ideapad_laptop", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys%p/conservation_mode ]; then chgrp {group} /sys%p/conservation_mode && chmod 0664 /sys%p/conservation_mode; fi'"
SUBSYSTEM=="platform", DRIVER=="ideapad_acpi|ideapad_laptop", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys%p/fn_lock ]; then chgrp {group} /sys%p/fn_lock && chmod 0664 /sys%p/fn_lock; fi'"
SUBSYSTEM=="platform", DRIVER=="ideapad_acpi|ideapad_laptop", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys%p/usb_charging ]; then chgrp {group} /sys%p/usb_charging && chmod 0664 /sys%p/usb_charging; fi'"
SUBSYSTEM=="platform", DRIVER=="ideapad_acpi|ideapad_laptop", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys%p/camera_power ]; then chgrp {group} /sys%p/camera_power && chmod 0664 /sys%p/camera_power; fi'"

# Battery charge thresholds & charge_types (ThinkPad, ASUS, Framework, Lenovo, etc.)
SUBSYSTEM=="power_supply", KERNEL=="BAT*", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys%p/charge_control_end_threshold ]; then chgrp {group} /sys%p/charge_control_end_threshold && chmod 0664 /sys%p/charge_control_end_threshold; fi'"
SUBSYSTEM=="power_supply", KERNEL=="BAT*", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys%p/charge_control_start_threshold ]; then chgrp {group} /sys%p/charge_control_start_threshold && chmod 0664 /sys%p/charge_control_start_threshold; fi'"
SUBSYSTEM=="power_supply", KERNEL=="BAT*", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys%p/charge_types ]; then chgrp {group} /sys%p/charge_types && chmod 0664 /sys%p/charge_types; fi'"

# ACPI platform profile
SUBSYSTEM=="platform-profile", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys%p/profile ]; then chgrp {group} /sys%p/profile && chmod 0664 /sys%p/profile; fi; if [ -e /sys/firmware/acpi/platform_profile ]; then chgrp {group} /sys/firmware/acpi/platform_profile && chmod 0664 /sys/firmware/acpi/platform_profile; fi'"

# Keyboard backlight & Fn-Lock LEDs
SUBSYSTEM=="leds", KERNEL=="*::kbd_backlight", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys%p/brightness ]; then chgrp {group} /sys%p/brightness && chmod 0664 /sys%p/brightness; fi'"
SUBSYSTEM=="leds", KERNEL=="*::fnlock", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys%p/brightness ]; then chgrp {group} /sys%p/brightness && chmod 0664 /sys%p/brightness; fi'"

# CPU cpufreq turbo boost & EPP
SUBSYSTEM=="cpu", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys%p/cpufreq/energy_performance_preference ]; then chgrp {group} /sys%p/cpufreq/energy_performance_preference && chmod 0664 /sys%p/cpufreq/energy_performance_preference; fi; if [ -e /sys/devices/system/cpu/cpufreq/boost ]; then chgrp {group} /sys/devices/system/cpu/cpufreq/boost && chmod 0664 /sys/devices/system/cpu/cpufreq/boost; fi; if [ -e /sys/devices/system/cpu/intel_pstate/no_turbo ]; then chgrp {group} /sys/devices/system/cpu/intel_pstate/no_turbo && chmod 0664 /sys/devices/system/cpu/intel_pstate/no_turbo; fi'"

# 2-in-1 Tablet Mode sensor switch (active desktop user + '{group}' group)
KERNEL=="event*", SUBSYSTEM=="input", ATTRS{{name}}=="*Tablet Mode*|*tablet mode*|*tabletmode*|*Tablet mode*", TAG+="uaccess", MODE="0664", GROUP="{group}"

# Built-in touchpad inhibit toggle (works on all Wayland/X11 desktops)
SUBSYSTEM=="input", KERNEL=="input*", ATTR{{name}}=="*Touchpad*|*touchpad*", DEVPATH!="*/virtual/*", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -d /sys%p/.. ]; then find /sys%p/.. -mindepth 2 -maxdepth 2 -name inhibited -exec chgrp {group} {{}} + -exec chmod 0664 {{}} +; fi'"

# Allowlisted think-lmi firmware attributes (never boot/security settings)
SUBSYSTEM=="firmware-attributes", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys/class/firmware-attributes/thinklmi/attributes/FlipBoot/current_value ]; then chgrp {group} /sys/class/firmware-attributes/thinklmi/attributes/FlipBoot/current_value && chmod 0664 /sys/class/firmware-attributes/thinklmi/attributes/FlipBoot/current_value; fi'"
SUBSYSTEM=="firmware-attributes", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys/class/firmware-attributes/thinklmi/attributes/ChargeInBattery/current_value ]; then chgrp {group} /sys/class/firmware-attributes/thinklmi/attributes/ChargeInBattery/current_value && chmod 0664 /sys/class/firmware-attributes/thinklmi/attributes/ChargeInBattery/current_value; fi'"
SUBSYSTEM=="firmware-attributes", ACTION=="add|change", RUN+="/bin/sh -c '{path_env}; if [ -e /sys/class/firmware-attributes/thinklmi/attributes/FoolProofFnCtrl/current_value ]; then chgrp {group} /sys/class/firmware-attributes/thinklmi/attributes/FoolProofFnCtrl/current_value && chmod 0664 /sys/class/firmware-attributes/thinklmi/attributes/FoolProofFnCtrl/current_value; fi'"
"#
    ))
}

pub fn build_tmpfiles_conf(group: &str) -> Result<String, String> {
    if !is_valid_admin_group(group) {
        return Err(format!("Refusing unsupported admin group: {group}"));
    }
    Ok(format!(
        r#"# /etc/tmpfiles.d/wattdeck.conf
# Generated by WattDeck for passwordless laptop hardware controls ('{group}' group)
z /sys/bus/platform/drivers/ideapad_acpi/*/conservation_mode 0664 root {group} -
z /sys/bus/platform/drivers/ideapad_acpi/*/fn_lock 0664 root {group} -
z /sys/bus/platform/drivers/ideapad_acpi/*/usb_charging 0664 root {group} -
z /sys/bus/platform/drivers/ideapad_acpi/*/camera_power 0664 root {group} -
z /sys/bus/platform/drivers/ideapad_laptop/*/conservation_mode 0664 root {group} -
z /sys/bus/platform/drivers/ideapad_laptop/*/fn_lock 0664 root {group} -
z /sys/bus/platform/drivers/ideapad_laptop/*/usb_charging 0664 root {group} -
z /sys/bus/platform/drivers/ideapad_laptop/*/camera_power 0664 root {group} -
z /sys/class/power_supply/BAT*/charge_control_end_threshold 0664 root {group} -
z /sys/class/power_supply/BAT*/charge_control_start_threshold 0664 root {group} -
z /sys/class/power_supply/BAT*/charge_types 0664 root {group} -
z /sys/firmware/acpi/platform_profile 0664 root {group} -
z /sys/class/platform-profile/platform-profile-*/profile 0664 root {group} -
z /sys/devices/system/cpu/cpufreq/boost 0664 root {group} -
z /sys/devices/system/cpu/intel_pstate/no_turbo 0664 root {group} -
z /sys/devices/system/cpu/cpu*/cpufreq/energy_performance_preference 0664 root {group} -
z /sys/class/leds/*kbd_backlight/brightness 0664 root {group} -
z /sys/class/leds/*fnlock/brightness 0664 root {group} -
z /sys/class/firmware-attributes/thinklmi/attributes/FlipBoot/current_value 0664 root {group} -
z /sys/class/firmware-attributes/thinklmi/attributes/ChargeInBattery/current_value 0664 root {group} -
z /sys/class/firmware-attributes/thinklmi/attributes/FoolProofFnCtrl/current_value 0664 root {group} -
"#
    ))
}

pub fn install_udev_rules(group: &str) -> Result<(), String> {
    if !is_valid_admin_group(group) {
        return Err(format!("Unsupported admin group '{group}'."));
    }
    let priv_bin = if command_exists("pkexec") {
        "pkexec"
    } else if command_exists("sudo") {
        "sudo"
    } else {
        return Err("Neither pkexec nor sudo found.".to_string());
    };

    let udev = build_udev_rules(group)?;
    let tmpfiles = build_tmpfiles_conf(group)?;
    let script = format!(
        "set -e
export PATH=\"/usr/bin:/bin:/usr/sbin:/sbin:/run/current-system/sw/bin:$PATH\"
umask 022
mkdir -p /etc/udev/rules.d /etc/tmpfiles.d
cat <<'WATTDECK_UDEV' > /etc/udev/rules.d/99-wattdeck.rules
{udev}WATTDECK_UDEV
cat <<'WATTDECK_TMP' > /etc/tmpfiles.d/wattdeck.conf
{tmpfiles}WATTDECK_TMP
chmod 0644 /etc/udev/rules.d/99-wattdeck.rules /etc/tmpfiles.d/wattdeck.conf
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules
  udevadm trigger --subsystem-match=platform --subsystem-match=power_supply --subsystem-match=platform-profile --subsystem-match=leds --subsystem-match=cpu --subsystem-match=input --subsystem-match=firmware-attributes || true
fi
if command -v systemd-tmpfiles >/dev/null 2>&1; then
  systemd-tmpfiles --create /etc/tmpfiles.d/wattdeck.conf || true
fi
"
    );

    let output = Command::new(priv_bin)
        .args(["sh", "-c", &script])
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Failed to run {priv_bin}: {e}"))?;

    if output.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if msg.is_empty() {
            "Authentication canceled or failed.".to_string()
        } else {
            msg
        })
    }
}

pub fn remove_udev_rules() -> Result<(), String> {
    let priv_bin = if command_exists("pkexec") {
        "pkexec"
    } else if command_exists("sudo") {
        "sudo"
    } else {
        return Err("Neither pkexec nor sudo found.".to_string());
    };

    let script = "set -e
export PATH=\"/usr/bin:/bin:/usr/sbin:/sbin:/run/current-system/sw/bin:$PATH\"
rm -f /etc/udev/rules.d/99-wattdeck.rules /etc/tmpfiles.d/wattdeck.conf
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules || true
fi
";
    let output = Command::new(priv_bin)
        .args(["sh", "-c", script])
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Failed to run {priv_bin}: {e}"))?;

    if output.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if msg.is_empty() {
            "Authentication canceled or failed.".to_string()
        } else {
            msg
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_bracketed_choices_extracts_active_and_all() {
        let (active, choices) = parse_bracketed_choices("Standard [Long_Life] Fast");
        assert_eq!(active.as_deref(), Some("Long_Life"));
        assert_eq!(choices, vec!["Standard", "Long_Life", "Fast"]);

        let (active_none, choices_none) = parse_bracketed_choices("low-power balanced performance");
        assert_eq!(active_none, None);
        assert_eq!(choices_none, vec!["low-power", "balanced", "performance"]);
    }

    #[test]
    fn valid_admin_group_allowlist() {
        assert!(is_valid_admin_group("wheel"));
        assert!(is_valid_admin_group("sudo"));
        assert!(is_valid_admin_group("adm"));
        assert!(!is_valid_admin_group("wheel; rm -rf /"));
        assert!(!is_valid_admin_group("root"));
        assert!(!is_valid_admin_group(""));
    }

    #[test]
    fn udev_rules_have_no_dollar_vars_and_set_path() {
        let rules = build_udev_rules("wheel").expect("valid group");
        assert!(!rules.contains('$'), "udev rules must not contain '$' tokens");
        assert!(rules.contains("PATH=/usr/bin:/bin:/usr/sbin:/sbin:/run/current-system/sw/bin"));
        assert!(rules.contains("DEVPATH!=\"*/virtual/*\""));
        assert!(rules.contains("GROUP=\"wheel\""));
    }

    #[test]
    fn udev_and_tmpfiles_only_allowlist_safe_thinklmi_attrs() {
        let rules = build_udev_rules("sudo").expect("valid group");
        let tmp = build_tmpfiles_conf("sudo").expect("valid group");
        for txt in [&rules, &tmp] {
            assert!(txt.contains("FlipBoot"));
            assert!(txt.contains("ChargeInBattery"));
            assert!(txt.contains("FoolProofFnCtrl"));
            for forbidden in [
                "SecureBoot",
                "BiosBackFlash",
                "BootOrder",
                "BootMode",
                "FastBoot",
                "AMDSVMTechnology",
                "fan_mode",
            ] {
                assert!(!txt.contains(forbidden), "unexpected attr {forbidden}");
            }
        }
        assert!(build_udev_rules("badgroup").is_err());
        assert!(build_tmpfiles_conf("badgroup").is_err());
    }

    #[test]
    fn sysfs_validation_guards_paths_and_values() {
        assert!(validate_sysfs_path(Path::new("/sys/class/power_supply/BAT0/charge_types")).is_ok());
        assert!(validate_sysfs_path(Path::new("/etc/passwd")).is_err());
        assert!(validate_sysfs_value("balanced").is_ok());
        assert!(validate_sysfs_value("").is_err());
        assert!(validate_sysfs_value("1\n2").is_err());
        assert!(validate_sysfs_value("foo\0bar").is_err());
    }

    #[test]
    fn cpu_index_sorts_numerically() {
        let mut paths = vec![
            PathBuf::from("/sys/devices/system/cpu/cpu10/cpufreq/energy_performance_preference"),
            PathBuf::from("/sys/devices/system/cpu/cpu2/cpufreq/energy_performance_preference"),
            PathBuf::from("/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference"),
        ];
        paths.sort_by_key(|p| cpu_index(p));
        assert_eq!(
            paths[0],
            PathBuf::from("/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference")
        );
        assert_eq!(
            paths[1],
            PathBuf::from("/sys/devices/system/cpu/cpu2/cpufreq/energy_performance_preference")
        );
    }
}
