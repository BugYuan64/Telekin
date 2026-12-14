#include "Driver.h"

#include <cstdint>
#include <cstring>

namespace {

static_assert(IOCTL_TELEKIN_VHID_PING == 0x00222000u,
              "IOCTL_TELEKIN_VHID_PING must match Rust vhid.rs");
static_assert(IOCTL_TELEKIN_VHID_KEYBOARD == 0x00222004u,
              "IOCTL_TELEKIN_VHID_KEYBOARD must match Rust vhid.rs");
static_assert(IOCTL_TELEKIN_VHID_MOUSE_REL == 0x00222008u,
              "IOCTL_TELEKIN_VHID_MOUSE_REL must match Rust vhid.rs");
static_assert(IOCTL_TELEKIN_VHID_MOUSE_ABS == 0x0022200Cu,
              "IOCTL_TELEKIN_VHID_MOUSE_ABS must match Rust vhid.rs");
static_assert(sizeof(TELEKIN_VHID_KEYBOARD_REPORT) == 9,
              "Keyboard HID report must be 9 bytes");
static_assert(sizeof(TELEKIN_VHID_MOUSE_REL_REPORT) == 8,
              "Relative mouse HID report must be 8 bytes");
static_assert(sizeof(TELEKIN_VHID_MOUSE_ABS_REPORT) == 8,
              "Absolute mouse HID report must be 8 bytes");

// Composite USB HID Report Descriptor exposing three top-level collections:
//   Report ID 1: 6KRO Keyboard (9 bytes: ID + Modifiers + Reserved + Keys[6])
//   Report ID 2: Relative Mouse (8 bytes: ID + 5 Buttons + 16-bit rel X/Y + 8-bit Wheel/HWheel)
//   Report ID 3: Absolute Pointer (8 bytes: ID + 5 Buttons + 16-bit abs X/Y 0..32767 + Wheel/HWheel)
constexpr UCHAR kHidReportDescriptor[] = {
    // -------------------------------------------------------------------------
    // Collection 1: Keyboard (Report ID 1)
    // -------------------------------------------------------------------------
    0x05, 0x01,       // Usage Page (Generic Desktop Controls)
    0x09, 0x06,       // Usage (Keyboard)
    0xA1, 0x01,       // Collection (Application)
    0x85, 0x01,       //   Report ID (1)
    // Modifier bits (Left Ctrl 0xE0 .. Right GUI 0xE7) -> 1 byte
    0x05, 0x07,       //   Usage Page (Keyboard/Keypad)
    0x19, 0xE0,       //   Usage Minimum (Keyboard LeftControl)
    0x29, 0xE7,       //   Usage Maximum (Keyboard Right GUI)
    0x15, 0x00,       //   Logical Minimum (0)
    0x25, 0x01,       //   Logical Maximum (1)
    0x75, 0x01,       //   Report Size (1)
    0x95, 0x08,       //   Report Count (8)
    0x81, 0x02,       //   Input (Data, Variable, Absolute)
    // Reserved OEM byte -> 1 byte
    0x95, 0x01,       //   Report Count (1)
    0x75, 0x08,       //   Report Size (8)
    0x81, 0x01,       //   Input (Constant, Array, Absolute)
    // Standard Keyboard LED output bits (5 LEDs + 3 padding bits)
    0x05, 0x08,       //   Usage Page (LEDs)
    0x19, 0x01,       //   Usage Minimum (Num Lock)
    0x29, 0x05,       //   Usage Maximum (Kana)
    0x95, 0x05,       //   Report Count (5)
    0x75, 0x01,       //   Report Size (1)
    0x91, 0x02,       //   Output (Data, Variable, Absolute)
    0x95, 0x01,       //   Report Count (1)
    0x75, 0x03,       //   Report Size (3)
    0x91, 0x01,       //   Output (Constant, Array, Absolute)
    // 6-key rollover usage array -> 6 bytes
    0x05, 0x07,       //   Usage Page (Keyboard/Keypad)
    0x19, 0x00,       //   Usage Minimum (0x00)
    0x29, 0xFF,       //   Usage Maximum (0xFF)
    0x15, 0x00,       //   Logical Minimum (0)
    0x26, 0xFF, 0x00, //   Logical Maximum (255)
    0x95, 0x06,       //   Report Count (6)
    0x75, 0x08,       //   Report Size (8)
    0x81, 0x00,       //   Input (Data, Array, Absolute)
    0xC0,             // End Collection

    // -------------------------------------------------------------------------
    // Collection 2: Relative Mouse (Report ID 2)
    // -------------------------------------------------------------------------
    0x05, 0x01,       // Usage Page (Generic Desktop Controls)
    0x09, 0x02,       // Usage (Mouse)
    0xA1, 0x01,       // Collection (Application)
    0x85, 0x02,       //   Report ID (2)
    0x09, 0x01,       //   Usage (Pointer)
    0xA1, 0x00,       //   Collection (Physical)
    // 5 Buttons (Left, Right, Middle, Back, Forward) + 3 padding bits -> 1 byte
    0x05, 0x09,       //     Usage Page (Button)
    0x19, 0x01,       //     Usage Minimum (Button 1)
    0x29, 0x05,       //     Usage Maximum (Button 5)
    0x15, 0x00,       //     Logical Minimum (0)
    0x25, 0x01,       //     Logical Maximum (1)
    0x95, 0x05,       //     Report Count (5)
    0x75, 0x01,       //     Report Size (1)
    0x81, 0x02,       //     Input (Data, Variable, Absolute)
    0x95, 0x01,       //     Report Count (1)
    0x75, 0x03,       //     Report Size (3)
    0x81, 0x01,       //     Input (Constant, Array, Absolute)
    // Relative X, Y (-32767..32767) -> 4 bytes
    0x05, 0x01,       //     Usage Page (Generic Desktop Controls)
    0x09, 0x30,       //     Usage (X)
    0x09, 0x31,       //     Usage (Y)
    0x16, 0x01, 0x80, //     Logical Minimum (-32767)
    0x26, 0xFF, 0x7F, //     Logical Maximum (+32767)
    0x75, 0x10,       //     Report Size (16)
    0x95, 0x02,       //     Report Count (2)
    0x81, 0x06,       //     Input (Data, Variable, Relative)
    // Vertical Wheel (-127..127) -> 1 byte
    0x09, 0x38,       //     Usage (Wheel)
    0x15, 0x81,       //     Logical Minimum (-127)
    0x25, 0x7F,       //     Logical Maximum (+127)
    0x75, 0x08,       //     Report Size (8)
    0x95, 0x01,       //     Report Count (1)
    0x81, 0x06,       //     Input (Data, Variable, Relative)
    // Horizontal Wheel / AC Pan (-127..127) -> 1 byte
    0x05, 0x0C,       //     Usage Page (Consumer Devices)
    0x0A, 0x38, 0x02, //     Usage (AC Pan = 0x0238)
    0x95, 0x01,       //     Report Count (1)
    0x81, 0x06,       //     Input (Data, Variable, Relative)
    0xC0,             //   End Collection (Physical)
    0xC0,             // End Collection (Application)

    // -------------------------------------------------------------------------
    // Collection 3: Absolute Pointer (Report ID 3)
    // -------------------------------------------------------------------------
    0x05, 0x01,       // Usage Page (Generic Desktop Controls)
    0x09, 0x02,       // Usage (Mouse)
    0xA1, 0x01,       // Collection (Application)
    0x85, 0x03,       //   Report ID (3)
    0x09, 0x01,       //   Usage (Pointer)
    0xA1, 0x00,       //   Collection (Physical)
    // 5 Buttons + 3 padding bits -> 1 byte
    0x05, 0x09,       //     Usage Page (Button)
    0x19, 0x01,       //     Usage Minimum (Button 1)
    0x29, 0x05,       //     Usage Maximum (Button 5)
    0x15, 0x00,       //     Logical Minimum (0)
    0x25, 0x01,       //     Logical Maximum (1)
    0x95, 0x05,       //     Report Count (5)
    0x75, 0x01,       //     Report Size (1)
    0x81, 0x02,       //     Input (Data, Variable, Absolute)
    0x95, 0x01,       //     Report Count (1)
    0x75, 0x03,       //     Report Size (3)
    0x81, 0x01,       //     Input (Constant, Array, Absolute)
    // Absolute X, Y (0..32767) -> 4 bytes
    0x05, 0x01,       //     Usage Page (Generic Desktop Controls)
    0x09, 0x30,       //     Usage (X)
    0x09, 0x31,       //     Usage (Y)
    0x15, 0x00,       //     Logical Minimum (0)
    0x26, 0xFF, 0x7F, //     Logical Maximum (32767)
    0x75, 0x10,       //     Report Size (16)
    0x95, 0x02,       //     Report Count (2)
    0x81, 0x02,       //     Input (Data, Variable, Absolute)
    // Vertical Wheel (-127..127) -> 1 byte
    0x09, 0x38,       //     Usage (Wheel)
    0x15, 0x81,       //     Logical Minimum (-127)
    0x25, 0x7F,       //     Logical Maximum (+127)
    0x75, 0x08,       //     Report Size (8)
    0x95, 0x01,       //     Report Count (1)
    0x81, 0x06,       //     Input (Data, Variable, Relative)
    // Horizontal Wheel / AC Pan (-127..127) -> 1 byte
    0x05, 0x0C,       //     Usage Page (Consumer Devices)
    0x0A, 0x38, 0x02, //     Usage (AC Pan = 0x0238)
    0x95, 0x01,       //     Report Count (1)
    0x81, 0x06,       //     Input (Data, Variable, Relative)
    0xC0,             //   End Collection (Physical)
    0xC0,             // End Collection (Application)
};

struct DeviceContext {
    VHFHANDLE vhfHandle;
};
WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(DeviceContext, GetDeviceContext);

NTSTATUS SubmitVhfReport(VHFHANDLE vhfHandle, UCHAR reportId, PUCHAR buffer, ULONG length) {
    if (!vhfHandle) {
        return STATUS_DEVICE_NOT_READY;
    }

    HID_XFER_PACKET packet{};
    packet.reportBuffer = buffer;
    packet.reportBufferLen = length;
    packet.reportId = reportId;
    return VhfReadReportSubmit(vhfHandle, &packet);
}

void SubmitNeutralReports(VHFHANDLE vhfHandle) {
    if (!vhfHandle) {
        return;
    }

    TELEKIN_VHID_KEYBOARD_REPORT kbZero{};
    kbZero.ReportId = TELEKIN_VHID_REPORT_ID_KEYBOARD;
    SubmitVhfReport(vhfHandle, kbZero.ReportId, reinterpret_cast<PUCHAR>(&kbZero), sizeof(kbZero));

    TELEKIN_VHID_MOUSE_REL_REPORT mouseZero{};
    mouseZero.ReportId = TELEKIN_VHID_REPORT_ID_MOUSE_REL;
    SubmitVhfReport(vhfHandle, mouseZero.ReportId, reinterpret_cast<PUCHAR>(&mouseZero),
                    sizeof(mouseZero));
}

} // namespace

