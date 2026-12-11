#include "Driver.h"

#include <array>
#include <cstring>
#include <memory>
#include <new>

#include <d3d11.h>
#include <dxgi1_4.h>
#include <wrl/client.h>

namespace {
using Microsoft::WRL::ComPtr;

struct Timing {
    UINT width;
    UINT height;
    UINT horizontalTotal;
    UINT verticalTotal;
    UINT refresh;
    UINT horizontalSyncOffset;
    UINT horizontalSyncWidth;
    UINT verticalSyncOffset;
    UINT verticalSyncWidth;
    bool positiveVerticalSync;

    constexpr UINT64 PixelRate() const {
        return static_cast<UINT64>(horizontalTotal) * verticalTotal * refresh;
    }
};

// CTA timings for 1080p and UHD, plus reduced-blanking 1440p timings.
constexpr Timing kTimings[] = {
    {1920, 1080, 2200, 1125, 60, 88, 44, 4, 5, true},
    {1920, 1080, 2200, 1125, 120, 88, 44, 4, 5, true},
    {2560, 1440, 2720, 1500, 60, 48, 32, 3, 5, false},
    {2560, 1440, 2720, 1525, 120, 48, 32, 3, 5, false},
    {3840, 2160, 4400, 2250, 60, 176, 88, 8, 10, true},
    {3840, 2160, 4400, 2250, 120, 176, 88, 8, 10, true},
};
constexpr UINT kModeCount = ARRAYSIZE(kTimings);
constexpr UINT kPreferredMode = 0;
constexpr size_t kEdidBlockSize = 128;
using Edid = std::array<BYTE, 2 * kEdidBlockSize>;

// Encode an EDID 1.4 detailed timing descriptor from the same timing used by IddCx.
constexpr void WriteDetailedTiming(Edid& edid, size_t offset, const Timing& mode) {
    const UINT clock = static_cast<UINT>(mode.PixelRate() / 10'000);
    const UINT hBlank = mode.horizontalTotal - mode.width;
    const UINT vBlank = mode.verticalTotal - mode.height;
    edid[offset] = static_cast<BYTE>(clock);
    edid[offset + 1] = static_cast<BYTE>(clock >> 8);
    edid[offset + 2] = static_cast<BYTE>(mode.width);
    edid[offset + 3] = static_cast<BYTE>(hBlank);
    edid[offset + 4] = static_cast<BYTE>(((mode.width >> 8) << 4) | (hBlank >> 8));
    edid[offset + 5] = static_cast<BYTE>(mode.height);
    edid[offset + 6] = static_cast<BYTE>(vBlank);
    edid[offset + 7] = static_cast<BYTE>(((mode.height >> 8) << 4) | (vBlank >> 8));
    edid[offset + 8] = static_cast<BYTE>(mode.horizontalSyncOffset);
    edid[offset + 9] = static_cast<BYTE>(mode.horizontalSyncWidth);
    edid[offset + 10] = static_cast<BYTE>(((mode.verticalSyncOffset & 0xf) << 4) |
                                         (mode.verticalSyncWidth & 0xf));
    edid[offset + 11] = static_cast<BYTE>(((mode.horizontalSyncOffset >> 8) << 6) |
                                         ((mode.horizontalSyncWidth >> 8) << 4) |
                                         ((mode.verticalSyncOffset >> 4) << 2) |
                                         (mode.verticalSyncWidth >> 4));
    edid[offset + 12] = 0x58; // 600 mm wide, low byte.
    edid[offset + 13] = 0x52; // 338 mm tall, low byte.
    edid[offset + 14] = 0x21;
    edid[offset + 17] = mode.positiveVerticalSync ? 0x1e : 0x1a;
}

constexpr void WriteChecksum(Edid& edid, size_t offset) {
    unsigned sum = 0;
    for (size_t i = 0; i < kEdidBlockSize - 1; ++i) {
        sum += edid[offset + i];
    }
    edid[offset + kEdidBlockSize - 1] = static_cast<BYTE>(0u - sum);
}

constexpr Edid MakeEdid() {
    // EDID 1.4 digital display, vendor code TLK, product 1, sRGB, preferred timing.
    Edid edid = {
        0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00,
        0x51, 0x8b, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00,
        0x00, 0x24, 0x01, 0x04, 0xa0, 60, 34, 120, 0x06,
        0xee, 0x91, 0xa3, 0x54, 0x4c, 0x99, 0x26, 0x0f, 0x50, 0x54,
        0x00, 0x00, 0x00,
        0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
        0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
    };
    WriteDetailedTiming(edid, 54, kTimings[kPreferredMode]);
    WriteDetailedTiming(edid, 72, kTimings[2]);
    WriteDetailedTiming(edid, 90, kTimings[3]);
    edid[111] = 0xfc;
    constexpr char kMonitorName[] = "Telekin VDD\n  ";
    for (size_t i = 0; i < sizeof(kMonitorName) - 1; ++i) {
        edid[113 + i] = kMonitorName[i];
    }
    edid[126] = 1;
    WriteChecksum(edid, 0);

    // CTA-861 video block. VIC 118 describes UHD 120 Hz, whose pixel clock
    // exceeds the 16-bit clock field of a detailed timing descriptor.
    constexpr size_t cta = kEdidBlockSize;
    edid[cta] = 0x02;
    edid[cta + 1] = 0x03;
    edid[cta + 2] = 9;
    edid[cta + 4] = 0x44;
    edid[cta + 5] = 16 | 0x80;
    edid[cta + 6] = 63;
    edid[cta + 7] = 97;
    edid[cta + 8] = 118;
    WriteChecksum(edid, cta);
    return edid;
}

constexpr Edid kMonitorEdid = MakeEdid();

DISPLAYCONFIG_VIDEO_SIGNAL_INFO MakeSignal(const Timing& timing, bool target) {
    DISPLAYCONFIG_VIDEO_SIGNAL_INFO signal{};
    signal.pixelRate = timing.PixelRate();
    signal.hSyncFreq = {timing.verticalTotal * timing.refresh, 1};
    signal.vSyncFreq = {timing.refresh, 1};
    signal.activeSize = {timing.width, timing.height};
    signal.totalSize = {timing.horizontalTotal, timing.verticalTotal};
    signal.AdditionalSignalInfo.videoStandard = 255; // D3DKMDT_VSS_OTHER.
    signal.AdditionalSignalInfo.vSyncFreqDivider = target ? 1 : 0;
    signal.scanLineOrdering = DISPLAYCONFIG_SCANLINE_ORDERING_PROGRESSIVE;
    return signal;
}

struct DeviceContext {
    IDDCX_ADAPTER adapter;
};
WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(DeviceContext, GetDeviceContext);

// Each assigned chain owns one worker. IddCx owns the buffer-ready event.
class SwapChainWorker {
public:
    explicit SwapChainWorker(const IDARG_IN_SETSWAPCHAIN& assignment)
        : chain_(assignment.hSwapChain),
          adapterLuid_(assignment.RenderAdapterLuid),
          bufferReady_(assignment.hNextSurfaceAvailable) {}

    ~SwapChainWorker() {
        if (thread_) {
            SetEvent(stop_);
            WaitForSingleObject(thread_, INFINITE);
            CloseHandle(thread_);
        }
        if (stop_) {
            CloseHandle(stop_);
        }
    }

    DWORD Start() {
        stop_ = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        if (!stop_) {
            return GetLastError();
        }
        thread_ = CreateThread(nullptr, 0, ThreadEntry, this, 0, nullptr);
        return thread_ ? ERROR_SUCCESS : GetLastError();
    }

private:
    static DWORD WINAPI ThreadEntry(void* context) {
        auto& worker = *static_cast<SwapChainWorker*>(context);
        worker.Drain();
        // Deleting the assigned chain lets IddCx recover after device loss.
        WdfObjectDelete(worker.chain_);
        return 0;
    }

    void Drain() const {
        ComPtr<IDXGIFactory4> factory;
        ComPtr<IDXGIAdapter> adapter;
        ComPtr<ID3D11Device> device;
        ComPtr<IDXGIDevice> dxgiDevice;
        if (FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&factory))) ||
            FAILED(factory->EnumAdapterByLuid(adapterLuid_, IID_PPV_ARGS(&adapter))) ||
            FAILED(D3D11CreateDevice(adapter.Get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr,
                                     D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0,
                                     D3D11_SDK_VERSION, &device, nullptr, nullptr)) ||
            FAILED(device.As(&dxgiDevice))) {
            return;
        }

