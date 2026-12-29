//! Windows 服务生命周期、输入桌面切换与系统安全注意序列。

use std::path::Path;

use serde::Serialize;
use telekin_protocol::PrivilegeLevel;
use tokio::sync::watch;

pub const SERVICE_NAME: &str = "TelekinHostService";
pub const SERVICE_DISPLAY_NAME: &str = "Telekin Remote Desktop Host Service";

#[derive(Debug, Clone, Serialize)]
pub struct ServiceStatusSnapshot {
    pub installed: bool,
    pub running: bool,
    pub privilege_level: PrivilegeLevel,
    pub can_send_sas: bool,
    pub detail: String,
}

#[cfg(not(windows))]
const UNSUPPORTED: &str = "Windows 服务功能仅在 Windows 上可用";

/// 读取当前进程的账户和提升状态。查询失败时按普通用户处理。
pub fn detect_privilege_level() -> PrivilegeLevel {
    #[cfg(windows)]
    return win::detect_privilege_level();
    #[cfg(not(windows))]
    PrivilegeLevel::StandardUser
}

/// 同时返回 SCM 状态和当前进程的权限。
pub fn query_service_status() -> ServiceStatusSnapshot {
    #[cfg(windows)]
    return win::query_service_status();
    #[cfg(not(windows))]
    status_snapshot(false, false, detect_privilege_level(), UNSUPPORTED.into())
}

fn status_snapshot(
    installed: bool,
    running: bool,
    privilege_level: PrivilegeLevel,
    detail: String,
) -> ServiceStatusSnapshot {
    ServiceStatusSnapshot {
        installed,
        running,
        privilege_level,
        can_send_sas: privilege_level == PrivilegeLevel::SystemService,
        detail,
    }
}

/// 使用当前被控端程序注册或更新以 LocalSystem 运行的自动启动服务。
pub fn install_windows_service(config_path: Option<&Path>) -> Result<String, String> {
    #[cfg(windows)]
    {
        let exe_path = std::env::current_exe()
            .map_err(|error| format!("获取被控端程序路径失败（{error}）"))?;
        install_windows_service_for_exe(&exe_path, config_path)
    }
    #[cfg(not(windows))]
    {
        let _ = config_path;
        Err(UNSUPPORTED.into())
    }
}

/// 注册支持 `service run` 的可执行文件，SCM 使用绝对路径启动它。
pub fn install_windows_service_for_exe(
    exe_path: &Path,
    config_path: Option<&Path>,
) -> Result<String, String> {
    #[cfg(windows)]
    {
        if !exe_path.is_file() {
            return Err(format!(
                "Windows 服务程序不存在或不是文件（{}）",
                exe_path.display()
            ));
        }
        win::install_windows_service_for_exe(exe_path, config_path)
    }
    #[cfg(not(windows))]
    {
        let _ = (exe_path, config_path);
        Err(UNSUPPORTED.into())
    }
}

/// 复用独立被控端的配置与环境变量解析，显式配置路径优先。
#[cfg(windows)]
pub fn load_windows_service_config(
    config_path: Option<&Path>,
) -> Result<crate::config::HostConfig, String> {
    use std::ffi::OsStr;

    use clap::Parser;

    let args = [
        OsStr::new("telekin-host"),
        OsStr::new("service"),
        OsStr::new("run"),
    ];
    let config_args = config_path.map(|path| [OsStr::new("--config"), path.as_os_str()]);
    let cli = crate::config::HostCli::try_parse_from(
        args.into_iter().chain(config_args.into_iter().flatten()),
    )
    .map_err(|error| error.to_string())?;
    crate::config::HostConfig::load(&cli)
}

/// 请求服务停止后从 SCM 删除注册，并在结果中说明系统 SAS 策略状态。
pub fn uninstall_windows_service() -> Result<String, String> {
    #[cfg(windows)]
    {
        const POLICY_DETAIL: &str = "。系统级 SoftwareSASGeneration 策略保持当前设置";
        win::uninstall_windows_service()
            .map(|message| format!("{message}{POLICY_DETAIL}"))
            .map_err(|message| format!("卸载 Telekin Windows 服务失败。{message}{POLICY_DETAIL}"))
    }
    #[cfg(not(windows))]
    Err(UNSUPPORTED.into())
}

/// 确认调用线程位于当前窗口站的输入桌面，必要时切换。
pub fn ensure_thread_on_input_desktop() -> bool {
    #[cfg(windows)]
    return win::ensure_thread_on_input_desktop();
    #[cfg(not(windows))]
    false
}