NTSTATUS DriverEntry(PDRIVER_OBJECT driverObject, PUNICODE_STRING registryPath) {
    WDF_DRIVER_CONFIG config;
    WDF_DRIVER_CONFIG_INIT(&config, TelekinVhidDeviceAdd);
    return WdfDriverCreate(driverObject, registryPath, WDF_NO_OBJECT_ATTRIBUTES,
                           &config, WDF_NO_HANDLE);
}

NTSTATUS TelekinVhidDeviceAdd(WDFDRIVER, PWDFDEVICE_INIT deviceInit) {
    WDF_PNPPOWER_EVENT_CALLBACKS pnpCallbacks;
    WDF_PNPPOWER_EVENT_CALLBACKS_INIT(&pnpCallbacks);
    pnpCallbacks.EvtDeviceSelfManagedIoInit = TelekinVhidSelfManagedIoInit;
    pnpCallbacks.EvtDeviceSelfManagedIoCleanup = TelekinVhidSelfManagedIoCleanup;
    WdfDeviceInitSetPnpPowerEventCallbacks(deviceInit, &pnpCallbacks);

    WDF_OBJECT_ATTRIBUTES attributes;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attributes, DeviceContext);
    WDFDEVICE device = nullptr;
    NTSTATUS status = WdfDeviceCreate(&deviceInit, &attributes, &device);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    GetDeviceContext(device)->vhfHandle = nullptr;

    DECLARE_CONST_UNICODE_STRING(kSymbolicLinkName, TELEKIN_VHID_SYMBOLIC_LINK);
    status = WdfDeviceCreateSymbolicLink(device, &kSymbolicLinkName);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    WDF_IO_QUEUE_CONFIG queueConfig;
    WDF_IO_QUEUE_CONFIG_INIT_DEFAULT_QUEUE(&queueConfig, WdfIoQueueDispatchSequential);
    queueConfig.EvtIoDeviceControl = TelekinVhidIoDeviceControl;
    return WdfIoQueueCreate(device, &queueConfig, WDF_NO_OBJECT_ATTRIBUTES, WDF_NO_HANDLE);
}

