#pragma once

#define WIN32_NO_STATUS
#include <windows.h>
#undef WIN32_NO_STATUS
#include <ntstatus.h>
#include <winioctl.h>
#include <wdf.h>
#include <vhf.h>

// User-mode symbolic link opened by telekin-host as \\.\TelekinVhid.
#define TELEKIN_VHID_SYMBOLIC_LINK L"\\DosDevices\\TelekinVhid"

// Reference HID device identifiers (test/reference IDs; replace for commercial distribution).
#define TELEKIN_VHID_VENDOR_ID 0x1209u
#define TELEKIN_VHID_PRODUCT_ID 0x544Bu
#define TELEKIN_VHID_VERSION_NUMBER 0x0001u
#define TELEKIN_VHID_PROTOCOL_VERSION 1u

// HID Report IDs matching crates/telekin-host/src/vhid.rs byte-for-byte.
#define TELEKIN_VHID_REPORT_ID_KEYBOARD 1u
#define TELEKIN_VHID_REPORT_ID_MOUSE_REL 2u
#define TELEKIN_VHID_REPORT_ID_MOUSE_ABS 3u

// Absolute pointer logical range (0..=32767) and relative movement bounds (-32767..=32767).
#define TELEKIN_VHID_ABS_MAX 32767u
#define TELEKIN_VHID_REL_MAX 32767

// Custom buffered IOCTLs matching crates/telekin-host/src/vhid.rs.
#define IOCTL_TELEKIN_VHID_PING \
    CTL_CODE(FILE_DEVICE_UNKNOWN, 0x800, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_TELEKIN_VHID_KEYBOARD \
    CTL_CODE(FILE_DEVICE_UNKNOWN, 0x801, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_TELEKIN_VHID_MOUSE_REL \
    CTL_CODE(FILE_DEVICE_UNKNOWN, 0x802, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_TELEKIN_VHID_MOUSE_ABS \
    CTL_CODE(FILE_DEVICE_UNKNOWN, 0x803, METHOD_BUFFERED, FILE_ANY_ACCESS)

#pragma pack(push, 1)

// Report ID 1: Standard 6KRO keyboard report (9 bytes).
typedef struct _TELEKIN_VHID_KEYBOARD_REPORT {
    UINT8 ReportId;
    UINT8 Modifiers;
    UINT8 Reserved;
    UINT8 Keys[6];
} TELEKIN_VHID_KEYBOARD_REPORT, *PTELEKIN_VHID_KEYBOARD_REPORT;

// Report ID 2: Relative mouse report with 16-bit X/Y and V/H wheels (8 bytes).
typedef struct _TELEKIN_VHID_MOUSE_REL_REPORT {
    UINT8 ReportId;
    UINT8 Buttons;
    INT16 DeltaX;
    INT16 DeltaY;
    INT8 Wheel;
    INT8 HWheel;
} TELEKIN_VHID_MOUSE_REL_REPORT, *PTELEKIN_VHID_MOUSE_REL_REPORT;

// Report ID 3: Absolute pointer report in 0..=32767 space with V/H wheels (8 bytes).
typedef struct _TELEKIN_VHID_MOUSE_ABS_REPORT {
    UINT8 ReportId;
    UINT8 Buttons;
    UINT16 X;
    UINT16 Y;
    INT8 Wheel;
    INT8 HWheel;
} TELEKIN_VHID_MOUSE_ABS_REPORT, *PTELEKIN_VHID_MOUSE_ABS_REPORT;

#pragma pack(pop)

// WDF entry points and callbacks for the UMDF2 VHF virtual HID source driver.
extern "C" DRIVER_INITIALIZE DriverEntry;
EVT_WDF_DRIVER_DEVICE_ADD TelekinVhidDeviceAdd;
EVT_WDF_DEVICE_SELF_MANAGED_IO_INIT TelekinVhidSelfManagedIoInit;
EVT_WDF_DEVICE_SELF_MANAGED_IO_CLEANUP TelekinVhidSelfManagedIoCleanup;
EVT_WDF_IO_QUEUE_IO_DEVICE_CONTROL TelekinVhidIoDeviceControl;
