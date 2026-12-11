//! Windows 双向剪贴板同步模块。
//!
//! 职责：
//! - 通过 Win32 `CF_UNICODETEXT` 读取与写入系统剪贴板文本；
//! - 借助 `GetClipboardSequenceNumber()` 轻量轮询变化，仅在序号变化时读取内容；
//! - 使用 `sha2` 计算文本摘要，结合系统剪贴板序号抑制远程写入回环。
//!
//! 仅桥接纯文本和本地变更序号，WebRTC 会话负责传输与轮询节拍。

use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};

/// 单次剪贴板文本同步最大字节数（限制 256 KiB，防止误复制巨型文本阻塞 DataChannel）。
pub const MAX_CLIPBOARD_BYTES: usize = 256 * 1024;

/// 计算剪贴板文本内容摘要，用于防回环去重。
pub fn hash_clipboard_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hex::encode(hasher.finalize())
}

/// 剪贴板双向状态协调器（线程安全，供接收远端写入与本地轮询任务共享）。
#[derive(Clone)]
pub struct ClipboardBridge {
    enabled: bool,
    state: Arc<Mutex<ClipboardSyncState>>,
}

/// 跟踪最近处理的内容和系统序号，并维护独立的本地出站序号。
struct ClipboardSyncState {
    last_hash: Option<String>,
    last_seq_num: u32,
    outbound_seq: u64,
}

impl ClipboardBridge {
    /// 创建剪贴板桥接器并记录当前系统剪贴板序号，避免建连瞬间误推送历史剪贴板。
    pub fn new(enabled: bool) -> Self {
        let initial_seq = if enabled {
            platform::sequence_number()
        } else {
            0
        };
        let initial_hash = if enabled {
            platform::read_text().ok().flatten().map(|t| hash_clipboard_text(&t))
        } else {
            None
        };
        Self {
            enabled,
            state: Arc::new(Mutex::new(ClipboardSyncState {
                last_hash: initial_hash,
                last_seq_num: initial_seq,
                outbound_seq: 0,
            })),
        }
    }

    /// 写入远端文本并记录摘要和新系统序号，避免本地轮询反向回传。
    /// 禁用、超限或与最近摘要相同时返回 `Ok(false)`，写入成功返回 `Ok(true)`，系统或锁异常返回错误。
    pub fn apply_remote_text(&self, text: &str) -> Result<bool, String> {
        if !self.enabled || text.len() > MAX_CLIPBOARD_BYTES {
            return Ok(false);
        }
        let incoming_hash = hash_clipboard_text(text);
        {
            let guard = self.state.lock().map_err(|_| "剪贴板状态锁异常".to_string())?;
            if guard.last_hash.as_deref() == Some(incoming_hash.as_str()) {
                return Ok(false);
            }
        }

        platform::write_text(text)?;

        let mut guard = self.state.lock().map_err(|_| "剪贴板状态锁异常".to_string())?;
        guard.last_hash = Some(incoming_hash);
        guard.last_seq_num = platform::sequence_number();
        Ok(true)
    }

    /// 系统序号变化时读取文本，过滤空文本、超限内容和已知摘要。
    /// 仅对需要发送的新文本递增出站序号并返回 `(seq, text)`。
    pub fn poll_local_change(&self) -> Option<(u64, String)> {
        if !self.enabled {
            return None;
        }
        let current_seq = platform::sequence_number();
        {
            let guard = self.state.lock().ok()?;
            if current_seq == guard.last_seq_num {
                return None;
            }
        }

        let text = match platform::read_text() {
            Ok(Some(t)) if !t.is_empty() && t.len() <= MAX_CLIPBOARD_BYTES => t,
            _ => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.last_seq_num = current_seq;
                }
                return None;
            }
        };

        let digest = hash_clipboard_text(&text);
        let mut guard = self.state.lock().ok()?;
        guard.last_seq_num = current_seq;
        if guard.last_hash.as_deref() == Some(digest.as_str()) {
            return None;
        }
        guard.last_hash = Some(digest);
        guard.outbound_seq += 1;
        Some((guard.outbound_seq, text))
    }
}