        IDARG_IN_SWAPCHAINSETDEVICE setDevice{};
        setDevice.pDevice = dxgiDevice.Get();
        if (FAILED(IddCxSwapChainSetDevice(chain_, &setDevice))) {
            return;
        }

        const HANDLE waitHandles[] = {stop_, bufferReady_};
        while (WaitForSingleObject(stop_, 0) == WAIT_TIMEOUT) {
            IDARG_OUT_RELEASEANDACQUIREBUFFER acquired{};
            const HRESULT hr = IddCxSwapChainReleaseAndAcquireBuffer(chain_, &acquired);
            if (hr == E_PENDING) {
                if (WaitForMultipleObjects(ARRAYSIZE(waitHandles), waitHandles, FALSE, INFINITE) !=
                    WAIT_OBJECT_0 + 1) {
                    break;
                }
                continue;
            }
            if (FAILED(hr)) {
                break;
            }

            // The virtual sink has no hardware scanout. Release the acquired COM
            // reference and immediately acknowledge that frame to the compositor.
            ComPtr<IDXGIResource> surface;
            surface.Attach(acquired.MetaData.pSurface);
            surface.Reset();
            if (FAILED(IddCxSwapChainFinishedProcessingFrame(chain_))) {
                break;
            }
        }
    }

    IDDCX_SWAPCHAIN chain_;
    LUID adapterLuid_;
    HANDLE bufferReady_;
    HANDLE stop_ = nullptr;
    HANDLE thread_ = nullptr;
};

