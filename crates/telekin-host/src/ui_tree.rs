//! 采集前台窗口的语义控件树，并为已观测控件提供原生 UIA 操作。
//! 合成实现提供可重复的端到端测试场景，覆盖语义操作和视觉降级。

use std::sync::{Arc, Mutex};

use telekin_protocol::{
    HybridObserveOptions, MonitorInfo, UiElementNode, UiElementRect, UiTreeSnapshot, UiTreeStatus,
};

/// 面向主机观测和控件动作的语义界面提供器。
pub trait UiTreeProvider: Send + Sync {
    /// 采集指定显示器内的前台窗口控件，并返回本次采集状态。
    fn capture_ui_tree(
        &self,
        monitor: &MonitorInfo,
        options: &HybridObserveOptions,
    ) -> UiTreeSnapshot;

    /// 尝试通过原生 Invoke、Toggle 或 SelectionItem Pattern 触发控件。
    /// `Ok(true)` 表示操作成功，`Ok(false)` 表示可回退至控件中心点点击。
    /// `Err` 表示操作失败或超时，超时后原生操作可能已经提交。
    fn try_invoke_element(
        &self,
        monitor: &MonitorInfo,
        element: &UiElementNode,
    ) -> Result<bool, String>;

    /// 尝试通过原生 Value Pattern 直接写入文本。
    /// `Ok(true)` 表示写入成功，`Ok(false)` 表示可回退至点击聚焦并键入 Unicode 文本。
    /// `Err` 表示操作失败或超时，超时后原生操作可能已经提交。
    fn try_set_element_value(
        &self,
        monitor: &MonitorInfo,
        element: &UiElementNode,
        text: &str,
    ) -> Result<bool, String>;
}

/// 根据主机测试图案开关选择合成控件树或本机 UIA。
pub fn default_ui_tree_provider(test_pattern: bool) -> Arc<dyn UiTreeProvider> {
    if test_pattern {
        Arc::new(SyntheticUiTreeProvider::rich())
    } else {
        Arc::new(WindowsUiaProvider::new())
    }
}

/// 移除控制字符，将空白序列折叠为一个空格，并按 Unicode 字符数截断。
/// 换行、制表符等空白控制字符保留词间分隔，结果没有首尾空格。
pub fn sanitize_ui_text(raw: &str, max_chars: usize) -> String {
    let mut sanitized = String::new();
    let mut remaining = max_chars;
    let mut separator_pending = false;
    for ch in raw.chars() {
        if remaining == 0 {
            break;
        }
        if ch.is_whitespace() {
            separator_pending = !sanitized.is_empty();
        } else if !ch.is_control() {
            if separator_pending {
                if remaining == 1 {
                    break;
                }
                sanitized.push(' ');
                remaining -= 1;
                separator_pending = false;
            }
            sanitized.push(ch);
            remaining -= 1;
        }
    }
    sanitized
}

/// 屏蔽密码控件的值，无条件丢弃传入的文本。
pub fn redact_password_value(is_password: bool, value: Option<String>) -> Option<String> {
    if is_password { None } else { value }
}

/// 根据可用交互节点数量判断控件树的可用性，至少四个节点时返回 `Ok`。
pub fn classify_ui_tree_status(elements: &[UiElementNode]) -> UiTreeStatus {
    if elements
        .iter()
        .filter(|node| node.interactive && node.enabled)
        .nth(3)
        .is_some()
    {
        UiTreeStatus::Ok
    } else {
        UiTreeStatus::Sparse
    }
}

/// 按名称、控件类型、自动化 ID 或本次采集的元素 ID 匹配子串，忽略大小写。
/// 空白查询返回全部元素。筛选保留元素原有的顺序和标识。
pub fn filter_ui_elements_by_query(
    mut elements: Vec<UiElementNode>,
    query: Option<&str>,
) -> Vec<UiElementNode> {
    if let Some(query) = query.map(str::trim).filter(|query| !query.is_empty()) {
        let query = query.to_lowercase();
        elements.retain(|node| {
            [
                node.name.as_str(),
                node.control_type.as_str(),
                node.automation_id.as_deref().unwrap_or_default(),
                node.element_id.as_str(),
            ]
            .into_iter()
            .any(|field| field.to_lowercase().contains(&query))
        });
    }
    elements
}

/// 按交互优先级重排候选控件、截取配额并分配紧凑连续的 `e1..eN` 标识。
///
/// 优先级：
/// 1. `interactive && enabled`（可点击/输入/调用的控件）最高优先；
/// 2. 有非空名称的文本/标签节点次之（帮助视觉模型理解按钮文字含义）；
/// 3. 无名称非交互容器最低，仅在剩余配额充足时保留。
///
/// 同优先级内部保持原遍历顺序（`sort_by_key` 为稳定排序）。`element_id` 在过滤与截断后统一
/// 重新编号，保证图中 SoM 标签、提示词列表与 `click_element` 查找表三者严格一致。
pub(crate) fn prioritize_and_compact_elements(
    elements: Vec<UiElementNode>,
    max_nodes: usize,
    query: Option<&str>,
) -> Vec<UiElementNode> {
    let mut filtered = filter_ui_elements_by_query(elements, query);
    filtered.sort_by_key(|node| {
        let tier: u8 = if node.interactive && node.enabled {
            0
        } else if node.interactive || !node.name.is_empty() {
            1
        } else {
            2
        };
        tier
    });
    filtered.truncate(max_nodes);
    for (index, node) in filtered.iter_mut().enumerate() {
        node.element_id = format!("e{}", index + 1);
    }
    filtered
}

