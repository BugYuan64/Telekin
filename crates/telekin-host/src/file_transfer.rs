//! 远程文件传输接收端与二进制分片编解码模块。
//!
//! 职责：
//! - 编解码 `file_transfer` DataChannel 的二进制分片帧：`[u16 LE id_len][id_utf8][u64 LE offset][payload]`；
//! - 净化远端传入的文件名（防御路径穿越、控制字符与 Windows 保留设备名）；
//! - 管理临时 `.telekin.part` 写入、暂停/断点续传、冲突策略（重命名 / 覆盖 / 跳过）、完成时原子落盘及断连自动清理。

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use telekin_protocol::FileConflictPolicy;

/// 传输标识 UTF-8 字节长度上限。
pub const MAX_TRANSFER_ID_LEN: usize = 64;

/// 单个会话内允许同时接收的并发文件数量上限。
pub const MAX_CONCURRENT_TRANSFERS: usize = 8;

/// 单文件最大允许接收字节数（4 GiB）。
pub const MAX_SINGLE_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// 文件名最大字符数上限（避免触及 Windows 路径长度限制）。
const MAX_FILE_NAME_CHARS: usize = 180;

/// 将传输标识、字节偏移与载荷编码为 `file_transfer` 通道二进制帧。
///
/// 帧格式：`[u16 LE id_len][id_utf8 (1..=64 bytes)][u64 LE offset][payload bytes]`。
/// 当 `transfer_id` 为空或超过 64 字节时返回 `None`。
pub fn encode_file_chunk(transfer_id: &str, offset: u64, payload: &[u8]) -> Option<Vec<u8>> {
    let id_bytes = transfer_id.as_bytes();
    if id_bytes.is_empty() || id_bytes.len() > MAX_TRANSFER_ID_LEN {
        return None;
    }
    let id_len = u16::try_from(id_bytes.len()).ok()?;
    let mut out = Vec::with_capacity(2 + id_bytes.len() + 8 + payload.len());
    out.extend_from_slice(&id_len.to_le_bytes());
    out.extend_from_slice(id_bytes);
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(payload);
    Some(out)
}

/// 解码 `file_transfer` 通道二进制分片帧，返回 `(transfer_id, offset, payload)`。
pub fn decode_file_chunk(raw: &[u8]) -> Option<(&str, u64, &[u8])> {
    if raw.len() < 2 {
        return None;
    }
    let id_len = u16::from_le_bytes([raw[0], raw[1]]) as usize;
    if id_len == 0 || id_len > MAX_TRANSFER_ID_LEN {
        return None;
    }
    let offset_start = 2 + id_len;
    let payload_start = offset_start + 8;
    if raw.len() < payload_start {
        return None;
    }
    let transfer_id = std::str::from_utf8(&raw[2..offset_start]).ok()?;
    let offset_bytes: [u8; 8] = raw[offset_start..payload_start].try_into().ok()?;
    let offset = u64::from_le_bytes(offset_bytes);
    Some((transfer_id, offset, &raw[payload_start..]))
}

/// 净化远端文件名，仅保留安全的单级文件名并防御 Windows 保留设备名及超长文件名。
pub fn sanitize_file_name(raw: &str) -> Result<String, String> {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let filtered: String = base
        .chars()
        .filter(|&ch| ch != '\0' && !ch.is_control())
        .map(|ch| match ch {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            other => other,
        })
        .collect();

    let trimmed = filtered.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err("文件名无效或为空".to_string());
    }

    let trimmed = trimmed.trim_end_matches(|ch: char| ch == '.' || ch.is_whitespace());
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err("文件名无效或为空".to_string());
    }

    let stem = trimmed.split('.').next().unwrap_or(trimmed).trim_end();
    let mut name = if is_windows_reserved_device_name(stem) {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    };

    if name.chars().count() > MAX_FILE_NAME_CHARS {
        name = truncate_file_name(&name, MAX_FILE_NAME_CHARS);
        let final_trimmed = name
            .trim()
            .trim_end_matches(|ch: char| ch == '.' || ch.is_whitespace());
        if final_trimmed.is_empty() || final_trimmed == "." || final_trimmed == ".." {
            return Err("文件名无效或为空".to_string());
        }
        name = final_trimmed.to_string();
    }

    Ok(name)
}

