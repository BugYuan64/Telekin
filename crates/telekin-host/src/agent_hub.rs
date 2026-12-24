//! 主机共享的控制权仲裁、任务进度与历史汇报。

use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use telekin_protocol::{
    AgentAction, AgentActionOutcome, AgentActionRequest, AgentActionStatus, AgentErrorCode,
    AgentReportSnapshot, AgentStepRecord, AgentTaskReport, AgentTaskStatus, ControlOwnershipMode,
    ControlOwnershipState, HybridObservation, HybridObserveOptions, MAX_AGENT_REPORT_STEPS,
    MAX_BUILTIN_AGENT_STEPS, MonitorInfo, ObservationChannelHint, action_is_element_targeted,
};
use tokio::sync::{Mutex as AsyncMutex, broadcast};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::clipboard::ClipboardBridge;
use crate::desktop_controller::{DesktopController, HumanTakeoverSignal};
use crate::ui_tree::sanitize_ui_text;

const RECENT_TASK_LIMIT: usize = 8;
const ACTOR_LIMIT: usize = 80;
const GOAL_LIMIT: usize = 1000;
const PHASE_LIMIT: usize = 120;
const DETAIL_LIMIT: usize = 240;
const SUMMARY_LIMIT: usize = 600;

/// 主机广播给所有观察者（如 WebRTC 人类控制端）的控制权与任务进度事件。
#[derive(Debug, Clone)]
pub enum HostAgentEvent {
    OwnershipChanged(ControlOwnershipState),
    TaskUpdated(AgentTaskReport),
}

/// 主机侧通过环境变量读取的内置 Agent 默认配置（API Key 严禁写入日志或汇报）。
#[derive(Clone, Default)]
pub struct BuiltinAgentEnvConfig {
    pub api_base_url: Option<String>,
    pub api_key: Option<String>,
    pub model: Option<String>,
}

impl fmt::Debug for BuiltinAgentEnvConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BuiltinAgentEnvConfig")
            .finish_non_exhaustive()
    }
}

impl BuiltinAgentEnvConfig {
    pub fn from_env() -> Self {
        Self {
            api_base_url: trimmed_env("TELEKIN_AGENT_API_BASE"),
            api_key: trimmed_env("TELEKIN_AGENT_API_KEY"),
            model: trimmed_env("TELEKIN_AGENT_MODEL"),
        }
    }
}

#[derive(Default)]
struct ReportStore {
    active_task: Option<AgentTaskReport>,
    recent_tasks: VecDeque<AgentTaskReport>,
}

impl ReportStore {
    fn running_task_mut(
        &mut self,
        source: ControlOwnershipMode,
        task_id: Option<&str>,
    ) -> Option<&mut AgentTaskReport> {
        self.active_task.as_mut().filter(|report| {
            report.status == AgentTaskStatus::Running
                && report.source == source
                && task_id == Some(report.task_id.as_str())
        })
    }

    fn finish_task(
        &mut self,
        status: AgentTaskStatus,
        summary: Option<String>,
        last_error: Option<String>,
    ) -> Option<AgentTaskReport> {
        if self.active_task.as_ref()?.status != AgentTaskStatus::Running {
            return None;
        }
        let mut report = self.active_task.take()?;
        let finished_at_ms = now_ms();
        report.status = status;
        report.updated_at_ms = finished_at_ms;
        report.finished_at_ms = Some(finished_at_ms);
        report.current_phase = task_status_label(status).into();
        report.last_error = last_error;
        if status == AgentTaskStatus::Completed {
            report.progress_percent = 100;
        }
        report.summary = Some(summary.unwrap_or_else(|| build_task_summary(&report)));
        self.recent_tasks.push_front(report.clone());
        self.recent_tasks.truncate(RECENT_TASK_LIMIT);
        Some(report)
    }
}

/// 主机范围内共用的桌面控制器与 Agent 任务汇报中心。
pub struct AgentControlHub {
    controller: Arc<AsyncMutex<DesktopController>>,
    clipboard: Arc<ClipboardBridge>,
    human_owned: Arc<AtomicBool>,
    takeover_signal: HumanTakeoverSignal,
    builtin_cancel: Mutex<Option<(String, CancellationToken)>>,
    reports: Mutex<ReportStore>,
    monitors: Mutex<Vec<MonitorInfo>>,
    events_tx: broadcast::Sender<HostAgentEvent>,
    default_agent_config: BuiltinAgentEnvConfig,
}

impl AgentControlHub {
    pub fn new(
        active_monitor: MonitorInfo,
        monitors: Vec<MonitorInfo>,
        disable_input: bool,
        clipboard_enabled: bool,
        test_pattern: bool,
    ) -> Arc<Self> {
        Self::from_controller(
            DesktopController::new_with_options(
                active_monitor,
                disable_input,
                clipboard_enabled,
                test_pattern,
            ),
            monitors,
            BuiltinAgentEnvConfig::from_env(),
        )
    }

