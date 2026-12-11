//! 主机统一管理键鼠、剪贴板、观测和控制权，传输层只负责转交请求和回执。

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use telekin_protocol::{
    AgentAction, AgentActionOutcome, AgentActionRequest, AgentActionStatus, AgentErrorCode,
    AgentPoint, ControlOwnershipMode, ControlOwnershipState, MonitorInfo, MouseButtonKind,
    ObservationSnapshotMeta, action_requires_observation, validate_agent_request,
    validate_point_in_bounds,
};

use crate::capture::{CapturedFrame, create_frame_source, enumerate_monitors};
use crate::clipboard::ClipboardBridge;
use crate::input::{InputBackend, InputInjector, map_web_code_to_win_key};

const OBSERVATION_LIMIT: usize = 16;
const COMPLETED_REQUEST_LIMIT: usize = 64;
#[cfg(windows)]
const CF_UNICODETEXT: u32 = 13;

/// 记录有界的主体与请求标识、动作类型、纪元和状态。
pub trait ActionAuditSink: Send + Sync {
    fn record(&self, actor: &str, request_id: &str, action_kind: &str, epoch: u64, status: &str);
}

/// 在取得控制器互斥锁前通知正在执行的拖拽释放按键。
#[derive(Clone, Default)]
pub struct HumanTakeoverSignal(Arc<AtomicBool>);

impl HumanTakeoverSignal {
    /// 先请求中断，再调用 `DesktopController::request_human_takeover` 完成接管。
    pub fn request(&self) {
        self.0.store(true, Ordering::Release);
    }