fn is_windows_reserved_device_name(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "CONIN$"
            | "CONOUT$"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn truncate_file_name(name: &str, max_chars: usize) -> String {
    if let Some(dot_idx) = name.rfind('.')
        && dot_idx > 0
    {
        let (stem, ext) = name.split_at(dot_idx);
        let ext_chars = ext.chars().count();
        if ext_chars < max_chars && ext_chars <= 24 {
            let allowed_stem = max_chars - ext_chars;
            let truncated_stem: String = stem.chars().take(allowed_stem).collect();
            let truncated_stem =
                truncated_stem.trim_end_matches(|ch: char| ch == '.' || ch.is_whitespace());
            if !truncated_stem.is_empty() {
                return format!("{truncated_stem}{ext}");
            }
        }
    }
    name.chars().take(max_chars).collect()
}

/// 解析文件接收目录：优先使用非空配置路径，否则落到 `<USERPROFILE|HOME>/Downloads/Telekin`，
/// 最后回退到系统临时目录下的 `Telekin` 子目录。
pub fn resolve_receive_dir(configured: Option<&Path>) -> PathBuf {
    if let Some(path) = configured
        && !path.as_os_str().is_empty()
        && !path.to_string_lossy().trim().is_empty()
    {
        return path.to_path_buf();
    }
    if let Some(home) = std::env::var_os("USERPROFILE")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("HOME").filter(|v| !v.is_empty()))
    {
        return PathBuf::from(home).join("Downloads").join("Telekin");
    }
    std::env::temp_dir().join("Telekin")
}

/// 文件传输握手 (`FileTransferOffer`) 的处理结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileOfferResult {
    /// 已准备就绪，等待控制端沿 `file_transfer` 通道发送二进制分片。
    Accepted {
        offset: u64,
        resolved_name: String,
        receive_dir: String,
    },
    /// 目标文件已存在且策略为 `Skip`，直接跳过本次传输。
    Skipped { saved_path: String },
    /// 零字节文件已直接完成落盘，无需继续发送分片。
    Completed {
        saved_path: String,
        bytes_written: u64,
    },
}

struct ActiveTransfer {
    file: File,
    part_path: PathBuf,
    final_path: PathBuf,
    expected_size: u64,
    bytes_written: u64,
    policy: FileConflictPolicy,
    paused: bool,
}

/// 单个远程会话内的文件传输接收器。
///
/// 析构时自动清理所有未完成的 `.telekin.part` 临时文件，避免会话异常中断产生残留。
pub struct FileTransferReceiver {
    receive_dir: PathBuf,
    active: HashMap<String, ActiveTransfer>,
}

impl FileTransferReceiver {
    /// 创建文件接收器；当 `receive_dir` 为空时自动使用默认下载子目录。
    pub fn new(receive_dir: Option<PathBuf>) -> Self {
        let resolved = resolve_receive_dir(receive_dir.as_deref());
        Self {
            receive_dir: resolved,
            active: HashMap::new(),
        }
    }

    /// 返回当前生效的接收目录路径。
    pub fn receive_dir(&self) -> &Path {
        &self.receive_dir
    }

