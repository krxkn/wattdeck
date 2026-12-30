# WattDeck

A lightweight, native Rust (GTK-free, Python-free) laptop hardware, battery, and thermal control utility for Linux. Built with `eframe`/`egui` (`glow`) for minimal disk footprint and RAM usage.

## Features
- **Battery & Charging**
  - Live charge %, status, power draw (W), battery health %, and cycle count
  - Conservation Mode (`ideapad_acpi` / `ideapad_laptop` / `VPC*`)
  - Charge Limit slider (`charge_control_end_threshold` — ThinkPad, ASUS, Framework, System76, etc.)
  - Charge Mode selector (`charge_types` — Fast / Standard / Long_Life)
- **Performance & Thermal**
  - ACPI platform profile (`/sys/firmware/acpi/platform_profile`)
  - CPU Turbo Boost (AMD `cpufreq/boost` and Intel `intel_pstate/no_turbo`)
  - CPU Energy Performance Preference (`energy_performance_preference`, batched in one prompt)
  - CPU temperature from `hwmon` (`k10temp`, `zenpower`, `coretemp`, `cpu_thermal`, `acpitz`)
- **Hardware Switches**
  - Keyboard backlight levels (`*kbd_backlight`)
  - Fn-Lock (`ideapad_acpi`/`ideapad_laptop` or `*fnlock*`)
  - Always-On USB charging
  - Camera hardware power
- **System**
  - 2-in-1 tablet mode hinge sensor detection
  - Firmware update check via `fwupdmgr get-updates` (when installed)

Unsupported switches automatically disable themselves — safe across Lenovo IdeaPad, Yoga, ThinkPad, Legion, and other Linux laptops.

## Running the portable `.tar.gz`
No build or runtime bundle required — just extract and run:

```sh
tar -xzf wattdeck-*-x86_64.tar.gz
cd wattdeck-*-x86_64
chmod +x wattdeck
./wattdeck
```

*(Requires only standard host libraries: glibc, Wayland or X11, and OpenGL/EGL — works on Ubuntu, Debian, Fedora, Arch, and namiOS via `/lib64` `nix-ld`.)*

### Optional: passwordless hardware controls
Without udev rules, changing sysfs switches prompts via `pkexec` (polkit). Reference rules are included in [`udev/`](udev/):
- `udev/99-lenovo-hardware.rules` → `/etc/udev/rules.d/`
- `udev/lenovo-hardware.conf` → `/etc/tmpfiles.d/`

*(Adjust the group name `sudo` → `wheel` on Arch/Fedora/namiOS/NixOS.)*

## Building with nami
All build dependencies live in [`project.nami`](project.nami):

```sh
nami run build      # builds target/release/wattdeck
nami run package    # builds portable dist/wattdeck-<version>-x86_64.tar.gz
```