struct MonitorContext {
    SwapChainWorker* worker;
};
WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(MonitorContext, GetMonitorContext);

EVT_WDF_OBJECT_CLEANUP TelekinVddMonitorCleanup;
void TelekinVddMonitorCleanup(WDFOBJECT monitor) {
    delete GetMonitorContext(monitor)->worker;
    GetMonitorContext(monitor)->worker = nullptr;
}
} // namespace

NTSTATUS DriverEntry(PDRIVER_OBJECT driverObject, PUNICODE_STRING registryPath) {
    WDF_DRIVER_CONFIG config;
    WDF_DRIVER_CONFIG_INIT(&config, TelekinVddDeviceAdd);
    return WdfDriverCreate(driverObject, registryPath, WDF_NO_OBJECT_ATTRIBUTES,
                           &config, WDF_NO_HANDLE);
}

NTSTATUS TelekinVddDeviceAdd(WDFDRIVER, PWDFDEVICE_INIT deviceInit) {
    IDD_CX_CLIENT_CONFIG iddConfig;
    IDD_CX_CLIENT_CONFIG_INIT(&iddConfig);
    iddConfig.EvtIddCxAdapterInitFinished = TelekinVddAdapterInitFinished;
    iddConfig.EvtIddCxParseMonitorDescription = TelekinVddParseMonitorDescription;
    iddConfig.EvtIddCxMonitorQueryTargetModes = TelekinVddQueryTargetModes;
    iddConfig.EvtIddCxAdapterCommitModes = TelekinVddCommitModes;
    iddConfig.EvtIddCxMonitorAssignSwapChain = TelekinVddAssignSwapChain;
    iddConfig.EvtIddCxMonitorUnassignSwapChain = TelekinVddUnassignSwapChain;

    WDF_PNPPOWER_EVENT_CALLBACKS powerCallbacks;
    WDF_PNPPOWER_EVENT_CALLBACKS_INIT(&powerCallbacks);
    powerCallbacks.EvtDeviceD0Entry = TelekinVddD0Entry;
    WdfDeviceInitSetPnpPowerEventCallbacks(deviceInit, &powerCallbacks);

    NTSTATUS status = IddCxDeviceInitConfig(deviceInit, &iddConfig);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    WDF_OBJECT_ATTRIBUTES attributes;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attributes, DeviceContext);
    WDFDEVICE device = nullptr;
    status = WdfDeviceCreate(&deviceInit, &attributes, &device);
    return NT_SUCCESS(status) ? IddCxDeviceInitialize(device) : status;
}