    /// 处理文件传输握手请求，创建接收目录与临时 `.telekin.part` 文件。
    pub fn begin_offer(
        &mut self,
        transfer_id: String,
        file_name: &str,
        file_size: u64,
        policy: FileConflictPolicy,
    ) -> Result<FileOfferResult, String> {
        if transfer_id.is_empty() || transfer_id.len() > MAX_TRANSFER_ID_LEN {
            return Err("传输标识长度必须在 1 至 64 字节之间".to_string());
        }
        if file_size > MAX_SINGLE_FILE_BYTES {
            return Err("单个文件大小超过 4 GiB 上限".to_string());
        }
        if self.active.contains_key(&transfer_id) {
            return Err(format!("传输任务 {transfer_id} 已存在"));
        }
        if self.active.len() >= MAX_CONCURRENT_TRANSFERS {
            return Err(format!(
                "并发文件传输数量已达上限（最多 {MAX_CONCURRENT_TRANSFERS} 个）"
            ));
        }

        let sanitized = sanitize_file_name(file_name)?;
        fs::create_dir_all(&self.receive_dir).map_err(|err| {
            format!(
                "创建文件接收目录 {} 失败: {err}",
                self.receive_dir.display()
            )
        })?;

        let (resolved_name, final_path) = match self.resolve_target_path(&sanitized, policy)? {
            TargetResolution::Ready(name, path) => (name, path),
            TargetResolution::Skip(existing) => {
                return Ok(FileOfferResult::Skipped {
                    saved_path: existing.to_string_lossy().into_owned(),
                });
            }
        };

        let part_path = part_path_for(&final_path);
        if self
            .active
            .values()
            .any(|item| paths_conflict(&item.part_path, &part_path) || paths_conflict(&item.final_path, &final_path))
        {
            return Err(format!("目标文件 {resolved_name} 正在接收中，请稍后重试"));
        }

        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&part_path)
            .map_err(|err| format!("创建临时接收文件 {} 失败: {err}", part_path.display()))?;

        if file_size == 0 {
            if let Err(err) = file.flush() {
                drop(file);
                let _ = fs::remove_file(&part_path);
                return Err(format!("刷新空文件失败: {err}"));
            }
            drop(file);
            commit_part_file(&part_path, &final_path, policy)?;
            return Ok(FileOfferResult::Completed {
                saved_path: final_path.to_string_lossy().into_owned(),
                bytes_written: 0,
            });
        }

        self.active.insert(
            transfer_id,
            ActiveTransfer {
                file,
                part_path,
                final_path,
                expected_size: file_size,
                bytes_written: 0,
                policy,
                paused: false,
            },
        );

