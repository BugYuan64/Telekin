#pragma once

#define WIN32_NO_STATUS
#include <windows.h>
#undef WIN32_NO_STATUS
#include <ntstatus.h>
#include <wdf.h>
#include <iddcx.h>

// WDF entry points and IddCx callbacks for a single virtual display connector.
extern "C" DRIVER_INITIALIZE DriverEntry;
EVT_WDF_DRIVER_DEVICE_ADD TelekinVddDeviceAdd;
EVT_WDF_DEVICE_D0_ENTRY TelekinVddD0Entry;
EVT_IDD_CX_ADAPTER_INIT_FINISHED TelekinVddAdapterInitFinished;
EVT_IDD_CX_PARSE_MONITOR_DESCRIPTION TelekinVddParseMonitorDescription;
EVT_IDD_CX_MONITOR_QUERY_TARGET_MODES TelekinVddQueryTargetModes;
EVT_IDD_CX_ADAPTER_COMMIT_MODES TelekinVddCommitModes;
EVT_IDD_CX_MONITOR_ASSIGN_SWAPCHAIN TelekinVddAssignSwapChain;
EVT_IDD_CX_MONITOR_UNASSIGN_SWAPCHAIN TelekinVddUnassignSwapChain;