/// 可在任意平台运行的有状态控件树，用于测试语义输入和视觉降级。
pub struct SyntheticUiTreeProvider {
    fixture: SyntheticFixture,
}

enum SyntheticFixture {
    Rich(Mutex<Vec<SyntheticElement>>),
    Sparse,
    TimedOut,
}

struct SyntheticElement {
    // 控件矩形以显示器宽高的百分比保存。采集时再换算为像素。
    node: UiElementNode,
    invocations: u64,
}

impl SyntheticUiTreeProvider {
    /// 创建有六个可操作控件的演示窗口，连续采集可观察到文本写入的结果。
    pub fn rich() -> Self {
        let controls = [
            (
                "Edit",
                "任务搜索框",
                "task-search",
                "value",
                (12, 16, 52, 8),
            ),
            (
                "Button",
                "提交报销",
                "submit-expense",
                "invoke",
                (12, 32, 24, 9),
            ),
            (
                "Button",
                "保存草稿",
                "save-draft",
                "invoke",
                (40, 32, 24, 9),
            ),
            (
                "CheckBox",
                "记住设置",
                "remember-settings",
                "toggle",
                (12, 49, 32, 7),
            ),
            ("Edit", "密码输入框", "password", "value", (12, 64, 52, 8)),
            ("Button", "取消", "cancel", "invoke", (12, 80, 24, 9)),
        ];
        let elements = controls
            .into_iter()
            .enumerate()
            .map(
                |(index, (control_type, name, automation_id, pattern, (x, y, width, height)))| {
                    SyntheticElement {
                        node: UiElementNode {
                            element_id: format!("e{}", index + 1),
                            control_type: control_type.into(),
                            name: name.into(),
                            automation_id: Some(automation_id.into()),
                            value: None,
                            is_password: automation_id == "password",
                            enabled: true,
                            focused: index == 0,
                            interactive: true,
                            rect: UiElementRect {
                                x,
                                y,
                                width,
                                height,
                            },
                            image_rect: None,
                            patterns: vec![pattern.into()],
                        },
                        invocations: 0,
                    }
                },
            )
            .collect();
        Self {
            fixture: SyntheticFixture::Rich(Mutex::new(elements)),
        }
    }

    /// 创建仅包含全屏窗格的场景，用于验证稀疏控件树的视觉降级。
    pub fn sparse() -> Self {
        Self {
            fixture: SyntheticFixture::Sparse,
        }
    }

    /// 创建立即返回超时状态和空控件列表的场景。
    pub fn timed_out() -> Self {
        Self {
            fixture: SyntheticFixture::TimedOut,
        }
    }

    /// 根据快照中的标识找到合成控件，并在持锁期间完成写入或触发记录。
    fn update_element(
        &self,
        element: &UiElementNode,
        update: impl FnOnce(&mut SyntheticElement) -> bool,
    ) -> Result<bool, String> {
        let SyntheticFixture::Rich(elements) = &self.fixture else {
            return Ok(false);
        };
        let mut elements = elements
            .lock()
            .map_err(|_| "合成控件树状态不可用".to_owned())?;
        Ok(elements
            .iter_mut()
            .find(|candidate| {
                candidate.node.element_id == element.element_id && candidate.node.enabled
            })
            .is_some_and(update))
    }
}

impl UiTreeProvider for SyntheticUiTreeProvider {
    fn capture_ui_tree(
        &self,
        monitor: &MonitorInfo,
        options: &HybridObserveOptions,
    ) -> UiTreeSnapshot {
        let elements = match &self.fixture {
            SyntheticFixture::TimedOut => {
                return UiTreeSnapshot {
                    status: UiTreeStatus::TimedOut,
                    ..UiTreeSnapshot::default()
                };
            }
            SyntheticFixture::Sparse => vec![UiElementNode {
                element_id: "e1".into(),
                control_type: "Pane".into(),
                name: String::new(),
                automation_id: None,
                value: None,
                is_password: false,
                enabled: true,
                focused: false,
                interactive: false,
                rect: UiElementRect {
                    width: monitor.width,
                    height: monitor.height,
                    ..UiElementRect::default()
                },
                image_rect: None,
                patterns: Vec::new(),
            }],
            SyntheticFixture::Rich(elements) => {
                let Ok(elements) = elements.lock() else {
                    return UiTreeSnapshot {
                        status: UiTreeStatus::Unavailable,
                        ..UiTreeSnapshot::default()
                    };
                };
                elements
                    .iter()
                    .map(|element| {
                        let mut node = element.node.clone();
                        let (x, width) =
                            scale_synthetic_span(node.rect.x, node.rect.width, monitor.width);
                        let (y, height) =
                            scale_synthetic_span(node.rect.y, node.rect.height, monitor.height);
                        node.rect = UiElementRect {
                            x,
                            y,
                            width,
                            height,
                        };
                        node
                    })
                    .collect()
            }
        };
        let total_visited = elements.len() as u32;
        let limit = usize::from(options.max_ui_nodes);
        let filtered_for_truncation = filter_ui_elements_by_query(elements.clone(), options.query.as_deref());
        let truncated = filtered_for_truncation.len() > limit;
        let elements = prioritize_and_compact_elements(elements, limit, options.query.as_deref());
        UiTreeSnapshot {
            status: classify_ui_tree_status(&elements),
            window_title: Some("Telekin Demo Workspace".into()),
            total_visited,
            truncated,
            elements,
            ..UiTreeSnapshot::default()
        }
    }