NTSTATUS TelekinVhidSelfManagedIoInit(WDFDEVICE device) {
    auto* context = GetDeviceContext(device);
    if (context->vhfHandle) {
        return STATUS_SUCCESS;
    }

    // UMDF2 VHF source drivers pass the file handle of the default lower I/O target (vhf.sys).
    const HANDLE lowerTargetHandle =
        WdfIoTargetWdmGetTargetFileHandle(WdfDeviceGetIoTarget(device));
    if (!lowerTargetHandle || lowerTargetHandle == INVALID_HANDLE_VALUE) {
        return STATUS_INVALID_DEVICE_STATE;
    }

    VHF_CONFIG vhfConfig;
    VHF_CONFIG_INIT(&vhfConfig,
                    lowerTargetHandle,
                    static_cast<USHORT>(sizeof(kHidReportDescriptor)),
                    const_cast<PUCHAR>(kHidReportDescriptor));
    vhfConfig.VendorID = TELEKIN_VHID_VENDOR_ID;
    vhfConfig.ProductID = TELEKIN_VHID_PRODUCT_ID;
    vhfConfig.VersionNumber = TELEKIN_VHID_VERSION_NUMBER;
    vhfConfig.VhfClientContext = context;

    NTSTATUS status = VhfCreate(&vhfConfig, &context->vhfHandle);
    if (!NT_SUCCESS(status)) {
        context->vhfHandle = nullptr;
        return status;
    }

    status = VhfStart(context->vhfHandle);
    if (!NT_SUCCESS(status)) {
        VhfDelete(context->vhfHandle, TRUE);
        context->vhfHandle = nullptr;
    }
    return status;
}