    fn pending(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// 与传输无关的桌面控制权威入口。共享实例由调用方串行访问。
pub struct DesktopController {
    input: InputInjector,
    clipboard: ClipboardBridge,
    ownership: ControlOwnershipState,
    takeover_signal: HumanTakeoverSignal,
    topology_generation: u64,
    next_observation_id: u64,
    observations: HashMap<u64, ObservationSnapshotMeta>,
    observation_monitors: VecDeque<(u64, MonitorInfo)>,
    completed_requests: HashMap<String, AgentActionOutcome>,
    completed_order: VecDeque<String>,
    audit_sink: Option<Arc<dyn ActionAuditSink>>,
    disable_input: bool,
    clipboard_enabled: bool,
    test_pattern: bool,
}

impl DesktopController {
    /// 创建控制器，剪贴板访问由宿主显式启用。
    pub fn new(active_monitor: MonitorInfo, disable_input: bool) -> Self {
        Self::new_with_options(active_monitor, disable_input, false, false)
    }

    /// 用宿主配置选择剪贴板权限和合成画面源。
    pub fn new_with_options(
        active_monitor: MonitorInfo,
        disable_input: bool,
        clipboard_enabled: bool,
        test_pattern: bool,
    ) -> Self {
        Self::from_input(
            InputInjector::new(active_monitor, disable_input),
            clipboard_enabled,
            test_pattern,
        )
    }

    /// 注入可替换的键鼠后端，便于验证事件序列和部分注入。
    pub fn with_input_backend(
        active_monitor: MonitorInfo,
        disable_input: bool,
        backend: Box<dyn InputBackend>,
    ) -> Self {
        Self::from_input(
            InputInjector::with_backend(active_monitor, disable_input, backend),
            false,
            false,
        )
    }

    /// 为控制器配置接收脱敏事件的审计回调。
    pub fn with_audit_sink(mut self, sink: Arc<dyn ActionAuditSink>) -> Self {
        self.audit_sink = Some(sink);
        self
    }

    fn from_input(input: InputInjector, clipboard_enabled: bool, test_pattern: bool) -> Self {
        let disable_input = input.is_disabled();
        Self {
            input,
            clipboard: ClipboardBridge::new(clipboard_enabled && !disable_input),
            ownership: ControlOwnershipState::default(),
            takeover_signal: HumanTakeoverSignal::default(),
            topology_generation: 1,
            next_observation_id: 1,
            observations: HashMap::new(),
            observation_monitors: VecDeque::new(),
            completed_requests: HashMap::new(),
            completed_order: VecDeque::new(),
            audit_sink: None,
            disable_input,
            clipboard_enabled,
            test_pattern,
        }
    }

    /// 返回可由广播方发布的权威状态快照。
    pub fn ownership_state(&self) -> ControlOwnershipState {
        self.ownership.clone()
    }

    /// 更新活动显示器。身份或矩形变化时使旧观测失效。
    pub fn set_active_monitor(&mut self, monitor: MonitorInfo) {
        let previous = self.input.active_monitor();
        if (
            previous.index,
            &previous.name,
            previous.left,
            previous.top,
            previous.width,
            previous.height,
        ) != (
            monitor.index,
            &monitor.name,
            monitor.left,
            monitor.top,
            monitor.width,
            monitor.height,
        ) {
            self.invalidate_observations();
        }
        self.input.set_active_monitor(monitor);
    }

    /// 获取可在等待控制器时请求中断的句柄。
    pub fn human_takeover_signal(&self) -> HumanTakeoverSignal {
        self.takeover_signal.clone()
    }

    /// 立即撤销 Agent 控制权并释放仍按下的键鼠，再发布新的纪元。
    pub fn request_human_takeover(&mut self, actor: Option<String>) -> ControlOwnershipState {
        self.ownership.epoch = self.ownership.epoch.saturating_add(1);
        self.ownership.mode = ControlOwnershipMode::Human;
        self.ownership.agent_paused = true;
        self.ownership.active_actor = actor;
        self.input.release_all();
        self.takeover_signal.0.store(false, Ordering::Release);
        self.audit("", "takeover", "applied");
        self.ownership_state()
    }

    /// 向宿主指定的 Agent 授权，清理上一控制方遗留的按下状态。
    pub fn grant_agent_control(&mut self, actor: String) -> ControlOwnershipState {
        self.input.release_all();
        self.ownership.epoch = self.ownership.epoch.saturating_add(1);
        self.ownership.mode = ControlOwnershipMode::Agent;
        self.ownership.agent_paused = false;
        self.ownership.active_actor = Some(actor);
        self.ownership_state()
    }

    /// 保存观测图像尺寸及对应物理显示器，按采集顺序淘汰较旧的记录。
    pub fn record_observation(
        &mut self,
        monitor: &MonitorInfo,
        width: u32,
        height: u32,
    ) -> ObservationSnapshotMeta {
        let observation_id = self.next_observation_id;
        self.next_observation_id = observation_id.checked_add(1).expect("观测编号耗尽");
        let meta = ObservationSnapshotMeta {
            observation_id,
            topology_generation: self.topology_generation,
            monitor_index: monitor.index,
            left: monitor.left,
            top: monitor.top,
            width,
            height,
            captured_at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_millis() as u64),
        };
        self.observations.insert(observation_id, meta.clone());
        self.observation_monitors
            .push_back((observation_id, monitor.clone()));
        if self.observation_monitors.len() > OBSERVATION_LIMIT
            && let Some((oldest, _)) = self.observation_monitors.pop_front()
        {
            self.observations.remove(&oldest);
        }
        meta
    }

    /// 清除所有观测并递增拓扑版本，使迟到的坐标动作无法使用旧显示布局。
    pub fn invalidate_observations(&mut self) {
        self.topology_generation = self.topology_generation.saturating_add(1);
        self.observations.clear();
        self.observation_monitors.clear();
    }

    /// 为嵌入式使用者返回观测元数据和 BGRA 帧。调用方负责传输或编码像素。
    pub fn capture_observation(
        &mut self,
        monitor_index: u32,
    ) -> Result<(ObservationSnapshotMeta, CapturedFrame), AgentErrorCode> {
        let monitor = enumerate_monitors(self.test_pattern)
            .into_iter()
            .find(|monitor| monitor.index == monitor_index)
            .ok_or(AgentErrorCode::CaptureUnavailable)?;
        let frame = create_frame_source(&monitor, self.test_pattern)
            .and_then(|mut source| source.capture_frame())
            .map_err(|_| AgentErrorCode::CaptureUnavailable)?;
        if frame.width == 0 || frame.height == 0 {
            return Err(AgentErrorCode::CaptureUnavailable);
        }
        let meta = self.record_observation(&monitor, frame.width, frame.height);
        Ok((meta, frame))
    }

    fn human_input(&mut self) -> Option<&mut InputInjector> {
        (self.ownership.mode == ControlOwnershipMode::Human).then_some(&mut self.input)
    }

    /// 在人类持有控制权时转发归一化指针位置。
    pub fn human_move_mouse(&mut self, x: f64, y: f64) {
        if let Some(input) = self.human_input() {
            input.move_mouse(x, y);
        }
    }

    /// 在人类持有控制权时转发带亚像素余量的相对位移。
    pub fn human_move_mouse_relative(&mut self, dx: f64, dy: f64) {
        if let Some(input) = self.human_input() {
            input.move_mouse_relative(dx, dy);
        }
    }

    /// 在人类持有控制权时转发鼠标按键及可选目标位置。
    pub fn human_mouse_button(
        &mut self,
        button: MouseButtonKind,
        pressed: bool,
        x: Option<f64>,
        y: Option<f64>,
    ) {
        if let Some(input) = self.human_input() {
            input.mouse_button(button, pressed, x, y);
        }
    }

    /// 在人类持有控制权时转发滚动量。
    pub fn human_mouse_wheel(&mut self, dx: f64, dy: f64) {
        if let Some(input) = self.human_input() {
            input.mouse_wheel(dx, dy);
        }
    }

    /// 在人类持有控制权时转发物理按键。
    pub fn human_key_event(&mut self, code: &str, pressed: bool) {
        if let Some(input) = self.human_input() {
            input.key_event(code, pressed);
        }
    }

    /// 在人类持有控制权时执行组合键。
    pub fn human_shortcut(&mut self, codes: &[String]) {
        if let Some(input) = self.human_input() {
            input.shortcut(codes);
        }
    }

    /// 在人类持有控制权时注入 Unicode 文本。
    pub fn human_type_unicode(&mut self, text: &str) {
        if let Some(input) = self.human_input() {
            input.type_unicode_text(text);
        }
    }

    /// 在人类持有控制权时同步锁定键。
    pub fn human_sync_lock_keys(&mut self, caps: bool, num: bool, scroll: bool) {
        if let Some(input) = self.human_input() {
            input.sync_lock_keys(caps, num, scroll);
        }
    }

    /// 人类失焦时仅释放人类持有的输入。
    pub fn human_release_all(&mut self) {
        if self.ownership.mode == ControlOwnershipMode::Human {
            self.release_all();
        }
    }

    /// 宿主清理入口，释放当前控制方的输入。
    pub fn release_all(&mut self) {
        self.input.release_all();
    }

    /// 将人类控制端的剪贴板变更交给统一的权限和回环管理。
    pub fn human_clipboard_sync(&mut self, text: &str) -> Result<bool, String> {
        if self.ownership.mode == ControlOwnershipMode::Human {
            return self.clipboard.apply_remote_text(text);
        }
        Ok(false)
    }

    /// 轮询可同步给人类控制端的剪贴板变化，与 Agent 写入串行执行。
    pub(crate) fn poll_human_clipboard(&self) -> Option<(u64, String)> {
        if self.ownership.mode == ControlOwnershipMode::Human {
            return self.clipboard.poll_local_change();
        }
        None
    }

    /// 按协议、幂等键、所有权和观测顺序校验，并记录新的请求回执。
    pub fn execute_agent_request(&mut self, request: &AgentActionRequest) -> AgentActionOutcome {
        let mut outcome = AgentActionOutcome {
            request_id: request.request_id.clone(),
            status: AgentActionStatus::Injected,
            control_epoch: self.ownership.epoch,
            error_code: None,
            message: String::new(),
            events_accepted: 0,
            clipboard_text: None,
            observation: None,
        };
        let kind = action_kind(&request.action);
        if let Err((_, message)) = validate_agent_request(request) {
            reject(&mut outcome, AgentErrorCode::InvalidAction, message);
            self.audit(&request.request_id, kind, status_name(outcome.status));
            return outcome;
        }
        if let Some(cached) = self.completed_requests.get(&request.request_id) {
            if cached.clipboard_text.is_some() && cached.control_epoch != self.ownership.epoch {
                reject(
                    &mut outcome,
                    AgentErrorCode::OwnershipChanged,
                    "剪贴板回执属于已结束的控制纪元",
                );
                self.audit(&request.request_id, kind, status_name(outcome.status));
                return outcome;
            }
            return cached.clone();
        }
        match self.validate_action(request) {
            Err((code, message)) => reject(&mut outcome, code, message),
            Ok(_) if self.disable_input => {
                outcome.status = AgentActionStatus::DryRun;
                outcome.message = "已验证动作（--disable-input）".into();
            }
            Ok(target) => self.execute_action(&request.action, target, &mut outcome),
        }
        self.audit(&request.request_id, kind, status_name(outcome.status));
        self.completed_requests
            .insert(request.request_id.clone(), outcome.clone());
        self.completed_order.push_back(request.request_id.clone());
        if self.completed_order.len() > COMPLETED_REQUEST_LIMIT
            && let Some(oldest) = self.completed_order.pop_front()
        {
            self.completed_requests.remove(&oldest);
        }
        outcome
    }

    /// 验证权限、键码和观测图上的全部坐标，返回执行所需的显示器和图像尺寸。
    fn validate_action(
        &self,
        request: &AgentActionRequest,
    ) -> Result<Option<ObservationTarget>, (AgentErrorCode, &'static str)> {
        if request
            .expected_control_epoch
            .is_some_and(|expected| expected != self.ownership.epoch)
            || (!matches!(request.action, AgentAction::ScreenshotObserve { .. })
                && (self.ownership.mode != ControlOwnershipMode::Agent
                    || self.ownership.agent_paused
                    || self.takeover_signal.pending()))
        {
            return Err((AgentErrorCode::OwnershipChanged, "Agent 控制权已变更或暂停"));
        }
        if matches!(
            request.action,
            AgentAction::ClipboardRead | AgentAction::ClipboardWrite { .. }
        ) && !self.clipboard_enabled
        {
            return Err((AgentErrorCode::PermissionDenied, "宿主未启用剪贴板访问"));
        }
        let supported = |code: &str| map_web_code_to_win_key(code).is_some();
        match &request.action {
            AgentAction::KeyPress { code } if !supported(code) => {
                return Err((AgentErrorCode::InvalidAction, "未知物理键码"));
            }
            AgentAction::ClipboardWrite { text } if text.contains('\0') => {
                return Err((AgentErrorCode::InvalidAction, "剪贴板文本包含空字符"));
            }
            AgentAction::Shortcut { codes } if !codes.iter().all(|code| supported(code)) => {
                return Err((AgentErrorCode::InvalidAction, "组合键包含未知物理键码"));
            }
            _ => {}
        }
        if !action_requires_observation(&request.action) {
            return Ok(None);
        }
        let stale = (AgentErrorCode::StaleObservation, "观测已失效或缺失");
        let meta = request
            .observation_id
            .and_then(|id| self.observations.get(&id))
            .filter(|meta| {
                meta.topology_generation == self.topology_generation
                    && meta.width != 0
                    && meta.height != 0
            })
            .ok_or(stale)?;
        let points: &[AgentPoint] = match &request.action {
            AgentAction::Move { at }
            | AgentAction::Click { at, .. }
            | AgentAction::DoubleClick { at, .. }
            | AgentAction::Scroll { at, .. } => std::slice::from_ref(at),
            AgentAction::Drag { from, to, .. } => &[*from, *to],
            _ => unreachable!("坐标动作缺少校验分支"),
        };
        for &point in points {
            validate_point_in_bounds(point, meta.width, meta.height)
                .map_err(|_| (AgentErrorCode::OutOfBoundsTarget, "目标超出观测图像范围"))?;
        }
        let (_, monitor) = self
            .observation_monitors
            .iter()
            .find(|(id, _)| *id == meta.observation_id)
            .ok_or(stale)?;
        Ok(Some(ObservationTarget {
            monitor: monitor.clone(),
            width: meta.width,
            height: meta.height,
        }))
    }

    /// 分发已验证动作。坐标动作使用观测对应的物理屏幕，并还原人类流使用的活动屏幕。
    fn execute_action(
        &mut self,
        action: &AgentAction,
        target: Option<ObservationTarget>,
        outcome: &mut AgentActionOutcome,
    ) {
        match action {
            AgentAction::ScreenshotObserve { monitor_index } => {
                match self.capture_observation(*monitor_index) {
                    Ok((meta, _)) => {
                        outcome.status = AgentActionStatus::Observed;
                        outcome.observation = Some(meta);
                    }
                    Err(code) => reject(outcome, code, "无法获取指定显示器的观测"),
                }
                return;
            }
            AgentAction::ClipboardRead => {
                match read_clipboard_text() {
                    Ok(text) => outcome.clipboard_text = text,
                    Err(code) => reject(outcome, code, "无法读取主机剪贴板"),
                }
                return;
            }
            AgentAction::ClipboardWrite { text } => {
                if let Err(code) = write_clipboard_text(&self.clipboard, text) {
                    reject(outcome, code, "无法写入主机剪贴板");
                }
                return;
            }
            _ => {}
        }
        let failures = self.input.failed_events();
        let count = if let Some(target) = target {
            let previous = self.input.active_monitor().clone();
            self.input.set_active_monitor(target.monitor);
            let count = self.execute_pointer_action(action, target.width, target.height);
            self.input.set_active_monitor(previous);
            count
        } else {
            match action {
                AgentAction::TypeText { text } => self.input.type_unicode_text(text),
                AgentAction::KeyPress { code } => self.input.tap_key(code),
                AgentAction::Shortcut { codes } => self.input.shortcut(codes),
                AgentAction::SyncLockKeys {
                    caps_lock,
                    num_lock,
                    scroll_lock,
                } => self
                    .input
                    .sync_lock_keys(*caps_lock, *num_lock, *scroll_lock),
                AgentAction::ReleaseAll => self.input.release_all(),
                _ => unreachable!("动作缺少分发分支"),
            }
        };
        outcome.events_accepted = count;
        if matches!(action, AgentAction::Drag { .. }) && self.takeover_signal.pending() {
            reject(
                outcome,
                AgentErrorCode::OwnershipChanged,
                "拖拽已被人类接管中断",
            );
            outcome.status = AgentActionStatus::Interrupted;
        } else if self.input.failed_events() != failures {
            reject(
                outcome,
                AgentErrorCode::InjectionFailed,
                "系统拒绝了输入事件",
            );
            if count != 0 {
                outcome.status = AgentActionStatus::PartiallyInjected;
            }
        }
    }

    fn execute_pointer_action(&mut self, action: &AgentAction, width: u32, height: u32) -> u32 {
        match *action {
            AgentAction::Move { at } => self.input.move_at_pixel(at.x, at.y, width, height),
            AgentAction::Click { at, button } => self
                .input
                .send_input_click_at_pixel(at.x, at.y, width, height, button),
            AgentAction::DoubleClick { at, button } => {
                self.input.double_click(at.x, at.y, width, height, button)
            }
            AgentAction::Scroll {
                at,
                delta_x,
                delta_y,
            } => self
                .input
                .scroll_at_pixel((at.x, at.y), (width, height), delta_x, delta_y),
            AgentAction::Drag {
                from,
                to,
                button,
                duration_ms,
            } => self.drag(
                from,
                to,
                button,
                Duration::from_millis(u64::from(duration_ms)),
                (width, height),
            ),
            _ => unreachable!("坐标动作缺少分发分支"),
        }
    }

    /// 将拖拽分为约 16 毫秒一段，固定步数上限，移动失败时也尝试释放按键。
    fn drag(
        &mut self,
        from: AgentPoint,
        to: AgentPoint,
        button: MouseButtonKind,
        duration: Duration,
        dimensions: (u32, u32),
    ) -> u32 {
        let (width, height) = dimensions;
        let mut count = self.input.move_at_pixel(from.x, from.y, width, height);
        if count == 0 {
            return 0;
        }
        if self.takeover_signal.pending() {
            return count;
        }
        let down = self.input.mouse_button(button, true, None, None);
        if down == 0 {
            return count;
        }
        count += down;
        let steps = (duration.as_millis() as u32).div_ceil(16).clamp(1, 125);
        let start = Instant::now();
        for step in 1..=steps {
            let deadline = start + duration * step / steps;
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
            if self.takeover_signal.pending() {
                break;
            }
            let fraction = f64::from(step) / f64::from(steps);
            let x = (f64::from(from.x) + (f64::from(to.x) - f64::from(from.x)) * fraction).round()
                as i32;
            let y = (f64::from(from.y) + (f64::from(to.y) - f64::from(from.y)) * fraction).round()
                as i32;
            let moved = self.input.move_at_pixel(x, y, width, height);
            count += moved;
            if moved == 0 {
                break;
            }
        }
        count + self.input.mouse_button(button, false, None, None)
    }

    fn audit(&self, request_id: &str, kind: &str, status: &str) {
        if let Some(sink) = &self.audit_sink {
            let actor = self.ownership.active_actor.as_deref().unwrap_or("");
            sink.record(
                &audit_identifier(actor),
                &audit_identifier(request_id),
                kind,
                self.ownership.epoch,
                status,
            );
        }
    }
}

struct ObservationTarget {
    monitor: MonitorInfo,
    width: u32,
    height: u32,
}

/// 标识符可能来自外部调用，限制长度并过滤控制字符以保持审计事件结构。
fn audit_identifier(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_control())
        .take(128)
        .collect()
}