    fn try_invoke_element(
        &self,
        _monitor: &MonitorInfo,
        element: &UiElementNode,
    ) -> Result<bool, String> {
        self.update_element(element, |candidate| {
            let supported =
                candidate.node.patterns.iter().any(|pattern| {
                    matches!(pattern.as_str(), "invoke" | "toggle" | "selection_item")
                });
            if supported {
                candidate.invocations = candidate.invocations.saturating_add(1);
            }
            supported
        })
    }

    fn try_set_element_value(
        &self,
        _monitor: &MonitorInfo,
        element: &UiElementNode,
        text: &str,
    ) -> Result<bool, String> {
        self.update_element(element, |candidate| {
            let supported = candidate
                .node
                .patterns
                .iter()
                .any(|pattern| pattern == "value");
            if supported && !candidate.node.is_password {
                candidate.node.value = Some(sanitize_ui_text(text, 256));
            }
            supported
        })
    }
}

/// 将合成布局的一个百分比区间换算为显示器内的像素位置和长度。
fn scale_synthetic_span(start: i32, length: u32, pixels: u32) -> (i32, u32) {
    let pixels = u64::from(pixels.min(i32::MAX as u32));
    let offset = pixels * start as u64 / 100;
    let span = (pixels * u64::from(length) / 100)
        .max(1)
        .min(pixels - offset);
    (offset as i32, span as u32)
}

/// 当前平台的 UIA 占位实现，用于向调用方报告平台能力。
#[cfg(not(windows))]
#[derive(Default)]
pub struct WindowsUiaProvider;

#[cfg(not(windows))]
impl WindowsUiaProvider {
    /// 创建当前平台的 UIA 提供器。
    pub fn new() -> Self {
        Self
    }
}

#[cfg(not(windows))]
impl UiTreeProvider for WindowsUiaProvider {
    fn capture_ui_tree(
        &self,
        _monitor: &MonitorInfo,
        _options: &HybridObserveOptions,
    ) -> UiTreeSnapshot {
        UiTreeSnapshot {
            status: UiTreeStatus::UnsupportedPlatform,
            ..UiTreeSnapshot::default()
        }
    }

    fn try_invoke_element(
        &self,
        _monitor: &MonitorInfo,
        _element: &UiElementNode,
    ) -> Result<bool, String> {
        Ok(false)
    }

    fn try_set_element_value(
        &self,
        _monitor: &MonitorInfo,
        _element: &UiElementNode,
        _text: &str,
    ) -> Result<bool, String> {
        Ok(false)
    }
}

#[cfg(windows)]
pub use windows_uia::WindowsUiaProvider;

#[cfg(windows)]
mod windows_uia {
    use std::{
        collections::VecDeque,
        sync::{
            OnceLock,
            mpsc::{self, RecvTimeoutError, Sender},
        },
        thread,
        time::{Duration, Instant},
    };

    use telekin_protocol::validate_point_in_bounds;
    use windows::{
        Win32::{
            Foundation::{E_NOINTERFACE, E_NOTIMPL, E_POINTER, POINT, RECT},
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            UI::{
                Accessibility::*,
                WindowsAndMessaging::{
                    GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
                },
            },
        },
        core::{BSTR, Interface},
    };

    use super::*;

    const ACTION_TIMEOUT: Duration = Duration::from_millis(250);
    const MAX_DEPTH: usize = 8;
    const MAX_VISITED: u32 = 1200;
    const ACTION_TIMED_OUT: &str = "Windows UIA 原生操作超时，执行结果未知";

    // 队列只传输请求与普通数据。IUIAutomation 和所有派生接口留在同一个 COM 线程。
    type Job = Box<dyn FnOnce(&IUIAutomation) + Send>;

    /// 使用按需启动的专用 MTA 线程采集 Windows UIA 并执行控件的原生操作。
    pub struct WindowsUiaProvider {
        worker: OnceLock<Option<Sender<Job>>>,
    }

    impl Default for WindowsUiaProvider {
        fn default() -> Self {
            Self::new()
        }
    }

    impl WindowsUiaProvider {
        /// 创建 Windows UIA 提供器，首次发起实际 UIA 请求时再惰性启动 MTA 工作线程，
        /// 避免未触发 UIA 或立即被替身替换时并发创建/销毁多个 `CUIAutomation` COM 实例。
        pub fn new() -> Self {
            Self {
                worker: OnceLock::new(),
            }
        }

        #[cfg(test)]
        pub(super) fn is_worker_initialized(&self) -> bool {
            self.worker.get().is_some()
        }

        fn spawn_worker() -> Option<Sender<Job>> {
            let (send, receive) = mpsc::channel::<Job>();
            thread::Builder::new()
                .name("telekin-uia-worker".into())
                .spawn(move || {
                    // SAFETY: 此线程拥有独立的 MTA，并由 ComApartment 配对反初始化。
                    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
                        return;
                    }
                    let _apartment = ComApartment;
                    // SAFETY: MTA 已初始化，COM 对象只由本线程持有和调用。
                    let Ok(automation) = (unsafe {
                        CoCreateInstance::<_, IUIAutomation>(
                            &CUIAutomation,
                            None,
                            CLSCTX_INPROC_SERVER,
                        )
                    }) else {
                        return;
                    };
                    for job in receive {
                        job(&automation);
                    }
                })
                .ok()
                .map(|_| send)
        }