NTSTATUS TelekinVddD0Entry(WDFDEVICE device, WDF_POWER_DEVICE_STATE) {
    auto* context = GetDeviceContext(device);
    if (context->adapter) {
        return STATUS_SUCCESS;
    }

    IDDCX_ENDPOINT_VERSION version{};
    version.Size = sizeof(version);
    version.MajorVer = 1;

    IDDCX_ADAPTER_CAPS caps{};
    caps.Size = sizeof(caps);
    caps.MaxMonitorsSupported = 1;
    caps.EndPointDiagnostics.Size = sizeof(caps.EndPointDiagnostics);
    caps.EndPointDiagnostics.GammaSupport = IDDCX_FEATURE_IMPLEMENTATION_NONE;
    caps.EndPointDiagnostics.TransmissionType = IDDCX_TRANSMISSION_TYPE_WIRED_OTHER;
    caps.EndPointDiagnostics.pEndPointFriendlyName = L"Telekin Virtual Display";
    caps.EndPointDiagnostics.pEndPointManufacturerName = L"Telekin";
    caps.EndPointDiagnostics.pEndPointModelName = L"Telekin VDD";
    caps.EndPointDiagnostics.pFirmwareVersion = &version;
    caps.EndPointDiagnostics.pHardwareVersion = &version;

    IDARG_IN_ADAPTER_INIT init{};
    init.WdfDevice = device;
    init.pCaps = &caps;
    IDARG_OUT_ADAPTER_INIT result{};
    const NTSTATUS status = IddCxAdapterInitAsync(&init, &result);
    if (NT_SUCCESS(status)) {
        context->adapter = result.AdapterObject;
    }
    return status;
}

NTSTATUS TelekinVddAdapterInitFinished(IDDCX_ADAPTER adapter,
                                      const IDARG_IN_ADAPTER_INIT_FINISHED* args) {
    if (!NT_SUCCESS(args->AdapterInitStatus)) {
        return args->AdapterInitStatus;
    }

    IDDCX_MONITOR_INFO info{};
    info.Size = sizeof(info);
    info.MonitorType = DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL;
    info.ConnectorIndex = 0;
    info.MonitorDescription.Size = sizeof(info.MonitorDescription);
    info.MonitorDescription.Type = IDDCX_MONITOR_DESCRIPTION_TYPE_EDID;
    info.MonitorDescription.DataSize = static_cast<UINT>(kMonitorEdid.size());
    info.MonitorDescription.pData = const_cast<BYTE*>(kMonitorEdid.data());
    info.MonitorContainerId = {0x2871dd47, 0x9ae3, 0x4431,
                               {0x9b, 0x8d, 0xe3, 0xf9, 0x70, 0x67, 0xd4, 0x19}};

    WDF_OBJECT_ATTRIBUTES attributes;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attributes, MonitorContext);
    attributes.EvtCleanupCallback = TelekinVddMonitorCleanup;
    IDARG_IN_MONITORCREATE create{};
    create.ObjectAttributes = &attributes;
    create.pMonitorInfo = &info;
    IDARG_OUT_MONITORCREATE created{};
    NTSTATUS status = IddCxMonitorCreate(adapter, &create, &created);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    // IddCx manages the arrived monitor and reports its departure on device removal.
    IDARG_OUT_MONITORARRIVAL arrival{};
    status = IddCxMonitorArrival(created.MonitorObject, &arrival);
    if (!NT_SUCCESS(status)) {
        WdfObjectDelete(created.MonitorObject);
    }
    return status;
}