/// 向 Windows 提交 Ctrl+Alt+Del 安全注意序列。
pub fn trigger_send_sas() -> Result<String, String> {
    #[cfg(windows)]
    return win::trigger_send_sas();
    #[cfg(not(windows))]
    Err(UNSUPPORTED.into())
}

/// 交由 SCM 启动工作闭包，并通过 watch 通道转发停止请求。
pub fn run_windows_service_dispatcher<F>(runner: F) -> Result<(), String>
where
    F: FnOnce(watch::Receiver<bool>) + Send + 'static,
{
    #[cfg(windows)]
    return win::run_windows_service_dispatcher(runner);
    #[cfg(not(windows))]
    {
        drop(runner);
        Err(UNSUPPORTED.into())
    }
}

/// 当前进程所在的 Windows 会话 ID（Session 0 为服务会话）。
pub fn current_session_id() -> Option<u32> {
    #[cfg(windows)]
    return win::current_session_id().ok();
    #[cfg(not(windows))]
    None
}

/// 当前是否运行在 Session 0（Windows 服务会话）。
pub fn is_session_zero() -> bool {
    current_session_id() == Some(0)
}

/// 服务入口：Session 0 下启动并看护用户会话 worker；非 Session 0 时在当前进程运行被控端。
pub fn run_service_host_session(
    config_path: Option<&Path>,
    shutdown: watch::Receiver<bool>,
) -> Result<(), String> {
    #[cfg(windows)]
    return win::run_service_host_session(config_path, shutdown);
    #[cfg(not(windows))]
    {
        let _ = (config_path, shutdown);
        Err(UNSUPPORTED.into())
    }
}

/// 按 Windows 参数解析规则引用路径，包括引号前和末尾的反斜杠。
#[cfg(any(windows, test))]
fn format_service_command_line(exe: &Path, config_path: Option<&Path>) -> String {
    fn quote(path: &Path) -> String {
        let mut arg = String::from("\"");
        let mut slashes = 0;
        for ch in path.to_string_lossy().chars() {
            if ch == '\\' {
                slashes += 1;
                continue;
            }
            if ch == '"' {
                slashes = slashes * 2 + 1;
            }
            arg.extend(std::iter::repeat_n('\\', slashes));
            arg.push(ch);
            slashes = 0;
        }
        arg.extend(std::iter::repeat_n('\\', slashes * 2));
        arg.push('"');
        arg
    }

    let mut command = format!("{} service run", quote(exe));
    if let Some(config_path) = config_path {
        command.push_str(" --config ");
        command.push_str(&quote(config_path));
    }
    command
}

/// SendSAS 的 AsUser 参数区分服务调用和用户调用。
#[cfg(any(windows, test))]
fn sas_as_user(level: PrivilegeLevel) -> Result<bool, String> {
    match level {
        PrivilegeLevel::SystemService => Ok(false),
        PrivilegeLevel::ElevatedAdmin => Ok(true),
        PrivilegeLevel::StandardUser => Err(
            "普通用户无法发送 Ctrl+Alt+Del。请在管理员终端执行 telekin-host service install，再启动 Windows SYSTEM 服务。".into(),
        ),
    }
}

#[cfg(windows)]
mod win {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::sync::{Mutex, OnceLock};

