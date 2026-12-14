# Telekin Virtual HID

The Telekin Virtual HID driver is a standalone C++ Windows UMDF 2 driver built on the Microsoft **Virtual HID Framework (VHF)**. It registers a root-enumerated virtual HID source (`ROOT\TelekinVhid`) backed by the inbox `vhf.sys` lower filter and exposes a composite USB HID device with three top-level collections:

- **Report ID 1 — 6KRO Keyboard** (9 bytes): 8 modifier bits (`LeftCtrl`..`RightGUI`), 1 reserved byte, 6-key rollover usage array, plus standard 5-bit LED output descriptor.
- **Report ID 2 — Relative Mouse** (8 bytes): 5 mouse buttons (`Left`, `Right`, `Middle`, `Back`, `Forward`), 16-bit signed relative `X`/`Y` (`-32767..=32767`), 8-bit signed vertical wheel, and 8-bit signed horizontal wheel (`AC Pan`).
- **Report ID 3 — Absolute Pointer** (8 bytes): 5 mouse buttons, 16-bit absolute `X`/`Y` (`0..=32767`), and 8-bit signed vertical/horizontal wheels.

`telekin-host` communicates with this driver through the symbolic link `\\.\TelekinVhid` using four buffered IOCTLs (`IOCTL_TELEKIN_VHID_PING = 0x00222000`, `IOCTL_TELEKIN_VHID_KEYBOARD = 0x00222004`, `IOCTL_TELEKIN_VHID_MOUSE_REL = 0x00222008`, `IOCTL_TELEKIN_VHID_MOUSE_ABS = 0x0022200C`). Building and distributing `telekin-host` does not depend on building this driver: when `\\.\TelekinVhid` is absent, `telekin-host` automatically falls back to Win32 `SendInput`.

## Build the driver / 编译驱动

Use Visual Studio 2022 with **Desktop development with C++**, a matched Windows 10/11 SDK, and the Windows 10/11 **WDK** with Visual Studio integration (including the Virtual HID Framework UMDF headers and libraries). The INF targets Windows 10 version 2004 (build 19041) and later, including Windows 11, for both `x64` and `ARM64`.

1. Create a new Visual Studio **User Mode Driver, Empty (UMDF V2)** project (or start from the WDK VHF UMDF2 sample `hid/vhf/umdf2` in Windows Driver Samples). Remove the sample source and INF files, then add `Driver.h`, `Driver.cpp`, and `TelekinVhid.inf` from this directory.
2. Configure the driver project settings:
   - Target Name: `TelekinVhid` (produces `TelekinVhid.dll`)
   - C++ Language Standard: **ISO C++17** (`/std:c++17`) or later; disable precompiled headers for `Driver.cpp`
   - UMDF Version: **2.27** (minimum target OS Windows 10 version 2004 / 19041)
   - Linker Additional Dependencies: add `$(DDK_LIB_PATH)\vhfum.lib` (UMDF VHF static library; do not link kernel-mode `vhfkm.lib`)
3. Build the target architecture (`x64` or `ARM64`). Run WDK driver package validation (`InfVerif`) and catalog generation (`Inf2Cat`) to produce the signed package containing `TelekinVhid.dll`, `TelekinVhid.inf`, and `TelekinVhid.cat`.

The repository ships the reference C++ source and INF only; the compiled DLL and signed catalog are produced during developer or release packaging.

## Sign and install / 签名与安装

- **Development / 测试签名**：在专用测试机上启用测试签名模式（按目标机器的 Secure Boot / HVCI 策略配置），使用 WDK 测试证书签名并信任该证书至本机 `Root` 与 `TrustedPublisher` 存储区。
- **Production / 正式分发**：通过 Microsoft Hardware Developer Program 与 EV 代码签名证书提交 **WHQL (HLK)** 认证签名，或在目标 Windows 版本与分发渠道允许时使用 **Microsoft Attestation Signing**（注意 Attestation 签名提供微软签名但不等同于 WHQL 认证）。

From an elevated PowerShell prompt in the signed package directory:

1. Create the root-enumerated device node and install the driver in one step with the architecture-matched WDK `devcon` utility (first-time installation):

```powershell
devcon install TelekinVhid.inf 'ROOT\TelekinVhid'
```

2. To stage or update the driver package on a machine that already has the `ROOT\TelekinVhid` device node:

```powershell
pnputil /add-driver TelekinVhid.inf /install
```

3. To remove the device node during testing:

```powershell
devcon remove 'ROOT\TelekinVhid'
```

## Verification / 安装验收

1. Open **Device Manager** and confirm **Telekin Virtual HID** appears under **Human Interface Devices**, along with child HID-compliant keyboard and HID-compliant mouse nodes enumerated by `vhf.sys`.
2. Start `telekin-host` and verify that:
   - `telekin_host::vhid::probe_virtual_hid_driver()` returns `Some("Telekin Virtual HID")`;
   - `telekin_host::input::active_input_backend_name()` returns `"virtual_hid"` (instead of `"send_input"`);
   - Relative mouse motion, absolute positioning, 5-button clicks, vertical/horizontal scroll, and standard keyboard shortcuts inject cleanly without triggering `SendInput` fallback, while Unicode text (`KEYEVENTF_UNICODE`) and native multi-touch (`InjectTouchInput`) continue routing transparently through Win32 APIs.
3. For games or anti-cheat / elevated UAC prompts, ensure `telekin-host` has access to `\\.\TelekinVhid` (for example by running as the installed `TelekinHostService` LocalSystem service or with an appropriately scoped device ACL).