NTSTATUS TelekinVddParseMonitorDescription(const IDARG_IN_PARSEMONITORDESCRIPTION* args,
                                           IDARG_OUT_PARSEMONITORDESCRIPTION* out) {
    // The only descriptor this driver publishes belongs to the virtual connector.
    if (args->MonitorDescription.Type != IDDCX_MONITOR_DESCRIPTION_TYPE_EDID ||
        args->MonitorDescription.DataSize != kMonitorEdid.size() ||
        !args->MonitorDescription.pData ||
        std::memcmp(args->MonitorDescription.pData, kMonitorEdid.data(), kMonitorEdid.size()) != 0) {
        return STATUS_INVALID_PARAMETER;
    }

    out->MonitorModeBufferOutputCount = kModeCount;
    out->PreferredMonitorModeIdx = kPreferredMode;
    if (args->MonitorModeBufferInputCount == 0) {
        return STATUS_SUCCESS;
    }
    if (args->MonitorModeBufferInputCount < kModeCount) {
        return STATUS_BUFFER_TOO_SMALL;
    }
    for (UINT index = 0; index < kModeCount; ++index) {
        auto& mode = args->pMonitorModes[index];
        mode = {};
        mode.Size = sizeof(mode);
        mode.Origin = IDDCX_MONITOR_MODE_ORIGIN_MONITORDESCRIPTOR;
        mode.MonitorVideoSignalInfo = MakeSignal(kTimings[index], false);
    }
    return STATUS_SUCCESS;
}

NTSTATUS TelekinVddQueryTargetModes(IDDCX_MONITOR, const IDARG_IN_QUERYTARGETMODES* args,
                                    IDARG_OUT_QUERYTARGETMODES* out) {
    out->TargetModeBufferOutputCount = kModeCount;
    if (args->TargetModeBufferInputCount == 0) {
        return STATUS_SUCCESS;
    }
    if (args->TargetModeBufferInputCount < kModeCount) {
        return STATUS_BUFFER_TOO_SMALL;
    }
    for (UINT index = 0; index < kModeCount; ++index) {
        auto& mode = args->pTargetModes[index];
        mode = {};
        mode.Size = sizeof(mode);
        mode.TargetVideoSignalInfo.targetVideoSignalInfo = MakeSignal(kTimings[index], true);
    }
    return STATUS_SUCCESS;
}

NTSTATUS TelekinVddCommitModes(IDDCX_ADAPTER, const IDARG_IN_COMMITMODES*) {
    // Windows owns the virtual scanout mode. A mode change needs no hardware
    // programming. IddCx assigns a chain with surfaces sized for the new mode.
    return STATUS_SUCCESS;
}

NTSTATUS TelekinVddAssignSwapChain(IDDCX_MONITOR monitor, const IDARG_IN_SETSWAPCHAIN* args) {
    auto* context = GetMonitorContext(monitor);
    std::unique_ptr<SwapChainWorker> worker(new (std::nothrow) SwapChainWorker(*args));
    if (!worker || worker->Start() != ERROR_SUCCESS) {
        return STATUS_GRAPHICS_INDIRECT_DISPLAY_ABANDON_SWAPCHAIN;
    }
    context->worker = worker.release();
    return STATUS_SUCCESS;
}

NTSTATUS TelekinVddUnassignSwapChain(IDDCX_MONITOR monitor) {
    auto* context = GetMonitorContext(monitor);
    delete context->worker;
    context->worker = nullptr;
    return STATUS_SUCCESS;
}