    use windows::Win32::Foundation::{
        BOOL, CloseHandle, ERROR_ACCESS_DENIED, ERROR_CALL_NOT_IMPLEMENTED,
        ERROR_EXCEPTION_IN_SERVICE, ERROR_FAILED_SERVICE_CONTROLLER_CONNECT,
        ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_EXISTS, ERROR_SERVICE_MARKED_FOR_DELETE,
        ERROR_SERVICE_NOT_ACTIVE, ERROR_SUCCESS, FreeLibrary, HANDLE,
    };
    use windows::Win32::Security::{
        CreateWellKnownSid, EqualSid, GetTokenInformation, PSID, SECURITY_MAX_SID_SIZE,
        TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser, WinLocalSystemSid,
    };
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_DWORD, RegCloseKey,
        RegOpenKeyExW, RegSetValueExW,
    };
    use windows::Win32::System::Services::*;
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, DESKTOP_ACCESS_FLAGS, DF_ALLOWOTHERACCOUNTHOOK, GetThreadDesktop,
        GetUserObjectInformationW, HDESK, OpenInputDesktop, SetThreadDesktop, UOI_NAME,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThreadId, OpenProcessToken,
    };
    use windows::core::{Error, PCWSTR, PWSTR, s, w};

    use super::*;

    struct Token(HANDLE);
    impl Drop for Token {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    struct ServiceHandle(SC_HANDLE);
    impl Drop for ServiceHandle {
        fn drop(&mut self) {
            let _ = unsafe { CloseServiceHandle(self.0) };
        }
    }

    struct InputDesktop(HDESK);
    impl Drop for InputDesktop {
        fn drop(&mut self) {
            let _ = unsafe { CloseDesktop(self.0) };
        }
    }

    /// GetTokenInformation 返回的 TOKEN_USER 和 SID 必须保留在同一块对齐缓冲区。
    fn is_system_token(token: &Token) -> bool {
        let mut bytes = 0;
        let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut bytes) };
        if bytes < size_of::<TOKEN_USER>() as u32 {
            return false;
        }
        let mut user = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        let ptr = user.as_mut_ptr().cast();
        if unsafe { GetTokenInformation(token.0, TokenUser, Some(ptr), bytes, &mut bytes) }.is_err()
        {
            return false;
        }
        let user_sid = unsafe { (*ptr.cast::<TOKEN_USER>()).User.Sid };
        let mut system_sid = [0u32; SECURITY_MAX_SID_SIZE as usize / size_of::<u32>()];
        let system_sid = PSID(system_sid.as_mut_ptr().cast());
        let mut sid_bytes = SECURITY_MAX_SID_SIZE;
        unsafe {
            CreateWellKnownSid(WinLocalSystemSid, None, system_sid, &mut sid_bytes).is_ok()
                && EqualSid(user_sid, system_sid).is_ok()
        }
    }

    pub(super) fn detect_privilege_level() -> PrivilegeLevel {
        let mut token = HANDLE::default();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
            return PrivilegeLevel::StandardUser;
        }
        let token = Token(token);
        if is_system_token(&token) {
            return PrivilegeLevel::SystemService;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut bytes = 0;
        let elevated = unsafe {
            GetTokenInformation(
                token.0,
                TokenElevation,
                Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut bytes,
            )
        }
        .is_ok()
            && elevation.TokenIsElevated != 0;
        if elevated {
            PrivilegeLevel::ElevatedAdmin
        } else {
            PrivilegeLevel::StandardUser
        }
    }

    fn service_error(action: &str, error: Error) -> String {
        if error.code() == ERROR_ACCESS_DENIED.to_hresult() {
            format!("{action}失败，请以管理员身份打开终端后重试 Windows 服务操作")
        } else {
            format!("{action}失败（{error}）")
        }
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain([0]).collect()
    }

    fn open_scm(access: u32) -> windows::core::Result<ServiceHandle> {
        unsafe { OpenSCManagerW(None, None, access) }.map(ServiceHandle)
    }

    fn open_service(scm: &ServiceHandle, access: u32) -> windows::core::Result<ServiceHandle> {
        let name = wide(SERVICE_NAME);
        unsafe { OpenServiceW(scm.0, PCWSTR(name.as_ptr()), access) }.map(ServiceHandle)
    }

    fn query_state(service: &ServiceHandle) -> windows::core::Result<SERVICE_STATUS_CURRENT_STATE> {
        let mut status = SERVICE_STATUS::default();
        unsafe { QueryServiceStatus(service.0, &mut status) }?;
        Ok(status.dwCurrentState)
    }

    pub(super) fn query_service_status() -> ServiceStatusSnapshot {
        let privilege = detect_privilege_level();
        let (installed, running, mut detail) = match open_scm(SC_MANAGER_CONNECT)
            .and_then(|scm| open_service(&scm, SERVICE_QUERY_STATUS))
        {
            Ok(service) => match query_state(&service) {
                Ok(SERVICE_RUNNING) => (true, true, "Telekin Windows 服务运行中".into()),
                Ok(SERVICE_START_PENDING) => (true, false, "Telekin Windows 服务正在启动".into()),
                Ok(SERVICE_STOP_PENDING) => (true, false, "Telekin Windows 服务正在停止".into()),
                Ok(SERVICE_STOPPED) => (
                    true,
                    false,
                    "Telekin 服务已注册到 Windows SCM（待启动）".into(),
                ),
                Ok(_) => (true, false, "Telekin Windows 服务当前未处于运行状态".into()),
                Err(error) => (true, false, service_error("查询 Windows 服务状态", error)),
            },
            Err(error) if error.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => (
                false,
                false,
                "Telekin Windows 服务尚未安装，请在管理员终端执行 telekin-host service install"
                    .into(),
            ),
            Err(error) => (false, false, service_error("查询 Windows 服务注册", error)),
        };
        if privilege == PrivilegeLevel::SystemService {
            detail.push_str("。当前进程以 SYSTEM 身份运行");
        }
        status_snapshot(installed, running, privilege, detail)
    }

    /// SCM 不继承安装命令的当前目录，因此预先解析程序和配置文件的绝对路径。
    pub(super) fn install_windows_service_for_exe(
        exe_path: &Path,
        config_path: Option<&Path>,
    ) -> Result<String, String> {
        let exe = std::path::absolute(exe_path)
            .map_err(|error| format!("解析服务程序路径失败（{error}）"))?;
        let config_path = config_path
            .map(std::path::absolute)
            .transpose()
            .map_err(|error| format!("解析服务配置路径失败（{error}）"))?;
        if exe.to_str().is_none()
            || config_path
                .as_ref()
                .is_some_and(|path| path.to_str().is_none())
        {
            return Err("被控端程序或配置路径包含无效 Unicode".into());
        }
        let command = wide(&format_service_command_line(&exe, config_path.as_deref()));
        let scm = open_scm(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)
            .map_err(|error| service_error("打开 Windows 服务管理器", error))?;
        let name = wide(SERVICE_NAME);
        let display_name = wide(SERVICE_DISPLAY_NAME);
        let command = PCWSTR(command.as_ptr());
        let display_name = PCWSTR(display_name.as_ptr());
        let created = unsafe {
            CreateServiceW(
                scm.0,
                PCWSTR(name.as_ptr()),
                display_name,
                SERVICE_QUERY_STATUS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                command,
                None,
                None,
                None,
                None,
                None,
            )
        };
        let detail = match created {
            Ok(handle) => {
                let _service = ServiceHandle(handle);
                "Telekin Windows 服务已安装并设为自动启动"
            }
            Err(error) if error.code() == ERROR_SERVICE_EXISTS.to_hresult() => {
                let service = open_service(&scm, SERVICE_CHANGE_CONFIG)
                    .map_err(|error| service_error("打开现有 Telekin Windows 服务", error))?;
                // 更新服务时显式指定 LocalSystem，空指针会保留原账户。
                unsafe {
                    ChangeServiceConfigW(
                        service.0,
                        SERVICE_WIN32_OWN_PROCESS,
                        SERVICE_AUTO_START,
                        SERVICE_ERROR_NORMAL,
                        command,
                        None,
                        None,
                        None,
                        w!("LocalSystem"),
                        None,
                        display_name,
                    )
                }
                .map_err(|error| service_error("更新 Telekin Windows 服务", error))?;
                "Telekin Windows 服务已更新并设为自动启动"
            }
            Err(error) => return Err(service_error("安装 Telekin Windows 服务", error)),
        };
        match configure_sas_policy() {
            Ok(()) => Ok(detail.into()),
            Err(error) => {
                let error = service_error("设置 SoftwareSASGeneration 策略", error);
                tracing::warn!(%error);
                Ok(format!("{detail}。{error}"))
            }
        }
    }

    /// 安装成功后尽力写入软件 SAS 策略，注册表失败不影响服务注册。
    fn configure_sas_policy() -> windows::core::Result<()> {
        let mut key = HKEY::default();
        unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System"),
                0,
                KEY_SET_VALUE | KEY_WOW64_64KEY,
                &mut key,
            )
            .ok()?;
            let result = RegSetValueExW(
                key,
                w!("SoftwareSASGeneration"),
                0,
                REG_DWORD,
                Some(&3u32.to_le_bytes()),
            );
            let _ = RegCloseKey(key);
            result.ok()
        }
    }

    pub(super) fn uninstall_windows_service() -> Result<String, String> {
        const DELETE_ACCESS: u32 = 0x0001_0000;
        let scm = open_scm(SC_MANAGER_CONNECT)
            .map_err(|error| service_error("打开 Windows 服务管理器", error))?;
        let service = match open_service(&scm, SERVICE_QUERY_STATUS | SERVICE_STOP | DELETE_ACCESS)
        {
            Ok(service) => service,
            Err(error) if error.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => {
                return Ok("Telekin Windows 服务未安装".into());
            }
            Err(error) if error.code() == ERROR_SERVICE_MARKED_FOR_DELETE.to_hresult() => {
                return Ok(
                    "Telekin Windows 服务已标记删除，停止且句柄关闭后由 Windows 完成卸载".into(),
                );
            }
            Err(error) => return Err(service_error("打开 Telekin Windows 服务", error)),
        };
        let state =
            query_state(&service).map_err(|error| service_error("查询 Windows 服务状态", error))?;
        if state != SERVICE_STOPPED && state != SERVICE_STOP_PENDING {
            let mut status = SERVICE_STATUS::default();
            if let Err(error) =
                unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) }
                && error.code() != ERROR_SERVICE_NOT_ACTIVE.to_hresult()
            {
                return Err(service_error("停止 Telekin Windows 服务", error));
            }
        }
        if let Err(error) = unsafe { DeleteService(service.0) }
            && error.code() != ERROR_SERVICE_MARKED_FOR_DELETE.to_hresult()
        {
            return Err(service_error("删除 Telekin Windows 服务", error));
        }
        Ok("Telekin Windows 服务已标记删除，停止且句柄关闭后由 Windows 完成卸载".into())
    }

    /// 比较桌面对象名称，输入桌面可能随锁屏和 UAC 反复切换。
    fn desktop_name(desktop: HDESK) -> windows::core::Result<Vec<u16>> {
        let handle = HANDLE(desktop.0);
        let mut bytes = 0;
        let first =
            unsafe { GetUserObjectInformationW(handle, UOI_NAME, None, 0, Some(&mut bytes)) };
        if bytes == 0 {
            first?;
        }
        let mut name = vec![0u16; (bytes as usize).div_ceil(size_of::<u16>())];
        unsafe {
            GetUserObjectInformationW(
                handle,
                UOI_NAME,
                Some(name.as_mut_ptr().cast()),
                bytes,
                None,
            )?;
        }
        name.truncate(name.iter().position(|&ch| ch == 0).unwrap_or(name.len()));
        Ok(name)
    }

    struct ThreadDesktop {
        original: HDESK,
        _current: InputDesktop,
    }
    impl Drop for ThreadDesktop {
        fn drop(&mut self) {
            let _ = unsafe { SetThreadDesktop(self.original) };
        }
    }

    thread_local! {
        static THREAD_DESKTOP: RefCell<Option<ThreadDesktop>> = const { RefCell::new(None) };
    }

    pub(super) fn ensure_thread_on_input_desktop() -> bool {
        let Ok(input) = (unsafe {
            OpenInputDesktop(
                DF_ALLOWOTHERACCOUNTHOOK,
                false,
                DESKTOP_ACCESS_FLAGS(0x01ff),
            )
        }) else {
            return false;
        };
        let input = InputDesktop(input);
        let Ok(current) = (unsafe { GetThreadDesktop(GetCurrentThreadId()) }) else {
            return false;
        };
        match (desktop_name(input.0), desktop_name(current)) {
            (Ok(input_name), Ok(current_name)) if input_name == current_name => return true,
            (Ok(_), Ok(_)) => {}
            _ => return false,
        }

        // CloseDesktop 无法关闭仍分配给线程的桌面。切换后才释放上一个自有句柄。
        THREAD_DESKTOP.with(|desktop| {
            if unsafe { SetThreadDesktop(input.0) }.is_err() {
                return false;
            }
            let mut desktop = desktop.borrow_mut();
            if let Some(state) = desktop.as_mut() {
                state._current = input;
            } else {
                *desktop = Some(ThreadDesktop {
                    original: current,
                    _current: input,
                });
            }
            true
        })
    }

    pub(super) fn trigger_send_sas() -> Result<String, String> {
        let as_user = sas_as_user(detect_privilege_level())?;
        // 限定到系统目录，避免高权限进程从工作目录载入同名 DLL。
        let module = unsafe { LoadLibraryExW(w!("sas.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map_err(|error| format!("加载系统 sas.dll 失败（{error}）"))?;
        let proc = unsafe { GetProcAddress(module, s!("SendSAS")) };
        let result = if let Some(proc) = proc {
            let send_sas: unsafe extern "system" fn(BOOL) = unsafe { std::mem::transmute(proc) };
            unsafe { send_sas(BOOL::from(as_user)) };
            Ok("已向 Windows 请求发送 Ctrl+Alt+Del".into())
        } else {
            Err(format!(
                "系统 sas.dll 未提供 SendSAS（{}）",
                Error::from_win32()
            ))
        };
        let _ = unsafe { FreeLibrary(module) };
        result
    }

    type Runner = Box<dyn FnOnce(watch::Receiver<bool>) + Send>;

    struct ServiceContext {
        runner: Option<Runner>,
        shutdown: watch::Sender<bool>,
        status_handle: usize,
        result: Result<(), String>,
    }

    static SERVICE: OnceLock<Mutex<Option<ServiceContext>>> = OnceLock::new();

    fn service_context() -> std::sync::MutexGuard<'static, Option<ServiceContext>> {
        SERVICE
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// 上报 SCM 状态，等待阶段提供检查点和预计等待时间。
    fn report_status(
        handle: usize,
        state: SERVICE_STATUS_CURRENT_STATE,
        exit_code: u32,
    ) -> windows::core::Result<()> {
        let pending = state == SERVICE_START_PENDING || state == SERVICE_STOP_PENDING;
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: if state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
            } else {
                0
            },
            dwWin32ExitCode: exit_code,
            dwCheckPoint: u32::from(pending),
            dwWaitHint: if pending { 10_000 } else { 0 },
            ..Default::default()
        };
        unsafe { SetServiceStatus(SERVICE_STATUS_HANDLE(handle as *mut c_void), &status) }
    }

    unsafe extern "system" fn service_handler(
        control: u32,
        _: u32,
        _: *mut c_void,
        _: *mut c_void,
    ) -> u32 {
        match control {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
                if let Some(service) = service_context().as_ref()
                    && service.status_handle != 0
                    && !*service.shutdown.borrow()
                {
                    let _ = report_status(service.status_handle, SERVICE_STOP_PENDING, 0);
                    service.shutdown.send_replace(true);
                }
                ERROR_SUCCESS.0
            }
            SERVICE_CONTROL_INTERROGATE => ERROR_SUCCESS.0,
            _ => ERROR_CALL_NOT_IMPLEMENTED.0,
        }
    }

    unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
        let name = wide(SERVICE_NAME);
        let registration = unsafe {
            RegisterServiceCtrlHandlerExW(PCWSTR(name.as_ptr()), Some(service_handler), None)
        };
        let mut context = service_context();
        let Some(service) = context.as_mut() else {
            return;
        };
        let handle = match registration {
            Ok(handle) => handle.0 as usize,
            Err(error) => {
                service.result = Err(service_error("注册 Windows 服务控制处理程序", error));
                return;
            }
        };
        let startup = report_status(handle, SERVICE_START_PENDING, 0)
            .and_then(|()| report_status(handle, SERVICE_RUNNING, 0));
        service.status_handle = handle;
        let runner = service.runner.take();
        let shutdown = service.shutdown.subscribe();
        drop(context);

        let result = startup
            .map_err(|error| service_error("上报 Windows 服务启动状态", error))
            .and_then(|()| {
                let runner = runner.ok_or_else(|| "Windows 服务缺少启动任务".to_string())?;
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| runner(shutdown)))
                    .map_err(|_| "Windows 服务任务异常退出".to_string())
            });
        let mut context = service_context();
        if let Some(service) = context.as_mut() {
            let exit_code = if result.is_ok() {
                0
            } else {
                ERROR_EXCEPTION_IN_SERVICE.0
            };
            service.status_handle = 0;
            let stopped = report_status(handle, SERVICE_STOPPED, exit_code)
                .map_err(|error| service_error("上报 Windows 服务停止状态", error));
            service.result = result.and(stopped);
        }
    }

    pub(super) fn current_session_id() -> Result<u32, String> {
        let mut session_id = 0u32;
        unsafe {
            windows::Win32::System::RemoteDesktop::ProcessIdToSessionId(
                windows::Win32::System::Threading::GetCurrentProcessId(),
                &mut session_id,
            )
        }
        .map_err(|error| format!("查询当前 Windows 会话失败（{error}）"))?;
        Ok(session_id)
    }

    fn active_console_session_id() -> Option<u32> {
        let session_id =
            unsafe { windows::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId() };
        if session_id == u32::MAX || session_id == 0 {
            None
        } else {
            Some(session_id)
        }
    }

    struct WorkerProcess {
        handle: HANDLE,
    }

    impl Drop for WorkerProcess {
        fn drop(&mut self) {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }

    fn launch_user_session_worker(
        session_id: u32,
        config_path: Option<&Path>,
    ) -> Result<WorkerProcess, String> {
        use std::ffi::OsString;
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            DuplicateTokenEx, SecurityImpersonation, TOKEN_ALL_ACCESS, TokenPrimary,
        };
        use windows::Win32::System::Environment::{
            CreateEnvironmentBlock, DestroyEnvironmentBlock,
        };
        use windows::Win32::System::RemoteDesktop::WTSQueryUserToken;
        use windows::Win32::System::Threading::{
            CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, PROCESS_INFORMATION, STARTUPINFOW,
        };

        let exe = std::env::current_exe()
            .map_err(|error| format!("获取服务可执行文件路径失败（{error}）"))?;
        let file_name = exe
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let is_tauri_host = file_name.contains("telekin-windows-host");
        let mut args: Vec<OsString> = Vec::new();
        if is_tauri_host {
            args.push(OsString::from("--service-worker"));
        } else if let Some(path) = config_path {
            args.push(OsString::from("--config"));
            args.push(path.as_os_str().to_os_string());
        }
        let mut command = quote_command_line_piece(&exe);
        for arg in &args {
            command.push(' ');
            command.push_str(&quote_command_line_piece(Path::new(arg)));
        }
        let mut command_wide: Vec<u16> = command.encode_utf16().chain([0]).collect();
        let mut desktop: Vec<u16> = "winsta0\\default\0".encode_utf16().collect();

        let mut raw_token = HANDLE::default();
        unsafe { WTSQueryUserToken(session_id, &mut raw_token) }
            .map_err(|error| format!("查询会话 {session_id} 用户令牌失败（{error}）"))?;
        let mut primary_token = HANDLE::default();
        let duplicate = unsafe {
            DuplicateTokenEx(
                raw_token,
                TOKEN_ALL_ACCESS,
                None,
                SecurityImpersonation,
                TokenPrimary,
                &mut primary_token,
            )
        };
        let _ = unsafe { CloseHandle(raw_token) };
        duplicate.map_err(|error| format!("复制用户会话令牌失败（{error}）"))?;

        let mut env_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let env_ok =
            unsafe { CreateEnvironmentBlock(&mut env_ptr, primary_token, false) }.is_ok();
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: windows::core::PWSTR(desktop.as_mut_ptr()),
            ..Default::default()
        };
        let mut process_info = PROCESS_INFORMATION::default();
        let created = unsafe {
            CreateProcessAsUserW(
                primary_token,
                windows::core::PCWSTR::null(),
                windows::core::PWSTR(command_wide.as_mut_ptr()),
                None,
                None,
                false,
                CREATE_UNICODE_ENVIRONMENT,
                if env_ok { Some(env_ptr) } else { None },
                windows::core::PCWSTR::null(),
                &startup,
                &mut process_info,
            )
        };
        if env_ok && !env_ptr.is_null() {
            let _ = unsafe { DestroyEnvironmentBlock(env_ptr) };
        }
        let _ = unsafe { CloseHandle(primary_token) };
        created.map_err(|error| format!("在用户会话 {session_id} 启动被控端失败（{error}）"))?;
        let _ = unsafe { CloseHandle(process_info.hThread) };
        Ok(WorkerProcess {
            handle: process_info.hProcess,
        })
    }

    fn quote_command_line_piece(path: &Path) -> String {
        let mut out = String::from("\"");
        let mut slashes = 0usize;
        for ch in path.to_string_lossy().chars() {
            if ch == '\\' {
                slashes += 1;
                continue;
            }
            if ch == '"' {
                slashes = slashes * 2 + 1;
            }
            out.extend(std::iter::repeat_n('\\', slashes));
            out.push(ch);
            slashes = 0;
        }
        out.extend(std::iter::repeat_n('\\', slashes * 2));
        out.push('"');
        out
    }

    pub(super) fn run_service_host_session(
        config_path: Option<&Path>,
        shutdown: watch::Receiver<bool>,
    ) -> Result<(), String> {
        use windows::Win32::Foundation::WAIT_TIMEOUT;
        use windows::Win32::System::Threading::{TerminateProcess, WaitForSingleObject};

        if current_session_id()? != 0 {
            return run_embedded_host_in_process(config_path, shutdown);
        }
        loop {
            if *shutdown.borrow() {
                return Ok(());
            }
            let Some(session_id) = active_console_session_id() else {
                std::thread::sleep(std::time::Duration::from_secs(2));
                continue;
            };
            let worker = match launch_user_session_worker(session_id, config_path) {
                Ok(worker) => worker,
                Err(error) => {
                    tracing::warn!(%error, session_id, "启动用户会话被控端失败，稍后重试");
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    continue;
                }
            };
            tracing::info!(session_id, "已在用户会话启动被控端 worker");
            loop {
                if *shutdown.borrow() {
                    let _ = unsafe { TerminateProcess(worker.handle, 0) };
                    let _ = unsafe { WaitForSingleObject(worker.handle, 3_000) };
                    return Ok(());
                }
                let wait = unsafe { WaitForSingleObject(worker.handle, 500) };
                if wait != WAIT_TIMEOUT {
                    tracing::info!(session_id, "用户会话被控端 worker 已退出");
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    }

    fn run_embedded_host_in_process(
        config_path: Option<&Path>,
        shutdown: watch::Receiver<bool>,
    ) -> Result<(), String> {
        use crate::capture::enumerate_monitors;
        use crate::encoder::probe_encoder;
        use crate::signaling::{HostRunOptions, run_host_agent};

        crate::capture::enable_dpi_awareness();
        let config = load_windows_service_config(config_path)?;
        let monitors = enumerate_monitors(config.test_pattern);
        let encoder = probe_encoder(&config.ffmpeg_path, config.encoder)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|error| format!("创建 Windows 被控服务运行时失败（{error}）"))?;
        let options = HostRunOptions {
            shutdown,
            commands: None,
            on_status: std::sync::Arc::new(|_| {}),
            on_prompt: None,
        };
        runtime.block_on(run_host_agent(config, monitors, encoder, options));
        Ok(())
    }

    pub(super) fn run_windows_service_dispatcher<F>(runner: F) -> Result<(), String>
    where
        F: FnOnce(watch::Receiver<bool>) + Send + 'static,
    {
        let mut context = service_context();
        if context.is_some() {
            return Err("Windows 服务调度器已启动".into());
        }
        let (shutdown, _) = watch::channel(false);
        *context = Some(ServiceContext {
            runner: Some(Box::new(runner)),
            shutdown,
            status_handle: 0,
            result: Ok(()),
        });
        drop(context);

        let mut name = wide(SERVICE_NAME);
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR(name.as_mut_ptr()),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW::default(),
        ];
        let dispatcher = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
        let result = service_context()
            .take()
            .map_or(Ok(()), |service| service.result);
        dispatcher.map_err(|error| {
            if error.code() == ERROR_FAILED_SERVICE_CONTROLLER_CONNECT.to_hresult() {
                "请通过 Windows 服务管理器启动 TelekinHostService，service run 由服务管理器调用"
                    .into()
            } else {
                service_error("启动 Windows 服务调度器", error)
            }
        })?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn rejects_non_file_service_executable_before_opening_scm() {
        let error = install_windows_service_for_exe(&std::env::temp_dir(), None).unwrap_err();
        assert!(error.contains("Windows 服务程序不存在或不是文件"));
    }

    #[test]
    fn formats_service_command_line() {
        let exe = Path::new(r"C:\Program Files\Telekin\telekin-host.exe");
        assert_eq!(
            format_service_command_line(exe, None),
            r#""C:\Program Files\Telekin\telekin-host.exe" service run"#
        );
        assert_eq!(
            format_service_command_line(exe, Some(Path::new(r"D:\Telekin 配置\host.toml"))),
            r#""C:\Program Files\Telekin\telekin-host.exe" service run --config "D:\Telekin 配置\host.toml""#,
        );
        assert_eq!(
            format_service_command_line(exe, Some(Path::new(r"D:\Telekin\"))),
            r#""C:\Program Files\Telekin\telekin-host.exe" service run --config "D:\Telekin\\""#,
        );
    }

    #[test]
    fn service_status_and_sas_guard_follow_process_privilege() {
        let user = status_snapshot(true, true, PrivilegeLevel::StandardUser, "运行中".into());
        assert!(user.installed && user.running && !user.can_send_sas);
        assert!(
            sas_as_user(user.privilege_level)
                .unwrap_err()
                .contains("telekin-host service install")
        );
        let admin = status_snapshot(true, false, PrivilegeLevel::ElevatedAdmin, String::new());
        assert!(!admin.can_send_sas);
        assert!(sas_as_user(admin.privilege_level).unwrap());
        let system = status_snapshot(true, true, PrivilegeLevel::SystemService, String::new());
        assert!(system.can_send_sas);
        assert!(!sas_as_user(system.privilege_level).unwrap());
    }
}