        Ok(FileOfferResult::Accepted {
            offset: 0,
            resolved_name,
            receive_dir: self.receive_dir.to_string_lossy().into_owned(),
        })
    }

    /// 写入一个文件分片；当累计字节数达到目标大小时原子落盘并返回最终路径与总字节数。
    /// 若该任务当前处于暂停状态，直接返回 `Ok(None)` 忽略在途分片而不取消任务，等待恢复后从权威偏移续传。
    pub fn write_chunk(
        &mut self,
        transfer_id: &str,
        offset: u64,
        data: &[u8],
    ) -> Result<Option<(String, u64)>, String> {
        let Some(transfer) = self.active.get_mut(transfer_id) else {
            return Err(format!("找不到进行中的文件传输任务 {transfer_id}"));
        };

        if transfer.paused {
            return Ok(None);
        }

        if offset != transfer.bytes_written {
            let expected = transfer.bytes_written;
            self.cancel(transfer_id);
            return Err(format!(
                "文件分片偏移不匹配：期望 {expected}，实际收到 {offset}"
            ));
        }

        let Some(next_written) = transfer.bytes_written.checked_add(data.len() as u64) else {
            self.cancel(transfer_id);
            return Err("文件写入偏移溢出".to_string());
        };
        if next_written > transfer.expected_size {
            let expected = transfer.expected_size;
            self.cancel(transfer_id);
            return Err(format!(
                "文件分片超出声明大小（声明 {expected} 字节，收到 {next_written} 字节）"
            ));
        }

        if let Err(err) = transfer.file.write_all(data) {
            self.cancel(transfer_id);
            return Err(format!("写入临时文件失败: {err}"));
        }
        transfer.bytes_written = next_written;

        if transfer.bytes_written == transfer.expected_size {
            let mut finished = self
                .active
                .remove(transfer_id)
                .expect("transfer existed moments ago");
            if let Err(err) = finished.file.flush() {
                drop(finished.file);
                let _ = fs::remove_file(&finished.part_path);
                return Err(format!("刷新临时文件失败: {err}"));
            }
            drop(finished.file);
            commit_part_file(&finished.part_path, &finished.final_path, finished.policy)?;
            return Ok(Some((
                finished.final_path.to_string_lossy().into_owned(),
                finished.bytes_written,
            )));
        }

        Ok(None)
    }

    /// 暂停指定传输任务：刷新临时文件到磁盘，保留 `.telekin.part`，并返回权威已写偏移。
    pub fn pause(&mut self, transfer_id: &str) -> Result<u64, String> {
        let Some(transfer) = self.active.get_mut(transfer_id) else {
            return Err(format!("找不到进行中的文件传输任务 {transfer_id}"));
        };
        transfer
            .file
            .flush()
            .map_err(|err| format!("刷新临时文件失败: {err}"))?;
        transfer.paused = true;
        Ok(transfer.bytes_written)
    }

    /// 恢复已暂停的传输任务，返回控制端应继续发送分片的权威起始字节偏移。
    pub fn resume(&mut self, transfer_id: &str) -> Result<u64, String> {
        let Some(transfer) = self.active.get_mut(transfer_id) else {
            return Err(format!("找不到进行中的文件传输任务 {transfer_id}"));
        };
        transfer.paused = false;
        Ok(transfer.bytes_written)
    }

    /// 查询指定传输任务当前是否处于暂停状态。
    pub fn is_paused(&self, transfer_id: &str) -> bool {
        self.active
            .get(transfer_id)
            .is_some_and(|transfer| transfer.paused)
    }

    /// 返回指定进行中任务解析后的目标文件名，供断点恢复回执保持展示名称一致。
    pub fn resolved_file_name(&self, transfer_id: &str) -> Option<String> {
        self.active.get(transfer_id).and_then(|transfer| {
            transfer
                .final_path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
    }

    /// 取消指定传输任务并关闭删除其 `.telekin.part` 临时文件。
    pub fn cancel(&mut self, transfer_id: &str) {
        if let Some(transfer) = self.active.remove(transfer_id) {
            drop(transfer.file);
            let _ = fs::remove_file(&transfer.part_path);
        }
    }

    /// 取消并清理当前所有未完成的传输任务及临时文件。
    pub fn cancel_all(&mut self) {
        for (_, transfer) in self.active.drain() {
            drop(transfer.file);
            let _ = fs::remove_file(&transfer.part_path);
        }
    }

    fn resolve_target_path(
        &self,
        sanitized: &str,
        policy: FileConflictPolicy,
    ) -> Result<TargetResolution, String> {
        let initial_path = self.receive_dir.join(sanitized);
        let in_use = |candidate: &Path| {
            let part = part_path_for(candidate);
            self.active
                .values()
                .any(|item| paths_conflict(&item.final_path, candidate) || paths_conflict(&item.part_path, &part))
        };

        let exists = initial_path.exists() || in_use(&initial_path);
        if !exists {
            return Ok(TargetResolution::Ready(
                sanitized.to_string(),
                initial_path,
            ));
        }

        match policy {
            FileConflictPolicy::Skip => Ok(TargetResolution::Skip(initial_path)),
            FileConflictPolicy::Overwrite => Ok(TargetResolution::Ready(
                sanitized.to_string(),
                initial_path,
            )),
            FileConflictPolicy::Rename => {
                let path = Path::new(sanitized);
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(sanitized);
                let ext = path.extension().and_then(|e| e.to_str());

                for idx in 1..=10_000u32 {
                    let candidate_name = match ext {
                        Some(ext) if !ext.is_empty() => format!("{stem} ({idx}).{ext}"),
                        _ => format!("{stem} ({idx})"),
                    };
                    let candidate_path = self.receive_dir.join(&candidate_name);
                    if !candidate_path.exists() && !in_use(&candidate_path) {
                        return Ok(TargetResolution::Ready(candidate_name, candidate_path));
                    }
                }
                Err("无法为重名文件生成唯一文件名".to_string())
            }
        }
    }
}

impl Drop for FileTransferReceiver {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

enum TargetResolution {
    Ready(String, PathBuf),
    Skip(PathBuf),
}

fn paths_conflict(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn part_path_for(target: &Path) -> PathBuf {
    let mut os = target.as_os_str().to_os_string();
    os.push(".telekin.part");
    PathBuf::from(os)
}

fn commit_part_file(
    part_path: &Path,
    final_path: &Path,
    policy: FileConflictPolicy,
) -> Result<(), String> {
    if policy == FileConflictPolicy::Overwrite && final_path.exists() {
        fs::remove_file(final_path).map_err(|err| {
            let _ = fs::remove_file(part_path);
            format!("覆盖已有目标文件 {} 失败: {err}", final_path.display())
        })?;
    }
    fs::rename(part_path, final_path).map_err(|err| {
        let _ = fs::remove_file(part_path);
        format!(
            "将临时文件落盘到 {} 失败: {err}",
            final_path.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use telekin_protocol::FileConflictPolicy;

    use super::{
        FileOfferResult, FileTransferReceiver, MAX_SINGLE_FILE_BYTES, decode_file_chunk,
        encode_file_chunk, resolve_receive_dir, sanitize_file_name,
    };

    fn unique_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "telekin-ft-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn encode_and_decode_file_chunk_round_trip_and_rejects_malformed() {
        let encoded = encode_file_chunk("tx-001", 1024, b"hello chunk").unwrap();
        let (id, offset, payload) = decode_file_chunk(&encoded).unwrap();
        assert_eq!(id, "tx-001");
        assert_eq!(offset, 1024);
        assert_eq!(payload, b"hello chunk");

        // Empty payload is valid.
        let empty_payload = encode_file_chunk("a", 0, b"").unwrap();
        assert_eq!(decode_file_chunk(&empty_payload), Some(("a", 0, &[][..])));

        // Invalid transfer IDs during encode.
        assert!(encode_file_chunk("", 0, b"x").is_none());
        assert!(encode_file_chunk(&"a".repeat(65), 0, b"x").is_none());

        // Malformed inputs during decode.
        assert!(decode_file_chunk(&[]).is_none());
        assert!(decode_file_chunk(&[1]).is_none());
        assert!(decode_file_chunk(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).is_none());
        assert!(decode_file_chunk(&[65, 0]).is_none());
        // Truncated before offset finishes.
        assert!(decode_file_chunk(&[2, 0, b'a', b'b', 1, 2, 3]).is_none());
        // Invalid UTF-8 in transfer_id.
        assert!(decode_file_chunk(&[2, 0, 0xFF, 0xFE, 0, 0, 0, 0, 0, 0, 0, 0]).is_none());
    }

    #[test]
    fn sanitize_file_name_blocks_traversal_reserved_names_and_controls() {
        assert_eq!(sanitize_file_name("../../evil.txt").unwrap(), "evil.txt");
        assert_eq!(sanitize_file_name(r"C:\Windows\a.txt").unwrap(), "a.txt");
        assert_eq!(sanitize_file_name("CON.txt").unwrap(), "_CON.txt");
        assert_eq!(sanitize_file_name("nul").unwrap(), "_nul");
        assert_eq!(sanitize_file_name("com1.log").unwrap(), "_com1.log");
        assert_eq!(sanitize_file_name("LPT9.tar.gz").unwrap(), "_LPT9.tar.gz");
        assert_eq!(
            sanitize_file_name("  bad\0name\n.txt...  ").unwrap(),
            "badname.txt"
        );

        for invalid in ["", "   ", ".", "..", "...", "dir/sub/", "\0\n"] {
            assert!(sanitize_file_name(invalid).is_err(), "{invalid:?}");
        }

        let long_name = format!("{}.txt", "a".repeat(250));
        let capped = sanitize_file_name(&long_name).unwrap();
        assert!(capped.chars().count() <= 180);
        assert!(capped.ends_with(".txt"));
    }

    #[test]
    fn resolve_receive_dir_uses_configured_or_default() {
        let custom = Path::new("/custom/telekin-drop");
        assert_eq!(resolve_receive_dir(Some(custom)), custom);
        let fallback = resolve_receive_dir(Some(Path::new("")));
        assert!(fallback.ends_with("Telekin"));
    }

    #[test]
    fn receiver_handles_multi_chunk_conflicts_cancel_drop_and_zero_byte() {
        let dir = unique_temp_dir("receiver");
        {
            let mut receiver = FileTransferReceiver::new(Some(dir.clone()));

            // 1. Multi-chunk write.
            let offer = receiver
                .begin_offer("t1".into(), "foo.txt", 11, FileConflictPolicy::Rename)
                .unwrap();
            assert_eq!(
                offer,
                FileOfferResult::Accepted {
                    offset: 0,
                    resolved_name: "foo.txt".into(),
                    receive_dir: dir.to_string_lossy().into_owned(),
                }
            );
            assert!(dir.join("foo.txt.telekin.part").exists());
            assert_eq!(receiver.write_chunk("t1", 0, b"hello ").unwrap(), None);
            let done = receiver.write_chunk("t1", 6, b"world").unwrap().unwrap();
            assert_eq!(done.1, 11);
            assert_eq!(fs::read_to_string(dir.join("foo.txt")).unwrap(), "hello world");
            assert!(!dir.join("foo.txt.telekin.part").exists());

            // 2. Rename conflict numbering: foo (1).txt then foo (2).txt.
            let offer_r1 = receiver
                .begin_offer("t2".into(), "foo.txt", 3, FileConflictPolicy::Rename)
                .unwrap();
            assert!(matches!(
                offer_r1,
                FileOfferResult::Accepted { ref resolved_name, .. } if resolved_name == "foo (1).txt"
            ));
            let done_r1 = receiver.write_chunk("t2", 0, b"one").unwrap().unwrap();
            assert_eq!(done_r1.1, 3);
            assert_eq!(fs::read_to_string(dir.join("foo (1).txt")).unwrap(), "one");

            let offer_r2 = receiver
                .begin_offer("t3".into(), "foo.txt", 3, FileConflictPolicy::Rename)
                .unwrap();
            assert!(matches!(
                offer_r2,
                FileOfferResult::Accepted { ref resolved_name, .. } if resolved_name == "foo (2).txt"
            ));
            let _ = receiver.write_chunk("t3", 0, b"two").unwrap().unwrap();
            assert_eq!(fs::read_to_string(dir.join("foo (2).txt")).unwrap(), "two");

            // 3. Skip conflict policy.
            let offer_skip = receiver
                .begin_offer("t4".into(), "foo.txt", 5, FileConflictPolicy::Skip)
                .unwrap();
            assert_eq!(
                offer_skip,
                FileOfferResult::Skipped {
                    saved_path: dir.join("foo.txt").to_string_lossy().into_owned(),
                }
            );
            assert_eq!(fs::read_to_string(dir.join("foo.txt")).unwrap(), "hello world");

            // 4. Overwrite conflict policy.
            let offer_ow = receiver
                .begin_offer("t5".into(), "foo.txt", 8, FileConflictPolicy::Overwrite)
                .unwrap();
            assert!(matches!(
                offer_ow,
                FileOfferResult::Accepted { ref resolved_name, .. } if resolved_name == "foo.txt"
            ));
            let _ = receiver.write_chunk("t5", 0, b"replaced").unwrap().unwrap();
            assert_eq!(fs::read_to_string(dir.join("foo.txt")).unwrap(), "replaced");

            // 5. Cancel removes .part file cleanly.
            let _ = receiver
                .begin_offer("t6".into(), "cancel_me.bin", 100, FileConflictPolicy::Rename)
                .unwrap();
            assert_eq!(receiver.write_chunk("t6", 0, b"partial").unwrap(), None);
            assert!(dir.join("cancel_me.bin.telekin.part").exists());
            receiver.cancel("t6");
            assert!(!dir.join("cancel_me.bin.telekin.part").exists());
            assert!(!dir.join("cancel_me.bin").exists());

            // 6. Zero-byte file completes immediately.
            let offer_empty = receiver
                .begin_offer("t7".into(), "empty.txt", 0, FileConflictPolicy::Rename)
                .unwrap();
            assert_eq!(
                offer_empty,
                FileOfferResult::Completed {
                    saved_path: dir.join("empty.txt").to_string_lossy().into_owned(),
                    bytes_written: 0,
                }
            );
            assert_eq!(fs::read(dir.join("empty.txt")).unwrap(), b"");
            assert!(!dir.join("empty.txt.telekin.part").exists());

            // 7. Rejects files larger than 4 GiB.
            assert!(
                receiver
                    .begin_offer(
                        "t8".into(),
                        "huge.bin",
                        MAX_SINGLE_FILE_BYTES + 1,
                        FileConflictPolicy::Rename,
                    )
                    .is_err()
            );

            // 8. Leave an incomplete transfer to verify Drop cleans up .part file.
            let _ = receiver
                .begin_offer("t9".into(), "dropped.bin", 50, FileConflictPolicy::Rename)
                .unwrap();
            assert!(dir.join("dropped.bin.telekin.part").exists());
        }

        // Drop must clean up incomplete .part file.
        assert!(!dir.join("dropped.bin.telekin.part").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn receiver_supports_pause_resume_and_ignores_inflight_chunks_while_paused() {
        let dir = unique_temp_dir("pause-resume");
        {
            let mut receiver = FileTransferReceiver::new(Some(dir.clone()));

            let full = b"alpha-beta-gamma";
            let offer = receiver
                .begin_offer(
                    "p1".into(),
                    "resume.txt",
                    full.len() as u64,
                    FileConflictPolicy::Rename,
                )
                .unwrap();
            assert!(matches!(offer, FileOfferResult::Accepted { offset: 0, .. }));
            assert!(!receiver.is_paused("p1"));

            // 1. 写入首个分片。
            assert_eq!(receiver.write_chunk("p1", 0, b"alpha-").unwrap(), None);
            let part_path = dir.join("resume.txt.telekin.part");
            assert!(part_path.exists());

            // 2. 暂停应刷新文件、保留 .telekin.part 并返回权威已写偏移。
            assert_eq!(receiver.pause("p1").unwrap(), 6);
            assert!(receiver.is_paused("p1"));
            assert!(part_path.exists());
            assert_eq!(fs::read(&part_path).unwrap(), b"alpha-");
            // 重复暂停保持幂等。
            assert_eq!(receiver.pause("p1").unwrap(), 6);

            // 3. 暂停期间到达的在途分片（无论偏移匹配还是偏后）均应被安全忽略且不取消任务。
            assert_eq!(receiver.write_chunk("p1", 6, b"beta-").unwrap(), None);
            assert_eq!(receiver.write_chunk("p1", 11, b"gamma").unwrap(), None);
            assert!(receiver.is_paused("p1"));
            assert!(part_path.exists());
            assert_eq!(fs::read(&part_path).unwrap(), b"alpha-");

            // 4. 恢复后返回精确续传偏移并可完成剩余分片与原子落盘。
            assert_eq!(receiver.resume("p1").unwrap(), 6);
            assert!(!receiver.is_paused("p1"));
            assert_eq!(receiver.write_chunk("p1", 6, b"beta-").unwrap(), None);
            let (saved_path, total) = receiver
                .write_chunk("p1", 11, b"gamma")
                .unwrap()
                .expect("transfer completes after resume");
            assert_eq!(total, full.len() as u64);
            assert_eq!(PathBuf::from(&saved_path), dir.join("resume.txt"));
            assert_eq!(fs::read(dir.join("resume.txt")).unwrap(), full);
            assert!(!part_path.exists());

            // 5. 不存在或已完成的任务调用 pause/resume 返回 Err，is_paused 返回 false。
            assert!(receiver.pause("p1").is_err());
            assert!(receiver.resume("p1").is_err());
            assert!(!receiver.is_paused("p1"));
            assert!(receiver.pause("missing").is_err());
            assert!(receiver.resume("missing").is_err());
            assert!(!receiver.is_paused("missing"));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_on_paused_transfer_removes_part_file() {
        let dir = unique_temp_dir("cancel-paused");
        {
            let mut receiver = FileTransferReceiver::new(Some(dir.clone()));

            let _ = receiver
                .begin_offer("p2".into(), "paused_cancel.bin", 64, FileConflictPolicy::Rename)
                .unwrap();
            assert_eq!(receiver.write_chunk("p2", 0, b"1234").unwrap(), None);
            assert_eq!(receiver.pause("p2").unwrap(), 4);
            assert!(receiver.is_paused("p2"));

            let part_path = dir.join("paused_cancel.bin.telekin.part");
            assert!(part_path.exists());

            receiver.cancel("p2");
            assert!(!receiver.is_paused("p2"));
            assert!(!part_path.exists());
            assert!(!dir.join("paused_cancel.bin").exists());
            assert!(receiver.resume("p2").is_err());
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