void TelekinVhidSelfManagedIoCleanup(WDFDEVICE device) {
    auto* context = GetDeviceContext(device);
    if (context->vhfHandle) {
        SubmitNeutralReports(context->vhfHandle);
        VhfDelete(context->vhfHandle, TRUE);
        context->vhfHandle = nullptr;
    }
}

void TelekinVhidIoDeviceControl(WDFQUEUE queue,
                                WDFREQUEST request,
                                size_t outputBufferLength,
                                size_t inputBufferLength,
                                ULONG ioControlCode) {
    WDFDEVICE device = WdfIoQueueGetDevice(queue);
    auto* context = GetDeviceContext(device);
    NTSTATUS status = STATUS_INVALID_DEVICE_REQUEST;
    ULONG_PTR bytesReturned = 0;

    switch (ioControlCode) {
    case IOCTL_TELEKIN_VHID_PING: {
        if (!context->vhfHandle) {
            status = STATUS_DEVICE_NOT_READY;
            break;
        }
        status = STATUS_SUCCESS;
        if (outputBufferLength >= sizeof(UINT32)) {
            PVOID outputBuffer = nullptr;
            size_t actualLength = 0;
            status = WdfRequestRetrieveOutputBuffer(request, sizeof(UINT32), &outputBuffer,
                                                    &actualLength);
            if (NT_SUCCESS(status) && actualLength >= sizeof(UINT32)) {
                const UINT32 version = TELEKIN_VHID_PROTOCOL_VERSION;
                std::memcpy(outputBuffer, &version, sizeof(version));
                bytesReturned = sizeof(version);
            }
        }
        break;
    }

    case IOCTL_TELEKIN_VHID_KEYBOARD: {
        if (inputBufferLength != sizeof(TELEKIN_VHID_KEYBOARD_REPORT)) {
            status = STATUS_INVALID_BUFFER_SIZE;
            break;
        }
        PVOID inputBuffer = nullptr;
        status = WdfRequestRetrieveInputBuffer(request, sizeof(TELEKIN_VHID_KEYBOARD_REPORT),
                                               &inputBuffer, nullptr);
        if (!NT_SUCCESS(status)) {
            break;
        }
        TELEKIN_VHID_KEYBOARD_REPORT report{};
        std::memcpy(&report, inputBuffer, sizeof(report));
        if (report.ReportId != TELEKIN_VHID_REPORT_ID_KEYBOARD) {
            status = STATUS_INVALID_PARAMETER;
            break;
        }
        report.Reserved = 0;
        status = SubmitVhfReport(context->vhfHandle, report.ReportId,
                                 reinterpret_cast<PUCHAR>(&report), sizeof(report));
        break;
    }

    case IOCTL_TELEKIN_VHID_MOUSE_REL: {
        if (inputBufferLength != sizeof(TELEKIN_VHID_MOUSE_REL_REPORT)) {
            status = STATUS_INVALID_BUFFER_SIZE;
            break;
        }
        PVOID inputBuffer = nullptr;
        status = WdfRequestRetrieveInputBuffer(request, sizeof(TELEKIN_VHID_MOUSE_REL_REPORT),
                                               &inputBuffer, nullptr);
        if (!NT_SUCCESS(status)) {
            break;
        }
        TELEKIN_VHID_MOUSE_REL_REPORT report{};
        std::memcpy(&report, inputBuffer, sizeof(report));
        if (report.ReportId != TELEKIN_VHID_REPORT_ID_MOUSE_REL) {
            status = STATUS_INVALID_PARAMETER;
            break;
        }
        report.Buttons &= 0x1Fu;
        if (report.DeltaX == INT16_MIN) {
            report.DeltaX = -TELEKIN_VHID_REL_MAX;
        }
        if (report.DeltaY == INT16_MIN) {
            report.DeltaY = -TELEKIN_VHID_REL_MAX;
        }
        if (report.Wheel == INT8_MIN) {
            report.Wheel = -127;
        }
        if (report.HWheel == INT8_MIN) {
            report.HWheel = -127;
        }
        status = SubmitVhfReport(context->vhfHandle, report.ReportId,
                                 reinterpret_cast<PUCHAR>(&report), sizeof(report));
        break;
    }

    case IOCTL_TELEKIN_VHID_MOUSE_ABS: {
        if (inputBufferLength != sizeof(TELEKIN_VHID_MOUSE_ABS_REPORT)) {
            status = STATUS_INVALID_BUFFER_SIZE;
            break;
        }
        PVOID inputBuffer = nullptr;
        status = WdfRequestRetrieveInputBuffer(request, sizeof(TELEKIN_VHID_MOUSE_ABS_REPORT),
                                               &inputBuffer, nullptr);
        if (!NT_SUCCESS(status)) {
            break;
        }
        TELEKIN_VHID_MOUSE_ABS_REPORT report{};
        std::memcpy(&report, inputBuffer, sizeof(report));
        if (report.ReportId != TELEKIN_VHID_REPORT_ID_MOUSE_ABS) {
            status = STATUS_INVALID_PARAMETER;
            break;
        }
        report.Buttons &= 0x1Fu;
        if (report.X > TELEKIN_VHID_ABS_MAX) {
            report.X = TELEKIN_VHID_ABS_MAX;
        }
        if (report.Y > TELEKIN_VHID_ABS_MAX) {
            report.Y = TELEKIN_VHID_ABS_MAX;
        }
        if (report.Wheel == INT8_MIN) {
            report.Wheel = -127;
        }
        if (report.HWheel == INT8_MIN) {
            report.HWheel = -127;
        }
        status = SubmitVhfReport(context->vhfHandle, report.ReportId,
                                 reinterpret_cast<PUCHAR>(&report), sizeof(report));
        break;
    }

    default:
        status = STATUS_INVALID_DEVICE_REQUEST;
        break;
    }

    WdfRequestCompleteWithInformation(request, status, bytesReturned);
}