fn reject(outcome: &mut AgentActionOutcome, code: AgentErrorCode, message: impl Into<String>) {
    outcome.status = AgentActionStatus::Rejected;
    outcome.error_code = Some(code);
    outcome.message = message.into();
}

fn action_kind(action: &AgentAction) -> &'static str {
    match action {
        AgentAction::ScreenshotObserve { .. } => "screenshot_observe",
        AgentAction::Move { .. } => "move",
        AgentAction::Click { .. } => "click",
        AgentAction::DoubleClick { .. } => "double_click",
        AgentAction::Drag { .. } => "drag",
        AgentAction::Scroll { .. } => "scroll",
        AgentAction::TypeText { .. } => "type_text",
        AgentAction::KeyPress { .. } => "key_press",
        AgentAction::Shortcut { .. } => "shortcut",
        AgentAction::SyncLockKeys { .. } => "sync_lock_keys",
        AgentAction::ClipboardRead => "clipboard_read",
        AgentAction::ClipboardWrite { .. } => "clipboard_write",
        AgentAction::ReleaseAll => "release_all",
    }
}

fn status_name(status: AgentActionStatus) -> &'static str {
    match status {
        AgentActionStatus::Observed => "observed",
        AgentActionStatus::Injected => "injected",
        AgentActionStatus::DryRun => "dry_run",
        AgentActionStatus::Rejected => "rejected",
        AgentActionStatus::Interrupted => "interrupted",
        AgentActionStatus::PartiallyInjected => "partially_injected",
    }
}