/// 在已知有效的 UTF-16 范围内查找终止符，缺少终止符时解码整个范围。
#[cfg(any(windows, test))]
fn decode_bounded_utf16_z(units: &[u16]) -> String {
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

#[cfg(windows)]
mod platform {
    use std::ptr::copy_nonoverlapping;

    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
        OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
    };

    use super::{MAX_CLIPBOARD_BYTES, decode_bounded_utf16_z};

    /// Win32 `CF_UNICODETEXT` 标准剪贴板格式常量。
    const CF_UNICODETEXT_FMT: u32 = 13;

    /// 返回 Win32 剪贴板序号，供轮询检测变化。
    pub fn sequence_number() -> u32 {
        unsafe { GetClipboardSequenceNumber() }
    }

    /// 短暂重试被其他进程占用的剪贴板，成功后由调用方负责关闭。
    fn open_clipboard_with_retry() -> Result<(), String> {
        for _ in 0..5 {
            if unsafe { OpenClipboard(HWND::default()).is_ok() } {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        Err("无法打开 Windows 系统剪贴板（可能正被其他进程占用）".to_string())
    }

    /// 锁定 `CF_UNICODETEXT` 内存并复制为 Rust 字符串。无可读文本时返回 `None`，打开失败时返回错误。
    pub fn read_text() -> Result<Option<String>, String> {
        open_clipboard_with_retry()?;
        let result = unsafe {
            let Ok(handle) = GetClipboardData(CF_UNICODETEXT_FMT) else {
                return finish_read(Ok(None));
            };
            if handle.is_invalid() {
                return finish_read(Ok(None));
            }
            let hglobal = HGLOBAL(handle.0);
            let byte_len = GlobalSize(hglobal);
            // 保留读取上限，且只读取句柄内完整的 UTF-16 单元。
            let max_u16 = (byte_len / size_of::<u16>()).min(MAX_CLIPBOARD_BYTES / 2);
            if max_u16 == 0 {
                return finish_read(Ok(None));
            }
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return finish_read(Ok(None));
            }
            let text = decode_bounded_utf16_z(std::slice::from_raw_parts(ptr, max_u16));
            let _ = GlobalUnlock(hglobal);
            Ok(Some(text))
        };
        finish_read(result)
    }

    /// 关闭剪贴板并转交原读取结果，所有成功打开后的读取分支均经过此处。
    fn finish_read(res: Result<Option<String>, String>) -> Result<Option<String>, String> {
        unsafe {
            let _ = CloseClipboard();
        }
        res
    }

    /// 将零结尾的 UTF-16 写入可移动全局内存，成功后把句柄所有权交给系统。
    /// 写入失败时释放仍由调用方持有的内存并返回错误。
    pub fn write_text(text: &str) -> Result<(), String> {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        wide.push(0);
        let byte_len = wide.len() * std::mem::size_of::<u16>();

        open_clipboard_with_retry()?;
        let write_result = unsafe {
            if let Err(err) = EmptyClipboard() {
                let _ = CloseClipboard();
                return Err(format!("清空系统剪贴板失败: {err}"));
            }
            let hglobal = match GlobalAlloc(GMEM_MOVEABLE, byte_len) {
                Ok(h) => h,
                Err(err) => {
                    let _ = CloseClipboard();
                    return Err(format!("分配剪贴板全局内存失败: {err}"));
                }
            };
            let dst = GlobalLock(hglobal) as *mut u16;
            if dst.is_null() {
                let _ = GlobalFree(hglobal);
                let _ = CloseClipboard();
                return Err("锁定剪贴板全局内存失败".to_string());
            }
            copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            let _ = GlobalUnlock(hglobal);

            match SetClipboardData(CF_UNICODETEXT_FMT, HANDLE(hglobal.0)) {
                Ok(_) => Ok(()),
                Err(err) => {
                    let _ = GlobalFree(hglobal);
                    Err(format!("写入系统剪贴板失败: {err}"))
                }
            }
        };
        unsafe {
            let _ = CloseClipboard();
        }
        write_result
    }
}

#[cfg(not(windows))]
mod platform {
    /// 返回固定序号供非 Windows 平台使用。
    pub fn sequence_number() -> u32 {
        0
    }
    /// 在非 Windows 平台返回空剪贴板。
    pub fn read_text() -> Result<Option<String>, String> {
        Ok(None)
    }
    /// 在非 Windows 平台接受写入请求并直接返回成功。
    pub fn write_text(_text: &str) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_bounded_utf16_with_or_without_terminator() {
        assert_eq!(decode_bounded_utf16_z(&[0x41, 0, 0x42]), "A");
        assert_eq!(decode_bounded_utf16_z(&[0x41, 0x597d]), "A好");
        assert_eq!(decode_bounded_utf16_z(&[0xd800]), "\u{fffd}");
        assert_eq!(decode_bounded_utf16_z(&[]), "");
    }

    #[test]
    fn clipboard_hash_is_deterministic_and_distinct() {
        assert_eq!(hash_clipboard_text("Telekin"), hash_clipboard_text("Telekin"));
        assert_ne!(hash_clipboard_text("Telekin"), hash_clipboard_text("telekin"));
    }
}
