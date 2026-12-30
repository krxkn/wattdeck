<h1 align="center">
  <img src="assets/wattdeck.svg" width="128" height="128" alt="WattDeck logo"><br>
  WattDeck
</h1>

<h4 align="center">Lightweight, native Rust alternative to Lenovo Vantage for Linux</h4>

> [!WARNING]
> **Status: Alpha / Experimental** — WattDeck is under active development. It has currently been tested on a single laptop model only (see [Tested Hardware](#tested-hardware)).

Built with `eframe`/`egui` (`glow`) so it ships as a tiny standalone binary (~5.5 MB binary, ~2.5 MB `.tar.gz`, ~3.2 MB `.AppImage`) with no Python, GTK, or heavy runtime bundle.

Because WattDeck writes directly to **native Linux firmware / ACPI / EC interfaces**, hardware and BIOS settings stay **consistent across Windows and Linux dual-boot sessions**.

> [!NOTE]
> **Features you don't see are hidden automatically:** WattDeck only displays controls exposed by your laptop's hardware, BIOS/EC firmware, and running Linux kernel. If a toggle (such as **Rapid Charge**, **Flip to Boot**, or **Charge Limit**) does not appear, your hardware or kernel does not currently advertise it — see [Kernel Requirements](#kernel-requirements) below.

<p align="center">
  <img src="assets/screenshot-top.png" width="49%" alt="WattDeck — Battery & Charging and Performance & Thermal">
  <img src="assets/screenshot-bottom.png" width="49%" alt="WattDeck — Hardware and System">
</p>

---

## Tested Hardware

- **Lenovo IdeaPad 5 2-in-1 14AHP9 (`83DR`)** — AMD Ryzen (Hawk Point), `ideapad_acpi`, `think-lmi`

> **Compatibility warning:** WattDeck is designed to work best with **Lenovo consumer laptops** — such as **IdeaPad**, **IdeaPad Flex / 2-in-1**, **Yoga**, **Legion**, and **LOQ** (plus partial support on **ThinkPad** via standard charge-threshold and thermal interfaces). However, **these other models have not been tested yet and some toggles may be unavailable or behave differently** depending on BIOS/EC firmware and Linux kernel version.

---

## Kernel Requirements

Missing features on older kernels are **expected** — WattDeck simply reads what the Linux kernel exposes under `/sys`.

| Feature | Linux Interface | Minimum Kernel | Notes |
| --- | --- | --- | --- |
| **Rapid Charge** | `charge_types` (`Fast`) | **6.19+** | Added to `ideapad_laptop` in Linux 6.19; also requires EC support |
| **Charge Mode** (`Standard` / `Long Life`) | `charge_types` | **6.17+** | Replaces deprecated `conservation_mode` on newer kernels |
| **Conservation Mode** (legacy) | `ideapad_acpi/conservation_mode` | **4.1+** | Works on older kernels alongside or before `charge_types` |
| **AMD Energy Performance Preference** | `amd-pstate-epp` | **6.3+** | Locked to `performance` while Thermal Profile is `Performance` |
| **BIOS / Firmware Toggles** (`FlipBoot`, `ChargeInBattery`, `FoolProofFnCtrl`) | `think-lmi` | **5.14+** | Varies by Lenovo model and BIOS version |
| **Thermal Profile** | `platform_profile` | **5.12+** | Requires ACPI/vendor driver support |
| **Disable Built-in Touchpad** | `input*/inhibited` | **5.8+** | Linux-session toggle (not persisted in BIOS) |
| **Charge Limit slider** | `charge_control_end_threshold` | Driver-dependent | Common on ThinkPad, ASUS, and Framework laptops |
| **CPU Turbo Boost** | `cpufreq/boost` / `no_turbo` | Built-in | Works on AMD and Intel CPUs |

*(Unsupported controls for your hardware or kernel are **automatically hidden** rather than shown as broken toggles.)*

---

## Features

### Battery & Charging
- Live battery percentage, status, power draw (W), health %, and cycle count
- **Conservation Mode** (`ideapad_acpi` / `ideapad_laptop` / `VPC*`)
- **Charge Limit slider** (`charge_control_end_threshold`, 20–100%)
- **Charge Mode** selector (`charge_types`: Standard / Long Life / Rapid Charge)

### Performance & Thermal
- **ACPI Thermal Profile** (`low-power` / `balanced` / `performance` via `platform_profile`)
- **CPU Turbo Boost** (AMD `cpufreq/boost` and Intel `intel_pstate/no_turbo`)
- **CPU Energy Performance Preference (EPP)** (`energy_performance_preference`, applied across all cores)
  - *Note:* On `amd-pstate-epp`, the Linux kernel locks EPP to `performance` while the Thermal Profile is set to `Performance`; switch to `Balanced` or `Quiet` to unlock all modes.
- Live **CPU temperature** (`hwmon`, color-coded when warm/hot)

> **Performance & Thermal Warning:** Changing **Energy Performance Preference (EPP)**, **CPU Turbo Boost**, or **Thermal Profile** directly alters CPU power/frequency behavior. Depending on your workload and cooling, these settings can **improve or worsen thermals, fan noise, battery life, and performance**.

### Hardware & Firmware
- **Keyboard Backlight** levels
- **Fn-Lock**
- **Always-On USB Charging** + **USB Charge on Battery** (`think-lmi` `ChargeInBattery`)
- **Camera Hardware Power**
- **Disable Built-in Touchpad** (kernel `input*/inhibited` toggle — works on all Wayland and X11 desktops; Linux-session toggle rather than a BIOS setting)
- **Flip to Boot** (`think-lmi` `FlipBoot` — auto power on when opening the lid)
- **Foolproof Fn Ctrl** (`think-lmi` `FoolProofFnCtrl`)
- **2-in-1 Hinge Sensor** live state (`SW_TABLET_MODE` when readable)

### System
- **One-click Passwordless Access** (`Enable` / `Remove`) — installs/removes `udev` + `tmpfiles.d` rules with automatic `wheel`/`sudo` group detection so toggles work without password prompts
- **Firmware Updates** check via `fwupdmgr get-updates` (with copyable output when `fwupd` is installed)

---

## Other Laptop Brands

> **Note:** WattDeck is **designed primarily for Lenovo laptops**. Unsupported controls are automatically hidden so it is safe to open on other machines.

Because several features rely on standard Linux kernel interfaces, the following **can work on other brands** (e.g. ASUS, Dell, HP, Framework, System76) when exposed by your kernel/firmware:
- **Thermal Profile** (`/sys/firmware/acpi/platform_profile`)
- **CPU Turbo Boost** (`cpufreq/boost` / `intel_pstate/no_turbo`)
- **CPU EPP** (`energy_performance_preference`)
- **Battery Charge Limit** (`charge_control_end_threshold`) & **Charge Modes** (`charge_types`)
- **Keyboard Backlight** (`*kbd_backlight`)
- **Disable Built-in Touchpad** (kernel `inhibited`)
- **Firmware Update Check** (`fwupdmgr`)

Lenovo-specific features (`Conservation Mode`, `Always-On USB`, `Camera Hardware Power`, `Flip to Boot`, `USB Charge on Battery`, `Foolproof Fn Ctrl`) require `ideapad_acpi` / `think-lmi`.

---

## Installation

Download the latest release for `x86_64` Linux from **Releases**.

WattDeck runs on standard distributions such as **Arch Linux**, **Fedora**, **Ubuntu**, **Debian**, **Linux Mint**, and **openSUSE** (requires only standard host libraries: `glibc`, Wayland or X11, and OpenGL/EGL).

### Option 1: AppImage (recommended)
```sh
chmod +x wattdeck-0.1.0-x86_64.AppImage
./wattdeck-0.1.0-x86_64.AppImage
```
*(If FUSE isn't installed on your system, run with `--appimage-extract-and-run`.)*

### Option 2: Portable `.tar.gz`
```sh
tar -xzf wattdeck-0.1.0-x86_64.tar.gz
cd wattdeck-0.1.0-x86_64
chmod +x wattdeck
./wattdeck
```

To add it to your application launcher, copy the desktop entry and icon:
```sh
install -Dm755 wattdeck ~/.local/bin/wattdeck
install -Dm644 wattdeck.desktop ~/.local/share/applications/wattdeck.desktop
install -Dm644 wattdeck.svg ~/.local/share/icons/hicolor/scalable/apps/wattdeck.svg
```

### Passwordless Hardware Controls (optional)
Out of the box, changing protected hardware settings prompts once per action via `pkexec` (polkit).

To skip prompts:
1. Open **WattDeck**.
2. Scroll to **System → Passwordless Access** and click **Enable**.
3. Authenticate once — WattDeck automatically detects whether your system uses `wheel` (Arch, Fedora, openSUSE) or `sudo` (Ubuntu, Debian, Mint), installs `/etc/udev/rules.d/99-wattdeck.rules` and `/etc/tmpfiles.d/wattdeck.conf`, and applies them immediately.

You can remove the rules anytime by clicking **Remove** in the same row.

*(Optional reference copies of the rules are also in [`udev/`](udev/).)*

---

## Building from Source

```sh
cargo build --release
cargo test
sh scripts/package.sh   # outputs dist/wattdeck-<version>-x86_64.tar.gz & .AppImage
```

---

## License

MIT — see [`LICENSE`](LICENSE).

---

## Disclaimer

WattDeck is an independent open-source project and is **not affiliated with, endorsed by, or sponsored by Lenovo**. All trademarks belong to their respective owners. Use at your own risk.

*AI-assistance note:* This project was developed with the help of an AI coding agent and has not yet undergone a full manual line-by-line review. The codebase is small and self-contained (`src/hw.rs` and `src/main.rs`) — contributions and code reviews are welcome, and you are encouraged to inspect it before enabling privileged `udev` rules.