/// 读取当前剪贴板文本，避免把轮询序号或回环去重状态误用为读取权限。
#[cfg(windows)]
fn read_clipboard_text() -> Result<Option<String>, AgentErrorCode> {
    use windows::Win32::Foundation::{HGLOBAL, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    struct OpenClipboardGuard;
    impl Drop for OpenClipboardGuard {
        fn drop(&mut self) {
            let _ = unsafe { CloseClipboard() };
        }
    }

    let failed = AgentErrorCode::InjectionFailed;
    unsafe { OpenClipboard(HWND::default()) }.map_err(|_| failed)?;
    let _guard = OpenClipboardGuard;
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) }.is_err() {
        return Ok(None);
    }
    let memory = HGLOBAL(
        unsafe { GetClipboardData(CF_UNICODETEXT) }
            .map_err(|_| failed)?
            .0,
    );
    let size = unsafe { GlobalSize(memory) } / size_of::<u16>();
    let size = size.min(crate::clipboard::MAX_CLIPBOARD_BYTES / size_of::<u16>());
    let data = unsafe { GlobalLock(memory) }.cast::<u16>();
    if data.is_null() {
        return Err(failed);
    }
    // 长度同时受分配大小与宿主剪贴板上限约束。
    let units = unsafe { std::slice::from_raw_parts(data, size) };
    let end = units.iter().position(|&unit| unit == 0);
    let result = end.map(|end| String::from_utf16_lossy(&units[..end]));
    let _ = unsafe { GlobalUnlock(memory) };
    result.map(Some).ok_or(failed)
}

