# Telekin Virtual Display

The Telekin virtual display is a standalone C++ Windows driver. UMDF 2 and the Indirect Display Class Extension (IddCx) provide the adapter, monitor, and compositor swap-chain APIs. Building and signing the driver uses the Windows Driver Kit (WDK) and a separate Visual Studio project. `telekin-host` uses Windows display enumeration and topology APIs and can be built and distributed independently of the driver package.

The reference exposes one SDR monitor with 1920 × 1080, 2560 × 1440, and 3840 × 2160 modes at 60 and 120 Hz. The preferred mode is 1920 × 1080 at 60 Hz. An EDID 1.4 base block and CTA extension describe the display. A Direct3D 11 worker drains the swap chain on the adapter selected by Windows. Telekin's host capture pipeline handles capture and encoding separately.

## Build the driver

Use Visual Studio 2022 with Desktop development with C++, a matched Windows SDK and Windows 10/11 WDK with Visual Studio integration, and IddCx 1.4 headers and libraries. The INF targets Windows 10 version 2004 (build 19041) and later, including Windows 11. Use a test system matching the chosen x64 or ARM64 build.

1. Create a separate Visual Studio solution from the Microsoft WDK **Indirect Display Driver Sample** (`video/IndirectDisplay/IddSampleDriver` in Windows Driver Samples). Keep its UMDF toolset and IddCx class-extension settings. Remove the sample implementation and INF from that project and add `Driver.cpp`, `Driver.h`, and `TelekinVdd.inf` from this directory.
2. Set the driver target name to `TelekinVdd`, use C++17 or later, and disable precompiled headers for `Driver.cpp`. Configure the class-extension headers and matching `IddCxStub.lib` for IddCx 1.4 and set UMDF 2.27 as the installed minimum. When compiling against a newer kit, select the compatibility settings that preserve those minimum runtime versions. Link `d3d11.lib` and `dxgi.lib` and keep the UMDF driver entry point and linker settings from the template.
3. Build the desired architecture. Use the WDK driver package build to validate the INF and generate `TelekinVdd.cat`, or run `InfVerif` and then `Inf2Cat` for the target OS and architecture. The signed package contains `TelekinVdd.dll`, `TelekinVdd.inf`, and `TelekinVdd.cat` together. Package each architecture with its corresponding DLL.

The repository ships the reference source and INF only. The developer or release build produces the DLL and catalog for signing.

## Sign and install

For development, use the WDK test-signing configuration and trust the test certificate on a dedicated Windows test system configured to load test-signed drivers. Configure test mode according to the system's Secure Boot and memory integrity policies. For distribution, use the Microsoft Hardware Developer Program and its EV certificate requirements. Use Windows Hardware Lab Kit (HLK) testing and submit for Windows Hardware Compatibility Program signing (often called WHQL), or use Microsoft attestation signing where the target Windows release and distribution channel allow it. Attestation provides a Microsoft signature and does not confer WHQL certification.

From an elevated shell in the signed package directory, install on an existing matching device node:

```powershell
pnputil /add-driver TelekinVdd.inf /install
```

For a fresh system, use the matching-architecture WDK DevCon utility to create the root-enumerated node and install the package in one step. Run this once for the single reference adapter:

```powershell
devcon install TelekinVdd.inf 'ROOT\TelekinVdd'
```

Confirm that Device Manager shows **Telekin Virtual Display** under **Display adapters** and that Windows Display Settings shows the new monitor and its refresh options. `telekin_host::display::DisplayTopologyManager` automatically enumerates display adapters with `EnumDisplayDevicesW`. It recognizes this package by the **Telekin Virtual Display** description or the `ROOT\TelekinVdd` hardware ID, and it also recognizes `ROOT\DISPLAY` device IDs used by other indirect display drivers. The reported count covers matching adapters attached to the desktop.

The host also supports a compatible, already-signed IddCx driver such as Virtual Display Driver or Parsec VDD through the same Windows display topology APIs. For privacy blackout without a virtual display driver, the host's DWM curtain path uses `WDA_EXCLUDEFROMCAPTURE` on its own overlay window when supported by Windows and the active capture path.