        /// 按同一个绝对期限约束排队和等待，过期请求在工作线程上直接丢弃。
        fn request<T: Send + 'static>(
            &self,
            deadline: Instant,
            run: impl FnOnce(&IUIAutomation, Instant) -> T + Send + 'static,
        ) -> Result<T, RecvTimeoutError> {
            let worker = self
                .worker
                .get_or_init(Self::spawn_worker)
                .as_ref()
                .ok_or(RecvTimeoutError::Disconnected)?;
            let (respond, receive) = mpsc::sync_channel(1);
            worker
                .send(Box::new(move |automation| {
                    if Instant::now() < deadline {
                        let _ = respond.send(run(automation, deadline));
                    }
                }))
                .map_err(|_| RecvTimeoutError::Disconnected)?;
            match receive.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                result if Instant::now() < deadline => result,
                _ => Err(RecvTimeoutError::Timeout),
            }
        }

        /// 将已观测矩形的中心点转换为桌面坐标，并在工作线程上命中控件。
        fn act_at_element(
            &self,
            monitor: &MonitorInfo,
            element: &UiElementNode,
            act: impl FnOnce(&IUIAutomationElement, Instant) -> Result<bool, String> + Send + 'static,
        ) -> Result<bool, String> {
            let deadline = Instant::now() + ACTION_TIMEOUT;
            let center = element.rect.center();
            validate_point_in_bounds(center, monitor.width, monitor.height)
                .map_err(|_| "UIA 控件中心超出显示器范围".to_owned())?;
            let point = POINT {
                x: monitor
                    .left
                    .checked_add(center.x)
                    .ok_or("UIA 桌面横坐标溢出")?,
                y: monitor
                    .top
                    .checked_add(center.y)
                    .ok_or("UIA 桌面纵坐标溢出")?,
            };
            self.request(deadline, move |automation, deadline| {
                // SAFETY: 对象和命中的元素均留在已初始化的 MTA 线程上。
                let target =
                    unsafe { automation.ElementFromPoint(point) }.map_err(|err| err.to_string())?;
                check_action_deadline(deadline)?;
                // SAFETY: 读取当前命中控件的属性，接口归本线程所有。
                if !unsafe { target.CurrentIsEnabled() }
                    .map_err(|err| err.to_string())?
                    .as_bool()
                {
                    return Ok(false);
                }
                act(&target, deadline)
            })
            .map_err(|err| match err {
                RecvTimeoutError::Timeout => ACTION_TIMED_OUT.to_owned(),
                RecvTimeoutError::Disconnected => "Windows UIA 工作线程不可用".to_owned(),
            })?
        }
    }

    impl UiTreeProvider for WindowsUiaProvider {
        fn capture_ui_tree(
            &self,
            monitor: &MonitorInfo,
            options: &HybridObserveOptions,
        ) -> UiTreeSnapshot {
            let started = Instant::now();
            let options = options.sanitized();
            let timeout = Duration::from_millis(options.ui_timeout_ms.into());
            let monitor = monitor.clone();
            let mut snapshot = match self.request(started + timeout, move |automation, deadline| {
                capture_foreground(automation, &monitor, &options, deadline)
            }) {
                Ok(snapshot) => snapshot,
                Err(err) => UiTreeSnapshot {
                    status: match err {
                        RecvTimeoutError::Timeout => UiTreeStatus::TimedOut,
                        RecvTimeoutError::Disconnected => UiTreeStatus::Unavailable,
                    },
                    ..UiTreeSnapshot::default()
                },
            };
            snapshot.capture_ms = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
            snapshot
        }

        fn try_invoke_element(
            &self,
            monitor: &MonitorInfo,
            element: &UiElementNode,
        ) -> Result<bool, String> {
            self.act_at_element(monitor, element, invoke)
        }

        fn try_set_element_value(
            &self,
            monitor: &MonitorInfo,
            element: &UiElementNode,
            text: &str,
        ) -> Result<bool, String> {
            let text = text.to_owned();
            self.act_at_element(monitor, element, move |target, deadline| {
                set_value(target, &text, deadline)
            })
        }
    }

    struct ComApartment;

    impl Drop for ComApartment {
        fn drop(&mut self) {
            // SAFETY: 配对本线程成功执行的 CoInitializeEx，且 UIA 接口已先行释放。
            unsafe { CoUninitialize() };
        }
    }

    /// 搜集窗口基本信息，并按 Control View 的广度优先顺序采集可见控件。
    fn capture_foreground(
        automation: &IUIAutomation,
        monitor: &MonitorInfo,
        options: &HybridObserveOptions,
        deadline: Instant,
    ) -> UiTreeSnapshot {
        let unavailable = UiTreeSnapshot {
            status: UiTreeStatus::Unavailable,
            ..UiTreeSnapshot::default()
        };
        // SAFETY: Win32 查询使用前台窗口句柄和有效的栈缓冲区。UIA 由当前 MTA 线程拥有。
        let (root, walker, window_title, process_id) = unsafe {
            let window = GetForegroundWindow();
            if window.is_invalid() {
                return unavailable;
            }
            let mut title_buffer = [0; 1024];
            let title_len = GetWindowTextW(window, &mut title_buffer).max(0) as usize;
            let title =
                sanitize_ui_text(&String::from_utf16_lossy(&title_buffer[..title_len]), 256);
            let mut process_id = 0;
            GetWindowThreadProcessId(window, Some(&mut process_id));
            let Some(root) = read_before(deadline, || automation.ElementFromHandle(window)) else {
                return unavailable;
            };
            let Some(walker) = read_before(deadline, || automation.ControlViewWalker()) else {
                return unavailable;
            };
            (
                root,
                walker,
                (!title.is_empty()).then_some(title),
                (process_id != 0).then_some(process_id),
            )
        };
        let mut snapshot = UiTreeSnapshot {
            window_title,
            process_id,
            ..UiTreeSnapshot::default()
        };
        let max_nodes = usize::from(options.max_ui_nodes);
        // 候选池上限放宽到 max_nodes 的 3 倍（上限 MAX_VISITED），先多收候选再按交互优先级筛选配额，
        // 避免非交互容器（Pane/Group）把 64 个名额吃满导致真正的按钮/输入框一个都没进结果。
        let candidate_cap = max_nodes.saturating_mul(3).min(MAX_VISITED as usize).max(max_nodes);
        let mut pending = VecDeque::from([(root, 0)]);
        while let Some((element, depth)) = pending.pop_front() {
            if Instant::now() >= deadline {
                break;
            }
            snapshot.total_visited += 1;
            if let Some(mut node) = describe_element(&element, monitor, deadline) {
                // 此处暂存插入序号，最终排序过滤后再统一分配紧凑连续的 element_id。
                node.element_id = snapshot.elements.len().to_string();
                snapshot.elements.push(node);
            }

            // 同层兄弟紧随当前节点，子节点排在本层之后。每组只预取一个节点。
            // SAFETY: walker 和 element 都属于当前工作线程的 COM 单元。
            unsafe {
                if depth > 0
                    && let Some(sibling) =
                        read_before(deadline, || walker.GetNextSiblingElement(&element))
                {
                    pending.push_front((sibling, depth));
                }
                if let Some(child) = read_before(deadline, || walker.GetFirstChildElement(&element))
                {
                    if depth == MAX_DEPTH {
                        snapshot.truncated = true;
                    } else {
                        pending.push_back((child, depth + 1));
                    }
                }
            }
            if snapshot.total_visited == MAX_VISITED || snapshot.elements.len() >= candidate_cap {
                snapshot.truncated |= !pending.is_empty();
                break;
            }
        }
        if Instant::now() >= deadline {
            return UiTreeSnapshot {
                status: UiTreeStatus::TimedOut,
                ..UiTreeSnapshot::default()
            };
        }
        snapshot.elements =
            prioritize_and_compact_elements(snapshot.elements, max_nodes, options.query.as_deref());
        snapshot.status = classify_ui_tree_status(&snapshot.elements);
        snapshot
    }

    /// 只在期限内发出下一次属性或导航读取。单次 COM 调用由目标应用响应。
    fn read_before<T>(
        deadline: Instant,
        read: impl FnOnce() -> windows::core::Result<T>,
    ) -> Option<T> {
        if Instant::now() >= deadline {
            return None;
        }
        read().ok()
    }

    /// 将可见控件转为协议节点。密码属性读取失败时也屏蔽文本值。
    fn describe_element(
        element: &IUIAutomationElement,
        monitor: &MonitorInfo,
        deadline: Instant,
    ) -> Option<UiElementNode> {
        // SAFETY: 此函数仅由拥有 element 的 MTA 线程调用。
        unsafe {
            let is_password = read_before(deadline, || element.CurrentIsPassword())
                .is_none_or(|value| value.as_bool());
            if read_before(deadline, || element.CurrentIsOffscreen())?.as_bool() {
                return None;
            }
            let rect = relative_rect(
                read_before(deadline, || element.CurrentBoundingRectangle())?,
                monitor,
            )?;
            let control_type =
                control_type_name(read_before(deadline, || element.CurrentControlType())?);
            let name = read_before(deadline, || element.CurrentName())
                .map_or_else(String::new, |value| {
                    sanitize_ui_text(&value.to_string(), 256)
                });
            let automation_id = read_before(deadline, || element.CurrentAutomationId())
                .map(|value| sanitize_ui_text(&value.to_string(), 256))
                .filter(|value| !value.is_empty());
            let enabled = read_before(deadline, || element.CurrentIsEnabled())
                .is_some_and(|value| value.as_bool());
            let focused = read_before(deadline, || element.CurrentHasKeyboardFocus())
                .is_some_and(|value| value.as_bool());
            let mut patterns = Vec::new();
            for (id, name) in [
                (UIA_InvokePatternId, "invoke"),
                (UIA_TogglePatternId, "toggle"),
                (UIA_SelectionItemPatternId, "selection_item"),
            ] {
                if read_before(deadline, || element.GetCurrentPattern(id)).is_some() {
                    patterns.push(name.to_owned());
                }
            }
            let value_pattern = read_before(deadline, || {
                element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            });
            if value_pattern.is_some() {
                patterns.push("value".to_owned());
            }
            // 只有明确标记为非密码的文本类控件才允许读取 CurrentValue。
            let value = if !is_password && matches!(control_type, "Edit" | "ComboBox" | "Document")
            {
                value_pattern
                    .and_then(|pattern| read_before(deadline, || pattern.CurrentValue()))
                    .map(|value| sanitize_ui_text(&value.to_string(), 256))
            } else {
                None
            };
            let interactive = !patterns.is_empty()
                || matches!(
                    control_type,
                    "Button"
                        | "SplitButton"
                        | "Edit"
                        | "CheckBox"
                        | "RadioButton"
                        | "ComboBox"
                        | "MenuItem"
                        | "TabItem"
                        | "ListItem"
                        | "TreeItem"
                        | "Hyperlink"
                        | "Slider"
                        | "Spinner"
                        | "ScrollBar"
                );
            Some(UiElementNode {
                element_id: String::new(),
                control_type: control_type.to_owned(),
                name,
                automation_id,
                value,
                is_password,
                enabled,
                focused,
                interactive,
                rect,
                image_rect: None,
                patterns,
            })
        }
    }

    /// 保留与显示器相交的矩形，将虚拟桌面坐标转换成显示器相对坐标。
    fn relative_rect(rect: RECT, monitor: &MonitorInfo) -> Option<UiElementRect> {
        let left = i64::from(rect.left) - i64::from(monitor.left);
        let top = i64::from(rect.top) - i64::from(monitor.top);
        let right = i64::from(rect.right) - i64::from(monitor.left);
        let bottom = i64::from(rect.bottom) - i64::from(monitor.top);
        if left >= right
            || top >= bottom
            || right <= 0
            || bottom <= 0
            || monitor.width == 0
            || monitor.height == 0
            || left >= i64::from(monitor.width)
            || top >= i64::from(monitor.height)
        {
            return None;
        }
        Some(UiElementRect {
            x: i32::try_from(left).ok()?,
            y: i32::try_from(top).ok()?,
            width: u32::try_from(right - left).ok()?,
            height: u32::try_from(bottom - top).ok()?,
        })
    }

    /// 统一 UIA 类型名称，避免本地化名称影响查询和控件识别。
    fn control_type_name(id: UIA_CONTROLTYPE_ID) -> &'static str {
        const NAMES: &[(UIA_CONTROLTYPE_ID, &str)] = &[
            (UIA_ButtonControlTypeId, "Button"),
            (UIA_CalendarControlTypeId, "Calendar"),
            (UIA_CheckBoxControlTypeId, "CheckBox"),
            (UIA_ComboBoxControlTypeId, "ComboBox"),
            (UIA_EditControlTypeId, "Edit"),
            (UIA_HyperlinkControlTypeId, "Hyperlink"),
            (UIA_ImageControlTypeId, "Image"),
            (UIA_ListItemControlTypeId, "ListItem"),
            (UIA_ListControlTypeId, "List"),
            (UIA_MenuControlTypeId, "Menu"),
            (UIA_MenuBarControlTypeId, "MenuBar"),
            (UIA_MenuItemControlTypeId, "MenuItem"),
            (UIA_ProgressBarControlTypeId, "ProgressBar"),
            (UIA_RadioButtonControlTypeId, "RadioButton"),
            (UIA_ScrollBarControlTypeId, "ScrollBar"),
            (UIA_SliderControlTypeId, "Slider"),
            (UIA_SpinnerControlTypeId, "Spinner"),
            (UIA_StatusBarControlTypeId, "StatusBar"),
            (UIA_TabControlTypeId, "Tab"),
            (UIA_TabItemControlTypeId, "TabItem"),
            (UIA_TextControlTypeId, "Text"),
            (UIA_ToolBarControlTypeId, "ToolBar"),
            (UIA_ToolTipControlTypeId, "ToolTip"),
            (UIA_TreeControlTypeId, "Tree"),
            (UIA_TreeItemControlTypeId, "TreeItem"),
            (UIA_GroupControlTypeId, "Group"),
            (UIA_ThumbControlTypeId, "Thumb"),
            (UIA_DataGridControlTypeId, "DataGrid"),
            (UIA_DataItemControlTypeId, "DataItem"),
            (UIA_DocumentControlTypeId, "Document"),
            (UIA_SplitButtonControlTypeId, "SplitButton"),
            (UIA_WindowControlTypeId, "Window"),
            (UIA_PaneControlTypeId, "Pane"),
            (UIA_HeaderControlTypeId, "Header"),
            (UIA_HeaderItemControlTypeId, "HeaderItem"),
            (UIA_TableControlTypeId, "Table"),
            (UIA_TitleBarControlTypeId, "TitleBar"),
            (UIA_SeparatorControlTypeId, "Separator"),
            (UIA_SemanticZoomControlTypeId, "SemanticZoom"),
            (UIA_AppBarControlTypeId, "AppBar"),
        ];
        NAMES
            .iter()
            .find_map(|&(control_type, name)| (id == control_type).then_some(name))
            .unwrap_or("Custom")
    }

    fn check_action_deadline(deadline: Instant) -> Result<(), String> {
        if Instant::now() >= deadline {
            Err(ACTION_TIMED_OUT.to_owned())
        } else {
            Ok(())
        }
    }

    /// 将缺少 Pattern 映射为可回退的结果，并保留其他 COM 错误。
    fn action_pattern<T: Interface>(
        element: &IUIAutomationElement,
        id: UIA_PATTERN_ID,
        deadline: Instant,
    ) -> Result<Option<T>, String> {
        check_action_deadline(deadline)?;
        // SAFETY: element 和返回的接口都由当前 MTA 工作线程持有。
        match unsafe { element.GetCurrentPatternAs::<T>(id) } {
            Ok(pattern) => Ok(Some(pattern)),
            // windows 0.58 将 COM 成功返回的空接口包装成错误，其状态码为 S_OK。
            Err(err)
                if err.code().is_ok()
                    || matches!(err.code(), E_NOINTERFACE | E_NOTIMPL | E_POINTER)
                    || err.code().0 as u32 == UIA_E_NOTSUPPORTED =>
            {
                Ok(None)
            }
            Err(err) => Err(err.to_string()),
        }
    }

    /// 按 Invoke、Toggle、SelectionItem 的优先级选择受支持的原生动作。
    fn invoke(element: &IUIAutomationElement, deadline: Instant) -> Result<bool, String> {
        // SAFETY: 各 Pattern 均来自工作线程当前命中的 UIA 元素。
        unsafe {
            if let Some(pattern) = action_pattern::<IUIAutomationInvokePattern>(
                element,
                UIA_InvokePatternId,
                deadline,
            )? {
                check_action_deadline(deadline)?;
                pattern.Invoke().map_err(|err| err.to_string())?;
            } else if let Some(pattern) = action_pattern::<IUIAutomationTogglePattern>(
                element,
                UIA_TogglePatternId,
                deadline,
            )? {
                check_action_deadline(deadline)?;
                pattern.Toggle().map_err(|err| err.to_string())?;
            } else if let Some(pattern) = action_pattern::<IUIAutomationSelectionItemPattern>(
                element,
                UIA_SelectionItemPatternId,
                deadline,
            )? {
                check_action_deadline(deadline)?;
                pattern.Select().map_err(|err| err.to_string())?;
            } else {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// 在 Value Pattern 可写时提交文字。只读控件交由调用方决定回退方式。
    fn set_value(
        element: &IUIAutomationElement,
        text: &str,
        deadline: Instant,
    ) -> Result<bool, String> {
        let Some(pattern) =
            action_pattern::<IUIAutomationValuePattern>(element, UIA_ValuePatternId, deadline)?
        else {
            return Ok(false);
        };
        check_action_deadline(deadline)?;
        // SAFETY: Pattern 属于当前 MTA。BSTR 在同步写入期间保持有效。
        unsafe {
            if pattern
                .CurrentIsReadOnly()
                .map_err(|err| err.to_string())?
                .as_bool()
            {
                return Ok(false);
            }
            let text = BSTR::from(text);
            check_action_deadline(deadline)?;
            pattern.SetValue(&text).map_err(|err| err.to_string())?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor() -> MonitorInfo {
        MonitorInfo {
            index: 1,
            name: "测试显示器".into(),
            width: 1280,
            height: 720,
            left: -1280,
            top: -40,
            primary: false,
        }
    }

    #[test]
    fn sanitizes_controls_whitespace_and_unicode_length() {
        assert_eq!(sanitize_ui_text(" \t搜索\0\n　🦀abc\r ", 6), "搜索 🦀ab");
        assert_eq!(sanitize_ui_text("ab  cd", 3), "ab");
        assert_eq!(sanitize_ui_text("🦀", 0), "");
        assert_eq!(sanitize_ui_text("\t\0\r", 8), "");
    }

    #[test]
    fn redacts_password_value_and_preserves_normal_text() {
        assert_eq!(redact_password_value(true, Some("机密".into())), None);
        assert_eq!(redact_password_value(true, None), None);
        assert_eq!(
            redact_password_value(false, Some("普通值".into())),
            Some("普通值".into())
        );
        assert_eq!(redact_password_value(false, None), None);
    }

    #[test]
    fn classifies_using_only_enabled_interactive_nodes() {
        let tree = SyntheticUiTreeProvider::rich()
            .capture_ui_tree(&monitor(), &HybridObserveOptions::default());
        assert_eq!(
            classify_ui_tree_status(&tree.elements[..4]),
            UiTreeStatus::Ok
        );
        let mut elements = tree.elements[..5].to_vec();
        elements[0].enabled = false;
        elements[1].interactive = false;
        assert_eq!(classify_ui_tree_status(&elements), UiTreeStatus::Sparse);
        assert_eq!(classify_ui_tree_status(&[]), UiTreeStatus::Sparse);
    }

    #[test]
    fn matches_query_fields_without_changing_ids_or_order() {
        let elements = SyntheticUiTreeProvider::rich()
            .capture_ui_tree(&monitor(), &HybridObserveOptions::default())
            .elements;
        for (query, expected) in [
            ("搜索", vec!["e1"]),
            ("bUtToN", vec!["e2", "e3", "e6"]),
            (" DRAFT ", vec!["e3"]),
            (" E5 ", vec!["e5"]),
            ("absent", vec![]),
        ] {
            let matched = filter_ui_elements_by_query(elements.clone(), Some(query));
            let ids: Vec<_> = matched
                .iter()
                .map(|node| node.element_id.as_str())
                .collect();
            assert_eq!(ids, expected);
        }
        assert_eq!(
            filter_ui_elements_by_query(elements.clone(), Some(" \t")),
            elements
        );
        let mut named = elements[..1].to_vec();
        named[0].name = "Äccount".into();
        assert_eq!(
            filter_ui_elements_by_query(named.clone(), Some("äCC")),
            named
        );
    }

    #[test]
    fn rich_fixture_keeps_safe_values_and_records_invocations() {
        let provider = SyntheticUiTreeProvider::rich();
        let monitor = monitor();
        let options = HybridObserveOptions::default();
        let tree = provider.capture_ui_tree(&monitor, &options);
        assert_eq!(tree.status, UiTreeStatus::Ok);
        assert_eq!(tree.window_title.as_deref(), Some("Telekin Demo Workspace"));
        assert!(tree.elements.len() >= 6);
        for element in &tree.elements {
            let rect = element.rect;
            assert!(element.interactive);
            assert!(rect.x >= 0 && rect.y >= 0 && rect.width > 0 && rect.height > 0);
            assert!(rect.x as u32 + rect.width <= monitor.width);
            assert!(rect.y as u32 + rect.height <= monitor.height);
        }
        let search = &tree.elements[0];
        let button = &tree.elements[1];
        let checkbox = &tree.elements[3];
        let password = &tree.elements[4];
        assert!(password.is_password);
        assert_eq!(password.value, None);
        assert_eq!(
            provider.try_set_element_value(&monitor, search, " 差旅\t报销 "),
            Ok(true)
        );
        assert_eq!(
            provider.try_set_element_value(&monitor, button, "文本"),
            Ok(false)
        );
        assert_eq!(
            provider.try_set_element_value(&monitor, password, "不可见的口令"),
            Ok(true)
        );
        assert_eq!(provider.try_invoke_element(&monitor, button), Ok(true));
        assert_eq!(provider.try_invoke_element(&monitor, checkbox), Ok(true));
        assert_eq!(provider.try_invoke_element(&monitor, search), Ok(false));
        let updated = provider.capture_ui_tree(&monitor, &options);
        assert_eq!(updated.elements[0].value.as_deref(), Some("差旅 报销"));
        assert_eq!(updated.elements[4].value, None);
        let SyntheticFixture::Rich(elements) = &provider.fixture else {
            unreachable!()
        };
        let elements = elements.lock().unwrap();
        assert_eq!(elements[1].invocations, 1);
        assert_eq!(elements[3].invocations, 1);
    }

    #[test]
    fn synthetic_capture_respects_query_and_limit() {
        let tree = default_ui_tree_provider(true).capture_ui_tree(
            &monitor(),
            &HybridObserveOptions {
                query: Some("BUTTON".into()),
                max_ui_nodes: 1,
                ..HybridObserveOptions::default()
            },
        );
        assert_eq!(tree.status, UiTreeStatus::Sparse);
        assert!(tree.truncated);
        assert_eq!(tree.elements.len(), 1);
        assert_eq!(tree.elements[0].element_id, "e1");
        assert_eq!(tree.elements[0].name, "提交报销");
    }

    #[test]
    fn interactive_elements_take_priority_over_non_interactive_containers() {
        let make = |id: &str, ty: &str, name: &str, interactive: bool| UiElementNode {
            element_id: id.into(),
            control_type: ty.into(),
            name: name.into(),
            automation_id: None,
            value: None,
            is_password: false,
            enabled: true,
            focused: false,
            interactive,
            rect: UiElementRect { x: 0, y: 0, width: 20, height: 20 },
            image_rect: None,
            patterns: if interactive { vec!["invoke".into()] } else { vec![] },
        };
        // 先放 6 个无名称非交互容器，再放 4 个交互按钮，限额 4 个时必须全部保留按钮并紧凑编号。
        let mut nodes = Vec::new();
        for i in 0..6 {
            nodes.push(make(&format!("raw{i}"), "Pane", "", false));
        }
        for i in 0..4 {
            nodes.push(make(&format!("btn{i}"), "Button", &format!("按钮{i}"), true));
        }
        let out = prioritize_and_compact_elements(nodes, 4, None);
        assert_eq!(out.len(), 4);
        assert!(out.iter().all(|n| n.control_type == "Button"));
        let ids: Vec<&str> = out.iter().map(|n| n.element_id.as_str()).collect();
        assert_eq!(ids, vec!["e1", "e2", "e3", "e4"]);
    }

    #[test]
    fn sparse_and_timed_out_fixtures_report_distinct_statuses() {
        let monitor = monitor();
        let options = HybridObserveOptions::default();
        let sparse = SyntheticUiTreeProvider::sparse().capture_ui_tree(&monitor, &options);
        assert_eq!(sparse.status, UiTreeStatus::Sparse);
        assert_eq!(sparse.elements.len(), 1);
        let pane = &sparse.elements[0];
        assert_eq!(pane.control_type, "Pane");
        assert_eq!(
            pane.rect,
            UiElementRect {
                x: 0,
                y: 0,
                width: monitor.width,
                height: monitor.height
            }
        );
        let timed_out = SyntheticUiTreeProvider::timed_out().capture_ui_tree(&monitor, &options);
        assert_eq!(timed_out.status, UiTreeStatus::TimedOut);
        assert!(timed_out.elements.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn windows_uia_provider_defers_worker_spawn_until_first_request() {
        let handles: Vec<_> = (0..16)
            .map(|_| {
                std::thread::spawn(|| {
                    let provider = WindowsUiaProvider::new();
                    assert!(!provider.is_worker_initialized());
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn native_provider_reports_unsupported_platform() {
        let monitor = monitor();
        let provider = default_ui_tree_provider(false);
        let options = HybridObserveOptions::default();
        assert_eq!(
            provider.capture_ui_tree(&monitor, &options).status,
            UiTreeStatus::UnsupportedPlatform
        );
        let synthetic = SyntheticUiTreeProvider::rich().capture_ui_tree(&monitor, &options);
        assert_eq!(
            provider.try_invoke_element(&monitor, &synthetic.elements[1]),
            Ok(false)
        );
        assert_eq!(
            provider.try_set_element_value(&monitor, &synthetic.elements[0], "文本"),
            Ok(false)
        );
    }
}