#[cfg(not(windows))]
fn read_clipboard_text() -> Result<Option<String>, AgentErrorCode> {
    Err(AgentErrorCode::UnsupportedPlatform)
}

/// Win32 的 `EmptyClipboard` 和 `SetClipboardData` 需要非空剪贴板所有者窗口。
#[cfg(windows)]
fn write_clipboard_text(bridge: &ClipboardBridge, text: &str) -> Result<(), AgentErrorCode> {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HINSTANCE, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, HMENU, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
    };
    use windows::core::{PCWSTR, w};

    struct ClipboardOwner(HWND);
    impl Drop for ClipboardOwner {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    struct PendingText(HGLOBAL);
    impl Drop for PendingText {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                let _ = unsafe { GlobalFree(self.0) };
            }
        }
    }

    let failed = AgentErrorCode::InjectionFailed;
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let mut memory = PendingText(
        unsafe { GlobalAlloc(GMEM_MOVEABLE, wide.len() * size_of::<u16>()) }.map_err(|_| failed)?,
    );
    let target = unsafe { GlobalLock(memory.0) }.cast::<u16>();
    if target.is_null() {
        return Err(failed);
    }
    unsafe {
        std::ptr::copy_nonoverlapping(wide.as_ptr(), target, wide.len());
        let _ = GlobalUnlock(memory.0);
    }
    let owner = ClipboardOwner(
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                HMENU::default(),
                HINSTANCE::default(),
                None,
            )
        }
        .map_err(|_| failed)?,
    );
    unsafe { OpenClipboard(owner.0) }.map_err(|_| failed)?;
    let result = unsafe {
        EmptyClipboard().and_then(|()| SetClipboardData(CF_UNICODETEXT, HANDLE(memory.0.0)))
    };
    if result.is_ok() {
        // 成功后由系统拥有这个内存句柄。
        memory.0 = HGLOBAL::default();
    }
    let _ = unsafe { CloseClipboard() };
    result.map_err(|_| failed)?;
    // 消化此次变更的序号，保持与人类同步共用的去重状态。
    let _ = bridge.poll_local_change();
    Ok(())
}