    pub fn from_controller(
        controller: DesktopController,
        monitors: Vec<MonitorInfo>,
        default_agent_config: BuiltinAgentEnvConfig,
    ) -> Arc<Self> {
        let clipboard = controller.clipboard_bridge();
        let human_owned = controller.human_owned_flag();
        let takeover_signal = controller.human_takeover_signal();
        let (events_tx, _) = broadcast::channel(128);
        Arc::new(Self {
            controller: Arc::new(AsyncMutex::new(controller)),
            clipboard,
            human_owned,
            takeover_signal,
            builtin_cancel: Mutex::default(),
            reports: Mutex::default(),
            monitors: Mutex::new(monitors),
            events_tx,
            default_agent_config,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<HostAgentEvent> {
        self.events_tx.subscribe()
    }

    pub fn controller(&self) -> Arc<AsyncMutex<DesktopController>> {
        Arc::clone(&self.controller)
    }

    /// 返回脱离 `AsyncMutex<DesktopController>` 的独立剪贴板桥接器，避免剪贴板 I/O 阻塞键鼠输入。
    pub fn clipboard_bridge(&self) -> Arc<ClipboardBridge> {
        Arc::clone(&self.clipboard)
    }

    /// 无锁检查当前是否由人类持有控制权，供剪贴板轮询与远端剪贴板写入快速过滤。
    pub fn is_human_owned(&self) -> bool {
        self.human_owned.load(Ordering::Acquire)
    }

    pub fn takeover_signal(&self) -> HumanTakeoverSignal {
        self.takeover_signal.clone()
    }

    pub fn default_agent_config(&self) -> BuiltinAgentEnvConfig {
        self.default_agent_config.clone()
    }

    pub fn monitors(&self) -> Vec<MonitorInfo> {
        self.monitors.lock().unwrap().clone()
    }

    pub fn update_monitors(&self, monitors: Vec<MonitorInfo>) {
        *self.monitors.lock().unwrap() = monitors;
    }

    pub async fn snapshot(&self) -> AgentReportSnapshot {
        let controller = self.controller.lock().await;
        let reports = self.reports.lock().unwrap();
        AgentReportSnapshot {
            ownership: controller.ownership_state(),
            active_task: reports.active_task.clone(),
            recent_tasks: reports.recent_tasks.iter().cloned().collect(),
        }
    }

    pub async fn request_human_takeover(&self, actor: Option<String>) -> ControlOwnershipState {
        self.takeover_signal.request();
        self.interrupt_builtin_token();
        let mut controller = self.controller.lock().await;
        // 取得控制器前可能已有一个申请正在完成，此处一并取消它注册的令牌。
        self.interrupt_builtin_token();
        let actor = actor
            .map(|actor| self.report_text(&actor, ACTOR_LIMIT))
            .filter(|actor| !actor.is_empty());
        let ownership = controller.request_human_takeover(actor);
        let mut reports = self.reports.lock().unwrap();
        let report = reports.finish_task(AgentTaskStatus::InterruptedByHuman, None, None);
        self.publish_ownership(&ownership, report.as_ref());
        ownership
    }

    pub async fn set_external_agent_allowed(&self, allowed: bool) -> ControlOwnershipState {
        let mut controller = self.controller.lock().await;
        let previous = controller.ownership_state();
        let ownership = controller.set_external_agent_allowed(allowed);
        let mut reports = self.reports.lock().unwrap();
        let report = if !allowed
            && previous.mode == ControlOwnershipMode::ExternalAgent
            && reports
                .running_task_mut(previous.mode, previous.active_task_id.as_deref())
                .is_some()
        {
            reports.finish_task(AgentTaskStatus::InterruptedByHuman, None, None)
        } else {
            None
        };
        self.publish_ownership(&ownership, report.as_ref());
        ownership
    }

    pub async fn acquire_external_control(
        &self,
        actor_name: String,
        goal: String,
        max_steps: Option<u32>,
    ) -> Result<
        (String, String, ControlOwnershipState),
        (AgentErrorCode, String, ControlOwnershipState),
    > {
        let task_id = format!("ext-{}", Uuid::new_v4());
        let mode = ControlOwnershipMode::ExternalAgent;
        let actor = self.report_text(&actor_name, ACTOR_LIMIT);
        let goal = self.report_text(&goal, GOAL_LIMIT);
        let mut controller = self.controller.lock().await;
        let (token, ownership) = controller
            .acquire_control(mode, actor.clone(), task_id.clone())
            .map_err(|(code, message)| (code, message, controller.ownership_state()))?;
        let report = new_task_report(
            task_id.clone(),
            mode,
            actor,
            goal,
            max_steps.unwrap_or(20).clamp(1, 200),
            "外部 MCP Agent 已获取控制权",
        );
        self.start_report(&ownership, report);
        Ok((token, task_id, ownership))
    }

    pub async fn release_external_control(
        &self,
        lease_token: &str,
        summary: Option<String>,
        disconnected: bool,
    ) -> Result<
        (ControlOwnershipState, Option<AgentTaskReport>),
        (AgentErrorCode, String, ControlOwnershipState),
    > {
        let mut controller = self.controller.lock().await;
        let previous = controller.ownership_state();
        let mode = ControlOwnershipMode::ExternalAgent;
        controller
            .validate_lease(lease_token, mode)
            .map_err(|(code, message)| (code, message, controller.ownership_state()))?;
        let ownership = controller
            .release_control(lease_token)
            .map_err(|(code, message)| (code, message, controller.ownership_state()))?;
        let status = if disconnected {
            AgentTaskStatus::Cancelled
        } else {
            AgentTaskStatus::Completed
        };
        let summary = self.optional_report_text(summary.as_deref(), SUMMARY_LIMIT, lease_token);
        let mut reports = self.reports.lock().unwrap();
        let report = if reports
            .running_task_mut(mode, previous.active_task_id.as_deref())
            .is_some()
        {
            reports.finish_task(status, summary, None)
        } else {
            None
        };
        self.publish_ownership(&ownership, report.as_ref());
        Ok((ownership, report))
    }

    pub async fn execute_external_action(
        &self,
        lease_token: &str,
        request: AgentActionRequest,
    ) -> Result<
        (AgentActionOutcome, ControlOwnershipState),
        (AgentErrorCode, String, ControlOwnershipState),
    > {
        let mut controller = self.controller().lock_owned().await;
        let token = lease_token.to_owned();
        let mode = ControlOwnershipMode::ExternalAgent;
        let result = tokio::task::spawn_blocking(move || {
            // 控制器允许无租约观测，只有有效租约可以更新当前任务的时间线。
            let can_report = !matches!(
                request.action,
                AgentAction::ScreenshotObserve { .. } | AgentAction::ObserveHybrid { .. }
            ) || controller.validate_lease(&token, mode).is_ok();
            let outcome = controller.execute_leased_agent_request(&token, mode, &request, false);
            let labels = action_labels(&request.action);
            let channel = outcome
                .channel_used
                .unwrap_or_else(|| action_channel(&request.action));
            (controller, outcome, can_report, labels, channel)
        })
        .await;
        // 保留锁到步骤入库，保证动作步骤先于随后发生的接管或释放。
        let (controller, outcome, can_report, (action_kind, action_summary), channel) = match result
        {
            Ok(result) => result,
            Err(_) => {
                let ownership = self.controller.lock().await.ownership_state();
                return Err((
                    AgentErrorCode::InjectionFailed,
                    "桌面动作执行异常".into(),
                    ownership,
                ));
            }
        };
        let ownership = controller.ownership_state();
        if outcome.status == AgentActionStatus::Rejected
            && let Some(code @ (AgentErrorCode::OwnershipChanged | AgentErrorCode::ControllerBusy)) =
                outcome.error_code
        {
            return Err((code, outcome.message, ownership));
        }

        let mut reports = self.reports.lock().unwrap();
        if can_report
            && let Some(report) =
                reports.running_task_mut(mode, ownership.active_task_id.as_deref())
        {
            let step = AgentStepRecord {
                step_index: report.current_step.saturating_add(1),
                timestamp_ms: now_ms(),
                channel,
                action_kind: action_kind.into(),
                action_summary: action_summary.into(),
                status: action_status_label(outcome.status).into(),
                detail: outcome
                    .error_code
                    .map_or_else(String::new, |code| format!("{code:?}")),
            };
            record_action(report, step);
            let progress =
                5 + (report.current_step.min(report.max_steps) * 90 / report.max_steps) as u8;
            report.progress_percent = report.progress_percent.max(progress);
            report.current_phase = action_summary.into();
            self.publish_report(report);
        }
        Ok((outcome, ownership))
    }

    pub async fn report_external_progress(
        &self,
        lease_token: &str,
        progress_percent: Option<u8>,
        phase: Option<String>,
        note: Option<String>,
        summary: Option<String>,
    ) -> Result<AgentTaskReport, (AgentErrorCode, String, ControlOwnershipState)> {
        let controller = self.controller.lock().await;
        let ownership = controller.ownership_state();
        let mode = ControlOwnershipMode::ExternalAgent;
        controller
            .validate_lease(lease_token, mode)
            .map_err(|(code, message)| (code, message, ownership.clone()))?;
        let mut reports = self.reports.lock().unwrap();
        let Some(report) = reports.running_task_mut(mode, ownership.active_task_id.as_deref())
        else {
            return Err((
                AgentErrorCode::OwnershipChanged,
                "外部 Agent 任务已结束".into(),
                ownership,
            ));
        };
        if let Some(progress) = progress_percent {
            report.progress_percent = progress.min(100);
        }
        if let Some(phase) = self.optional_report_text(phase.as_deref(), PHASE_LIMIT, lease_token) {
            report.current_phase = phase;
        }
        if let Some(note) = self.optional_report_text(note.as_deref(), DETAIL_LIMIT, lease_token) {
            let step = AgentStepRecord {
                step_index: report.current_step,
                timestamp_ms: now_ms(),
                channel: ObservationChannelHint::Hybrid,
                action_kind: "note".into(),
                action_summary: "外部 Agent 进度说明".into(),
                status: "reported".into(),
                detail: note,
            };
            append_step(report, step);
        }
        if let Some(summary) =
            self.optional_report_text(summary.as_deref(), SUMMARY_LIMIT, lease_token)
        {
            report.summary = Some(summary);
        }
        report.updated_at_ms = now_ms();
        self.publish_report(report);
        Ok(report.clone())
    }

    pub async fn observe_hybrid(
        &self,
        options: HybridObserveOptions,
    ) -> Result<HybridObservation, AgentErrorCode> {
        let mut controller = self.controller().lock_owned().await;
        tokio::task::spawn_blocking(move || controller.observe_hybrid(&options))
            .await
            .unwrap_or(Err(AgentErrorCode::CaptureUnavailable))
    }

    /// 外部 Agent/IPC 观测入口：尊重人工接管后的暂停与外部 Agent 开关。
    pub async fn observe_hybrid_external(
        &self,
        options: HybridObserveOptions,
    ) -> Result<HybridObservation, AgentErrorCode> {
        let controller_arc = self.controller();
        let allowed = {
            let controller = controller_arc.lock().await;
            controller.allows_external_observation()
        };
        if !allowed {
            return Err(AgentErrorCode::PermissionDenied);
        }
        self.observe_hybrid(options).await
    }

    pub async fn begin_builtin_task(
        &self,
        actor: String,
        goal: String,
        max_steps: u32,
    ) -> Result<
        (String, String, ControlOwnershipState, CancellationToken),
        (AgentErrorCode, String, ControlOwnershipState),
    > {
        let task_id = format!("builtin-{}", Uuid::new_v4());
        let mode = ControlOwnershipMode::BuiltinAgent;
        let actor = self.report_text(&actor, ACTOR_LIMIT);
        let goal = self.report_text(&goal, GOAL_LIMIT);
        let mut controller = self.controller.lock().await;
        let (token, ownership) = controller
            .acquire_control(mode, actor.clone(), task_id.clone())
            .map_err(|(code, message)| (code, message, controller.ownership_state()))?;
        let cancel = CancellationToken::new();
        *self.builtin_cancel.lock().unwrap() = Some((task_id.clone(), cancel.clone()));
        let report = new_task_report(
            task_id.clone(),
            mode,
            actor,
            goal,
            max_steps.clamp(1, MAX_BUILTIN_AGENT_STEPS),
            "内置 Agent 已获取控制权",
        );
        self.start_report(&ownership, report);
        Ok((token, task_id, ownership, cancel))
    }

    pub fn update_builtin_phase(&self, task_id: &str, progress_percent: u8, phase: String) {
        self.update_builtin_report(task_id, progress_percent, &phase, None);
    }

    pub fn record_builtin_step(
        &self,
        task_id: &str,
        mut step: AgentStepRecord,
        progress_percent: u8,
        phase: String,
    ) {
        step.action_kind = self.report_text(&step.action_kind, ACTOR_LIMIT);
        step.action_summary = self.report_text(&step.action_summary, DETAIL_LIMIT);
        step.status = self.report_text(&step.status, ACTOR_LIMIT);
        step.detail = self.report_text(&step.detail, DETAIL_LIMIT);
        self.update_builtin_report(task_id, progress_percent, &phase, Some(step));
    }

    pub async fn finish_builtin_task(
        &self,
        lease_token: &str,
        task_id: &str,
        status: AgentTaskStatus,
        summary: Option<String>,
        last_error: Option<String>,
    ) -> Option<AgentTaskReport> {
        if matches!(status, AgentTaskStatus::Idle | AgentTaskStatus::Running) {
            return None;
        }
        let mut controller = self.controller.lock().await;
        let mut builtin_cancel = self.builtin_cancel.lock().unwrap();
        let (running_task_id, _) = builtin_cancel.as_ref()?;
        if running_task_id != task_id {
            return None;
        }
        let mut reports = self.reports.lock().unwrap();
        let mode = ControlOwnershipMode::BuiltinAgent;
        reports.running_task_mut(mode, Some(task_id))?;
        controller.validate_lease(lease_token, mode).ok()?;
        let ownership = controller.release_control(lease_token).ok()?;
        *builtin_cancel = None;
        let summary = self.optional_report_text(summary.as_deref(), SUMMARY_LIMIT, lease_token);
        let last_error =
            self.optional_report_text(last_error.as_deref(), DETAIL_LIMIT, lease_token);
        let report = reports.finish_task(status, summary, last_error)?;
        self.publish_ownership(&ownership, Some(&report));
        Some(report)
    }

    pub async fn cancel_builtin_task(&self, task_id: Option<&str>) -> bool {
        let builtin_cancel = self.builtin_cancel.lock().unwrap();
        if let Some((running_task_id, token)) = builtin_cancel.as_ref()
            && task_id.is_none_or(|task_id| task_id == running_task_id.as_str())
        {
            token.cancel();
            return true;
        }
        false
    }

    fn interrupt_builtin_token(&self) {
        // 接管负责归档。先移除令牌，避免被唤醒的任务抢先归档为普通取消。
        if let Some((_, token)) = self.builtin_cancel.lock().unwrap().take() {
            token.cancel();
        }
    }

    fn start_report(&self, ownership: &ControlOwnershipState, report: AgentTaskReport) {
        let mut reports = self.reports.lock().unwrap();
        let active = reports.active_task.insert(report);
        self.publish_ownership(ownership, Some(active));
    }

    fn update_builtin_report(
        &self,
        task_id: &str,
        progress_percent: u8,
        phase: &str,
        step: Option<AgentStepRecord>,
    ) {
        let phase = self.report_text(phase, PHASE_LIMIT);
        let mut reports = self.reports.lock().unwrap();
        let Some(report) =
            reports.running_task_mut(ControlOwnershipMode::BuiltinAgent, Some(task_id))
        else {
            return;
        };
        if let Some(step) = step {
            record_action(report, step);
        }
        report.progress_percent = progress_percent.min(100);
        report.current_phase = phase;
        report.updated_at_ms = now_ms();
        self.publish_report(report);
    }

    fn publish_ownership(
        &self,
        ownership: &ControlOwnershipState,
        report: Option<&AgentTaskReport>,
    ) {
        let _ = self
            .events_tx
            .send(HostAgentEvent::OwnershipChanged(ownership.clone()));
        if let Some(report) = report {
            self.publish_report(report);
        }
    }

    fn publish_report(&self, report: &AgentTaskReport) {
        let _ = self
            .events_tx
            .send(HostAgentEvent::TaskUpdated(report.clone()));
    }

    fn report_text(&self, text: &str, limit: usize) -> String {
        sanitize_report_text(text, limit, self.default_agent_config.api_key.as_deref())
    }

    fn optional_report_text(
        &self,
        text: Option<&str>,
        limit: usize,
        lease_token: &str,
    ) -> Option<String> {
        text.map(|text| {
            if !lease_token.is_empty() && text.contains(lease_token) {
                "[已脱敏]".into()
            } else {
                self.report_text(text, limit)
            }
        })
        .filter(|text| !text.is_empty())
    }
}

/// 根据任务状态和动作统计生成面向人工控制端的简短总结。
pub fn build_task_summary(report: &AgentTaskReport) -> String {
    let source = match report.source {
        ControlOwnershipMode::BuiltinAgent => "内置 Agent",
        ControlOwnershipMode::ExternalAgent => "外部 MCP Agent",
        ControlOwnershipMode::Human => "人工",
        ControlOwnershipMode::Unowned => "未分配",
    };
    let api_key = trimmed_env("TELEKIN_AGENT_API_KEY");
    let goal = sanitize_report_text(&report.goal, 80, api_key.as_deref());
    let status = task_status_label(report.status);
    let mut summary = format!(
        "{source} 任务「{goal}」{status}，共执行 {} 步（控件树 {} 次 / 视觉 {} 次）。",
        report.current_step, report.ui_tree_actions, report.vision_actions,
    );
    if report.status == AgentTaskStatus::Failed
        && let Some(error) = &report.last_error
    {
        let error = sanitize_report_text(error, DETAIL_LIMIT, api_key.as_deref());
        if !error.is_empty() {
            summary.push_str("错误：");
            summary.push_str(&error);
        }
    }
    summary
}

fn trimmed_env(name: &str) -> Option<String> {
    let raw = std::env::var(name).ok()?;
    let value = raw.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn sanitize_report_text(raw: &str, limit: usize, api_key: Option<&str>) -> String {
    if api_key.is_some_and(|key| !key.is_empty() && raw.contains(key)) {
        return "[已脱敏]".into();
    }
    // 检查显示范围和额外的凭据前缀，避免截断后暴露凭据片段。
    let text = sanitize_ui_text(raw, limit + 32);
    let lower = text.to_ascii_lowercase();
    if api_key.is_some_and(|key| !key.is_empty() && text.contains(key))
        || [
            "bearer ",
            "api_key",
            "api-key",
            "api key=",
            "api key:",
            "password=",
            "password:",
            "token=",
            "token:",
            "authorization:",
            "-----begin ",
        ]
        .iter()
        .any(|&marker| lower.contains(marker))
        || lower
            .split(|ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '-' | '_'))
            .any(|word| {
                ["sk-", "ghp_", "github_pat_", "xoxb-"]
                    .iter()
                    .any(|&prefix| word.starts_with(prefix))
            })
    {
        return "[已脱敏]".into();
    }
    sanitize_ui_text(&text, limit)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn new_task_report(
    task_id: String,
    source: ControlOwnershipMode,
    actor: String,
    goal: String,
    max_steps: u32,
    phase: &str,
) -> AgentTaskReport {
    let started_at_ms = now_ms();
    AgentTaskReport {
        task_id,
        source,
        actor,
        goal,
        status: AgentTaskStatus::Running,
        started_at_ms,
        updated_at_ms: started_at_ms,
        finished_at_ms: None,
        current_step: 0,
        max_steps,
        progress_percent: 5,
        current_phase: phase.into(),
        ui_tree_actions: 0,
        vision_actions: 0,
        steps: Vec::new(),
        summary: None,
        last_error: None,
    }
}

fn append_step(report: &mut AgentTaskReport, step: AgentStepRecord) {
    if report.steps.len() == MAX_AGENT_REPORT_STEPS {
        report.steps.remove(0);
    }
    report.steps.push(step);
}

fn record_action(report: &mut AgentTaskReport, step: AgentStepRecord) {
    report.current_step = report.current_step.max(step.step_index);
    if matches!(
        step.channel,
        ObservationChannelHint::UiTree | ObservationChannelHint::Hybrid
    ) {
        report.ui_tree_actions = report.ui_tree_actions.saturating_add(1);
    }
    if matches!(
        step.channel,
        ObservationChannelHint::Vision | ObservationChannelHint::Hybrid
    ) {
        report.vision_actions = report.vision_actions.saturating_add(1);
    }
    report.updated_at_ms = now_ms();
    append_step(report, step);
}

fn task_status_label(status: AgentTaskStatus) -> &'static str {
    match status {
        AgentTaskStatus::Idle => "等待执行",
        AgentTaskStatus::Running => "正在执行",
        AgentTaskStatus::Completed => "已完成",
        AgentTaskStatus::InterruptedByHuman => "已被人工接管中断",
        AgentTaskStatus::Failed => "执行失败",
        AgentTaskStatus::Cancelled => "已取消",
    }
}

fn action_status_label(status: AgentActionStatus) -> &'static str {
    match status {
        AgentActionStatus::Observed => "observed",
        AgentActionStatus::Injected => "injected",
        AgentActionStatus::DryRun => "dry_run",
        AgentActionStatus::Rejected => "rejected",
        AgentActionStatus::Interrupted => "interrupted",
        AgentActionStatus::PartiallyInjected => "partially_injected",
    }
}

fn action_channel(action: &AgentAction) -> ObservationChannelHint {
    if action_is_element_targeted(action) {
        ObservationChannelHint::UiTree
    } else if matches!(
        action,
        AgentAction::ScreenshotObserve { .. }
            | AgentAction::Move { .. }
            | AgentAction::Click { .. }
            | AgentAction::DoubleClick { .. }
            | AgentAction::Drag { .. }
            | AgentAction::Scroll { .. }
    ) {
        ObservationChannelHint::Vision
    } else {
        ObservationChannelHint::Hybrid
    }
}

fn action_labels(action: &AgentAction) -> (&'static str, &'static str) {
    match action {
        AgentAction::ScreenshotObserve { .. } => ("screenshot_observe", "采集截图"),
        AgentAction::ObserveHybrid { .. } => ("observe_hybrid", "采集混合观测"),
        AgentAction::ClickElement { .. } => ("click_element", "点击控件"),
        AgentAction::InvokeElement { .. } => ("invoke_element", "触发控件"),
        AgentAction::SetElementValue { .. } => ("set_element_value", "填写控件"),
        AgentAction::Move { .. } => ("move", "移动光标"),
        AgentAction::Click { .. } => ("click", "单击"),
        AgentAction::DoubleClick { .. } => ("double_click", "双击"),
        AgentAction::Drag { .. } => ("drag", "拖拽"),
        AgentAction::Scroll { .. } => ("scroll", "滚动"),
        AgentAction::TypeText { .. } => ("type_text", "输入文本"),
        AgentAction::KeyPress { .. } => ("key_press", "按键"),
        AgentAction::Shortcut { .. } => ("shortcut", "执行组合键"),
        AgentAction::SyncLockKeys { .. } => ("sync_lock_keys", "同步锁定键"),
        AgentAction::ClipboardRead => ("clipboard_read", "读取剪贴板"),
        AgentAction::ClipboardWrite { .. } => ("clipboard_write", "写入剪贴板"),
        AgentAction::ReleaseAll => ("release_all", "释放键鼠"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_hub() -> Arc<AgentControlHub> {
        let monitor = MonitorInfo {
            index: 0,
            name: "Test monitor".into(),
            width: 1280,
            height: 720,
            left: 0,
            top: 0,
            primary: true,
        };
        AgentControlHub::from_controller(
            DesktopController::new_with_options(monitor.clone(), true, false, true),
            vec![monitor],
            BuiltinAgentEnvConfig::default(),
        )
    }

    #[test]
    fn task_summary_formats_final_status_and_statistics() {
        let mut report = new_task_report(
            "test".into(),
            ControlOwnershipMode::ExternalAgent,
            "test".into(),
            "检查\0\n报表".into(),
            20,
            "运行中",
        );
        report.current_step = 3;
        report.ui_tree_actions = 2;
        report.vision_actions = 1;
        report.status = AgentTaskStatus::Completed;
        assert_eq!(
            build_task_summary(&report),
            "外部 MCP Agent 任务「检查 报表」已完成，共执行 3 步（控件树 2 次 / 视觉 1 次）。"
        );
        report.status = AgentTaskStatus::InterruptedByHuman;
        assert!(build_task_summary(&report).contains("已被人工接管中断"));
        report.source = ControlOwnershipMode::BuiltinAgent;
        report.status = AgentTaskStatus::Failed;
        report.last_error = Some("观测\0失败".into());
        assert_eq!(
            build_task_summary(&report),
            "内置 Agent 任务「检查 报表」执行失败，共执行 3 步（控件树 2 次 / 视觉 1 次）。错误：观测失败"
        );
        report.goal = "桌".repeat(100);
        report.last_error = Some("Authorization: Bearer example-secret".into());
        let summary = build_task_summary(&report);
        assert_eq!(summary.matches('桌').count(), 80);
        assert!(!summary.contains("example-secret"));
    }

    #[tokio::test]
    async fn arbitrates_external_builtin_and_human_control() {
        let hub = test_hub();
        let mut events = hub.subscribe();
        assert_eq!(
            hub.snapshot().await.ownership.mode,
            ControlOwnershipMode::Human
        );

        let (external_lease, external_task, ownership) = hub
            .acquire_external_control("MCP".into(), "检查报表".into(), None)
            .await
            .unwrap();
        assert_eq!(ownership.mode, ControlOwnershipMode::ExternalAgent);
        assert!(
            matches!(events.try_recv().unwrap(), HostAgentEvent::OwnershipChanged(state) if state == ownership)
        );
        assert!(
            matches!(events.try_recv().unwrap(), HostAgentEvent::TaskUpdated(report) if report.task_id == external_task)
        );
        let rejection = hub
            .begin_builtin_task("model".into(), "检查报表".into(), 5)
            .await
            .unwrap_err();
        assert_eq!(rejection.0, AgentErrorCode::ControllerBusy);

        let human = hub.request_human_takeover(Some("person".into())).await;
        assert_eq!(human.mode, ControlOwnershipMode::Human);
        assert!(human.agent_paused);
        assert!(
            matches!(events.try_recv().unwrap(), HostAgentEvent::OwnershipChanged(state) if state == human)
        );
        let HostAgentEvent::TaskUpdated(interrupted) = events.try_recv().unwrap() else {
            panic!("缺少接管后的任务事件");
        };
        assert_eq!(interrupted.task_id, external_task);
        assert_eq!(interrupted.status, AgentTaskStatus::InterruptedByHuman);
        assert!(interrupted.finished_at_ms.is_some());
        assert!(
            interrupted
                .summary
                .as_deref()
                .unwrap()
                .contains("已被人工接管中断")
        );
        assert!(
            hub.release_external_control(&external_lease, None, false)
                .await
                .is_err()
        );
        assert!(
            hub.acquire_external_control("MCP".into(), "检查报表".into(), None)
                .await
                .is_err()
        );

        hub.set_external_agent_allowed(true).await;
        let (lease, task_id, _) = hub
            .acquire_external_control("MCP".into(), "检查报表".into(), None)
            .await
            .unwrap();
        let (_, report) = hub
            .release_external_control(&lease, Some("  \0 ".into()), false)
            .await
            .unwrap();
        let completed = report.unwrap();
        assert_eq!(completed.task_id, task_id);
        assert_eq!(completed.status, AgentTaskStatus::Completed);
        assert_eq!(completed.progress_percent, 100);
        assert!(completed.summary.unwrap().contains("已完成"));

        let (builtin_lease, builtin_task, ownership, token) = hub
            .begin_builtin_task("model".into(), "检查报表".into(), 5)
            .await
            .unwrap();
        assert_eq!(ownership.mode, ControlOwnershipMode::BuiltinAgent);
        let rejection = hub
            .acquire_external_control("MCP".into(), "检查报表".into(), None)
            .await
            .unwrap_err();
        assert_eq!(rejection.0, AgentErrorCode::ControllerBusy);
        assert!(!hub.cancel_builtin_task(Some("other-task")).await);
        assert!(!token.is_cancelled());
        assert!(hub.cancel_builtin_task(Some(&builtin_task)).await);
        assert!(token.is_cancelled());
        let finished = hub
            .finish_builtin_task(
                &builtin_lease,
                &builtin_task,
                AgentTaskStatus::Cancelled,
                None,
                None,
            )
            .await
            .unwrap();
        assert!(finished.summary.as_deref().unwrap().contains("已取消"));
        let snapshot = hub.snapshot().await;
        assert_eq!(snapshot.ownership.mode, ControlOwnershipMode::Human);
        assert!(snapshot.active_task.is_none());
        assert_eq!(snapshot.recent_tasks.first(), Some(&finished));
        assert_eq!(snapshot.recent_tasks.last(), Some(&interrupted));
    }

    #[tokio::test]
    async fn records_recoverable_external_rejections_and_revokes_when_disabled() {
        let hub = test_hub();
        let (lease, task_id, _) = hub
            .acquire_external_control("MCP".into(), "检查报表".into(), Some(4))
            .await
            .unwrap();
        let request = AgentActionRequest {
            request_id: "missing-observation".into(),
            expected_control_epoch: None,
            observation_id: None,
            coord_space: Default::default(),
            action: AgentAction::InvokeElement {
                element_id: "e1".into(),
            },
        };
        let rejection = hub
            .execute_external_action("wrong-lease", request.clone())
            .await
            .unwrap_err();
        assert_eq!(rejection.0, AgentErrorCode::OwnershipChanged);
        assert_eq!(hub.snapshot().await.active_task.unwrap().current_step, 0);

        let (outcome, ownership) = hub.execute_external_action(&lease, request).await.unwrap();
        assert_eq!(outcome.status, AgentActionStatus::Rejected);
        assert_eq!(outcome.error_code, Some(AgentErrorCode::StaleObservation));
        assert_eq!(ownership.mode, ControlOwnershipMode::ExternalAgent);
        let reported = hub
            .report_external_progress(
                &lease,
                Some(50),
                Some("复核".into()),
                Some(lease.clone()),
                None,
            )
            .await
            .unwrap();
        assert_eq!(reported.current_step, 1);
        assert_eq!(reported.ui_tree_actions, 1);
        assert_eq!(reported.progress_percent, 50);
        assert_eq!(reported.current_phase, "复核");
        assert_eq!(reported.steps[0].action_kind, "invoke_element");
        assert_eq!(reported.steps[1].detail, "[已脱敏]");

        let mut events = hub.subscribe();
        let ownership = hub.set_external_agent_allowed(false).await;
        assert_eq!(ownership.mode, ControlOwnershipMode::Human);
        assert!(
            matches!(events.try_recv().unwrap(), HostAgentEvent::OwnershipChanged(state) if state == ownership)
        );
        assert!(
            matches!(events.try_recv().unwrap(), HostAgentEvent::TaskUpdated(report)
            if report.task_id == task_id && report.status == AgentTaskStatus::InterruptedByHuman)
        );
        assert!(
            hub.report_external_progress(&lease, None, None, None, None)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn takeover_cancels_builtin_before_waiting_for_controller() {
        use std::{future::Future, task::Poll};

        let hub = test_hub();
        let (lease, task_id, _, token) = hub
            .begin_builtin_task("model".into(), "检查报表".into(), 5)
            .await
            .unwrap();
        let locked = hub.controller().lock_owned().await;
        let takeover = hub.request_human_takeover(None);
        tokio::pin!(takeover);
        assert!(
            std::future::poll_fn(|cx| { Poll::Ready(takeover.as_mut().poll(cx).is_pending()) })
                .await
        );
        assert!(token.is_cancelled());
        drop(locked);
        let late_finish =
            hub.finish_builtin_task(&lease, &task_id, AgentTaskStatus::Cancelled, None, None);
        let (ownership, late_report) = tokio::join!(takeover, late_finish);
        assert_eq!(ownership.mode, ControlOwnershipMode::Human);
        assert!(late_report.is_none());
        let snapshot = hub.snapshot().await;
        assert_eq!(snapshot.recent_tasks.len(), 1);
        assert_eq!(
            snapshot.recent_tasks[0].status,
            AgentTaskStatus::InterruptedByHuman
        );
    }

    #[tokio::test]
    async fn clipboard_bridge_and_human_owned_flag_work_without_locking_controller() {
        let hub = test_hub();
        assert!(hub.is_human_owned());

        // 即使键鼠控制器互斥锁被长期持有，剪贴板桥接与所有权标志仍可无阻塞访问。
        let locked = hub.controller().lock_owned().await;
        let bridge = hub.clipboard_bridge();
        assert!(hub.is_human_owned());
        assert!(bridge.poll_local_payload_change().is_none());
        drop(locked);

        let (lease, _, _) = hub
            .acquire_external_control("MCP".into(), "检查报表".into(), None)
            .await
            .unwrap();
        assert!(!hub.is_human_owned());

        hub.release_external_control(&lease, None, false)
            .await
            .unwrap();
        assert!(hub.is_human_owned());

        let (_builtin_lease, _task_id, _, _token) = hub
            .begin_builtin_task("model".into(), "检查报表".into(), 5)
            .await
            .unwrap();
        assert!(!hub.is_human_owned());

        hub.request_human_takeover(Some("person".into())).await;
        assert!(hub.is_human_owned());
    }
}