#[cfg(not(windows))]
fn write_clipboard_text(_bridge: &ClipboardBridge, _text: &str) -> Result<(), AgentErrorCode> {
    Err(AgentErrorCode::UnsupportedPlatform)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::InputEvent;
    use std::sync::Mutex;

    fn monitor() -> MonitorInfo {
        MonitorInfo {
            index: 1,
            name: "Secondary".into(),
            left: -1920,
            top: -1080,
            width: 1920,
            height: 1080,
            primary: false,
        }
    }

    fn request(request_id: &str, action: AgentAction) -> AgentActionRequest {
        AgentActionRequest {
            request_id: request_id.into(),
            expected_control_epoch: None,
            observation_id: None,
            action,
        }
    }

    fn click(
        request_id: &str,
        meta: &ObservationSnapshotMeta,
        x: i32,
        y: i32,
    ) -> AgentActionRequest {
        let mut request = request(
            request_id,
            AgentAction::Click {
                at: AgentPoint { x, y },
                button: MouseButtonKind::Left,
            },
        );
        request.observation_id = Some(meta.observation_id);
        request
    }

    fn agent_dry_run() -> DesktopController {
        let mut controller =
            DesktopController::with_input_backend(monitor(), true, Box::new(NoInput));
        controller.grant_agent_control("agent".into());
        controller
    }

    struct NoInput;

    impl InputBackend for NoInput {
        fn send(&mut self, event: InputEvent) -> u32 {
            panic!("unexpected input: {event:?}");
        }

        fn virtual_desktop_bounds(&self) -> Option<crate::input::VirtualDesktopBounds> {
            panic!("unexpected desktop query");
        }

        fn lock_key_states(&self) -> Option<(bool, bool, bool)> {
            panic!("unexpected lock key query");
        }
    }

    #[test]
    fn invalid_protocol_shape_is_rejected_before_ownership() {
        let mut controller = DesktopController::new(monitor(), true);
        let invalid = request(
            "invalid",
            AgentAction::TypeText {
                text: String::new(),
            },
        );
        let outcome = controller.execute_agent_request(&invalid);
        assert_eq!(outcome.status, AgentActionStatus::Rejected);
        assert_eq!(outcome.error_code, Some(AgentErrorCode::InvalidAction));
        assert_eq!(outcome.events_accepted, 0);
    }

    #[test]
    fn rejects_non_owner_and_mismatched_epoch() {
        let mut controller = DesktopController::new(monitor(), true);
        let current = controller.ownership_state();
        let mut old = request("human-owned", AgentAction::ReleaseAll);
        old.expected_control_epoch = Some(current.epoch);
        assert_eq!(
            controller.execute_agent_request(&old).error_code,
            Some(AgentErrorCode::OwnershipChanged)
        );
        controller.grant_agent_control("agent".into());
        old.request_id = "old-epoch".into();
        assert_eq!(
            controller.execute_agent_request(&old).error_code,
            Some(AgentErrorCode::OwnershipChanged)
        );
    }

    #[test]
    fn invalidates_and_evicts_observations_in_capture_order() {
        let mut controller = agent_dry_run();
        let first = controller.record_observation(&monitor(), 960, 540);
        assert_eq!(
            (
                first.monitor_index,
                first.left,
                first.top,
                first.width,
                first.height
            ),
            (1, -1920, -1080, 960, 540)
        );
        controller.invalidate_observations();
        assert_eq!(
            controller
                .execute_agent_request(&click("invalidated", &first, 0, 0))
                .error_code,
            Some(AgentErrorCode::StaleObservation)
        );
        let next = controller.record_observation(&monitor(), 960, 540);
        assert!(next.observation_id > first.observation_id);
        assert!(next.topology_generation > first.topology_generation);
        let mut latest = next.clone();
        for _ in 0..OBSERVATION_LIMIT {
            latest = controller.record_observation(&monitor(), 960, 540);
        }
        assert_eq!(
            controller
                .execute_agent_request(&click("evicted", &next, 0, 0))
                .error_code,
            Some(AgentErrorCode::StaleObservation)
        );
        let recent = controller.execute_agent_request(&click("recent", &latest, 959, 539));
        assert_eq!(recent.status, AgentActionStatus::DryRun);
        let mut changed = monitor();
        changed.index = 0;
        controller.set_active_monitor(changed);
        assert_eq!(
            controller
                .execute_agent_request(&click("switched", &latest, 0, 0))
                .error_code,
            Some(AgentErrorCode::StaleObservation)
        );
    }

    #[test]
    fn rejects_out_of_bounds_click_and_drag_endpoint() {
        let mut controller = agent_dry_run();
        let meta = controller.record_observation(&monitor(), 960, 540);
        let click = click("edge", &meta, 960, 539);
        let mut drag = request(
            "drag-edge",
            AgentAction::Drag {
                from: AgentPoint { x: 0, y: 0 },
                to: AgentPoint { x: 10, y: -1 },
                button: MouseButtonKind::Left,
                duration_ms: 0,
            },
        );
        drag.observation_id = Some(meta.observation_id);
        for invalid in [click, drag] {
            let outcome = controller.execute_agent_request(&invalid);
            assert_eq!(outcome.status, AgentActionStatus::Rejected);
            assert_eq!(outcome.error_code, Some(AgentErrorCode::OutOfBoundsTarget));
            assert_eq!(outcome.events_accepted, 0);
        }
    }

    #[test]
    fn dry_run_has_no_input_side_effects_and_replays_until_eviction() {
        let mut controller = agent_dry_run();
        let meta = controller.record_observation(&monitor(), 960, 540);
        let click = click("click", &meta, 959, 539);
        let first = controller.execute_agent_request(&click);
        assert_eq!(first.status, AgentActionStatus::DryRun);
        assert_eq!(first.events_accepted, 0);
        assert!(first.error_code.is_none());
        controller.invalidate_observations();
        assert_eq!(controller.execute_agent_request(&click), first);
        for n in 0..COMPLETED_REQUEST_LIMIT {
            let ticket = request(
                &format!("fill-{n}"),
                AgentAction::SyncLockKeys {
                    caps_lock: true,
                    num_lock: true,
                    scroll_lock: true,
                },
            );
            assert_eq!(
                controller.execute_agent_request(&ticket).status,
                AgentActionStatus::DryRun
            );
        }
        assert_eq!(
            controller.execute_agent_request(&click).error_code,
            Some(AgentErrorCode::StaleObservation)
        );
    }

    #[test]
    fn dry_run_clipboard_and_screenshot_return_no_data() {
        let mut controller = DesktopController::new_with_options(monitor(), true, true, true);
        let shot = request(
            "observe",
            AgentAction::ScreenshotObserve { monitor_index: 0 },
        );
        let outcome = controller.execute_agent_request(&shot);
        assert_eq!(outcome.status, AgentActionStatus::DryRun);
        assert!(outcome.observation.is_none());
        controller.grant_agent_control("agent".into());
        let write = request(
            "write",
            AgentAction::ClipboardWrite {
                text: "private".into(),
            },
        );
        let read = request("read", AgentAction::ClipboardRead);
        for action in [write, read] {
            let outcome = controller.execute_agent_request(&action);
            assert_eq!(outcome.status, AgentActionStatus::DryRun);
            assert!(outcome.clipboard_text.is_none());
        }
    }

    type AuditRecord = (String, String, String, u64, String);
    #[derive(Default)]
    struct AuditLog(Mutex<Vec<AuditRecord>>);

    impl ActionAuditSink for AuditLog {
        fn record(&self, actor: &str, request_id: &str, kind: &str, epoch: u64, status: &str) {
            self.0.lock().unwrap().push((
                actor.into(),
                request_id.into(),
                kind.into(),
                epoch,
                status.into(),
            ));
        }
    }

    #[test]
    fn human_takeover_increments_epoch_and_audits_only_metadata() {
        let audit = Arc::new(AuditLog::default());
        let mut controller = agent_dry_run().with_audit_sink(audit.clone());
        let agent_epoch = controller.ownership_state().epoch;
        let first = request(
            "type",
            AgentAction::TypeText {
                text: "private payload".into(),
            },
        );
        let outcome = controller.execute_agent_request(&first);
        assert_eq!(controller.execute_agent_request(&first), outcome);
        let state = controller.request_human_takeover(Some("person\n".into()));
        assert_eq!(state.epoch, agent_epoch + 1);
        assert_eq!(state.mode, ControlOwnershipMode::Human);
        assert!(state.agent_paused);
        assert_eq!(state.active_actor.as_deref(), Some("person\n"));
        let mut stale = request("late", AgentAction::ReleaseAll);
        stale.expected_control_epoch = Some(agent_epoch);
        assert_eq!(
            controller.execute_agent_request(&stale).error_code,
            Some(AgentErrorCode::OwnershipChanged)
        );
        assert_eq!(
            *audit.0.lock().unwrap(),
            vec![
                (
                    "agent".into(),
                    "type".into(),
                    "type_text".into(),
                    agent_epoch,
                    "dry_run".into()
                ),
                (
                    "person".into(),
                    "".into(),
                    "takeover".into(),
                    state.epoch,
                    "applied".into()
                ),
                (
                    "person".into(),
                    "late".into(),
                    "release_all".into(),
                    state.epoch,
                    "rejected".into()
                ),
            ]
        );
    }

    use telekin_protocol::MouseButtonKind::Left;
    type Hook = dyn Fn(&InputEvent) -> u32 + Send;

    struct HookInput(Box<Hook>);

    impl InputBackend for HookInput {
        fn send(&mut self, event: InputEvent) -> u32 {
            (self.0)(&event)
        }
    }

    #[test]
    fn failed_click_release_is_counted_and_retried_on_takeover() {
        let history = Arc::new(Mutex::new(Vec::new()));
        let backend = HookInput(Box::new({
            let history = history.clone();
            move |event| {
                let mut history = history.lock().unwrap();
                history.push(*event);
                u32::from(history.len() != 3)
            }
        }));
        let mut controller =
            DesktopController::with_input_backend(monitor(), false, Box::new(backend));
        controller.grant_agent_control("agent".into());
        let meta = controller.record_observation(&monitor(), 960, 540);
        let outcome = controller.execute_agent_request(&click("live", &meta, 0, 0));
        assert_eq!(outcome.status, AgentActionStatus::PartiallyInjected);
        assert_eq!(outcome.error_code, Some(AgentErrorCode::InjectionFailed));
        assert_eq!(outcome.events_accepted, 2);
        controller.human_release_all();
        controller.human_mouse_button(Left, false, None, None);
        assert_eq!(history.lock().unwrap().len(), 3);
        controller.request_human_takeover(None);
        assert_eq!(
            *history.lock().unwrap(),
            vec![
                InputEvent::AbsoluteMove(0, 0),
                InputEvent::MouseButton(Left, true),
                InputEvent::MouseButton(Left, false),
                InputEvent::MouseButton(Left, false)
            ]
        );
    }

    #[test]
    fn takeover_signal_interrupts_drag_and_releases_button() {
        let signal = HumanTakeoverSignal::default();
        let signal_for_backend = signal.clone();
        let history = Arc::new(Mutex::new(Vec::new()));
        let backend = HookInput(Box::new({
            let history = history.clone();
            move |event| {
                history.lock().unwrap().push(*event);
                if *event == InputEvent::MouseButton(Left, true) {
                    signal_for_backend.request();
                }
                1
            }
        }));
        let mut controller =
            DesktopController::with_input_backend(monitor(), false, Box::new(backend));
        controller.takeover_signal = signal;
        controller.grant_agent_control("agent".into());
        let meta = controller.record_observation(&monitor(), 960, 540);
        let mut drag = request(
            "drag",
            AgentAction::Drag {
                from: AgentPoint { x: 0, y: 0 },
                to: AgentPoint { x: 500, y: 300 },
                button: Left,
                duration_ms: 0,
            },
        );
        drag.observation_id = Some(meta.observation_id);
        let outcome = controller.execute_agent_request(&drag);
        assert_eq!(outcome.status, AgentActionStatus::Interrupted);
        assert_eq!(outcome.events_accepted, 3);
        assert_eq!(outcome.error_code, Some(AgentErrorCode::OwnershipChanged));
        assert_eq!(
            *history.lock().unwrap(),
            vec![
                InputEvent::AbsoluteMove(0, 0),
                InputEvent::MouseButton(Left, true),
                InputEvent::MouseButton(Left, false)
            ]
        );
    }
}
