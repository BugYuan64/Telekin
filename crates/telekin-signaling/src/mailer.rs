//! 纯 Rust 邮件发送模块（支持 SMTP TLS/STARTTLS 与 Resend HTTPS API）。
//!
//! 职责：
//! - 基于 `rustls` + `rustls-rustcrypto` + `webpki-roots`（零 C/OpenSSL 依赖，完全兼容 musl 静态编译）
//!   建立 TLS 连接发送密码重置验证码邮件；
//! - 支持隐式 TLS（如 QQ 邮箱/163/Gmail 的 465 端口）、STARTTLS（587 端口）与 Resend HTTP API；
//! - 所有网络读写统一受超时保护，绝不在日志中输出 SMTP 授权码或 API Key。

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use uuid::Uuid;

use crate::config::MailConfig;

const MAIL_IO_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
enum MailTransport {
    Smtp {
        host: String,
        port: u16,
        security: SmtpSecurity,
        username: String,
        password: String,
    },
    Resend {
        api_key: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SmtpSecurity {
    Tls,
    StartTls,
    None,
}

/// 邮箱验证码发信器。
#[derive(Debug, Clone)]
pub struct Mailer {
    from_email: String,
    from_name: String,
    transport: MailTransport,
}

impl Mailer {
    /// 根据配置构造发信器；未启用发信或关键参数为空时返回 `None`。
    pub fn from_config(cfg: Option<&MailConfig>) -> Result<Option<Self>, String> {
        let Some(cfg) = cfg else {
            return Ok(None);
        };
        let from_email = cfg.from_email.trim().to_string();
        let smtp_host = cfg
            .smtp_host
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let resend_key = cfg
            .resend_api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        if smtp_host.is_none() && resend_key.is_none() {
            return Ok(None);
        }
        if from_email.is_empty() || !from_email.contains('@') {
            return Err("邮件配置缺少有效的 mail.from_email 发件邮箱地址".to_string());
        }

        let from_name = if cfg.from_name.trim().is_empty() {
            "Telekin".to_string()
        } else {
            cfg.from_name.trim().chars().take(64).collect()
        };

        let transport = if let Some(host) = smtp_host {
            let security = match cfg.smtp_security.trim().to_ascii_lowercase().as_str() {
                "" | "tls" | "ssl" | "smtps" => SmtpSecurity::Tls,
                "starttls" => SmtpSecurity::StartTls,
                "none" | "plain" => SmtpSecurity::None,
                other => {
                    return Err(format!(
                        "不支持的 mail.smtp_security 值 '{other}'（可选 tls / starttls / none）"
                    ));
                }
            };
            let username = cfg
                .smtp_username
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| from_email.clone());
            let password = cfg
                .smtp_password
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .ok_or_else(|| {
                    "SMTP 发信配置缺少 mail.smtp_password（密码或授权码）".to_string()
                })?;
            let port = if cfg.smtp_port == 0 {
                match security {
                    SmtpSecurity::Tls => 465,
                    SmtpSecurity::StartTls => 587,
                    SmtpSecurity::None => 25,
                }
            } else {
                cfg.smtp_port
            };
            MailTransport::Smtp {
                host,
                port,
                security,
                username,
                password,
            }
        } else {
            MailTransport::Resend {
                api_key: resend_key.expect("checked resend_key"),
            }
        };

        Ok(Some(Self {
            from_email,
            from_name,
            transport,
        }))
    }

    /// 返回隐藏敏感凭据的配置摘要，供启动日志输出。
    pub fn redacted_summary(&self) -> String {
        match &self.transport {
            MailTransport::Smtp {
                host,
                port,
                security,
                ..
            } => {
                let sec = match security {
                    SmtpSecurity::Tls => "tls",
                    SmtpSecurity::StartTls => "starttls",
                    SmtpSecurity::None => "none",
                };
                format!("smtp({sec})://{host}:{port} from={}", self.from_email)
            }
            MailTransport::Resend { .. } => {
                format!("resend://api.resend.com from={}", self.from_email)
            }
        }
    }

    /// 向目标邮箱发送 6 位密码重置验证码邮件。
    pub async fn send_password_reset_code(
        &self,
        to_email: &str,
        code: &str,
        ttl_mins: u64,
    ) -> Result<(), String> {
        let subject = "Telekin 密码重置验证码";
        let body = format!(
            "你好，\n\n你正在重置 Telekin 账号（{to_email}）的登录密码。\n\n你的 6 位验证码为：{code}\n\n该验证码 {ttl_mins} 分钟内有效，且仅可使用一次。如非本人操作，请忽略此邮件。\n\nTelekin 远程桌面"
        );

        self.send_plain_email(to_email, subject, &body).await
    }

    /// 向目标邮箱发送 6 位账号注册验证码邮件。
    pub async fn send_register_verification_code(
        &self,
        to_email: &str,
        code: &str,
        ttl_mins: u64,
    ) -> Result<(), String> {
        let subject = "Telekin 账号注册验证码";
        let body = format!(
            "你好，\n\n你正在为邮箱（{to_email}）注册 Telekin 账号。\n\n你的 6 位注册验证码为：{code}\n\n该验证码 {ttl_mins} 分钟内有效，仅可使用一次。如非本人操作，请忽略此邮件。\n\nTelekin 远程桌面"
        );
        self.send_plain_email(to_email, subject, &body).await
    }

    /// 使用已配置的邮件传输发送纯文本邮件。
    async fn send_plain_email(
        &self,
        to_email: &str,
        subject: &str,
        body: &str,
    ) -> Result<(), String> {
        match &self.transport {
            MailTransport::Smtp {
                host,
                port,
                security,
                username,
                password,
            } => {
                let raw_msg = build_rfc5322_message(
                    &self.from_name,
                    &self.from_email,
                    to_email,
                    subject,
                    body,
                );
                send_via_smtp(
                    host,
                    *port,
                    *security,
                    username,
                    password,
                    &self.from_email,
                    to_email,
                    &raw_msg,
                )
                .await
            }
            MailTransport::Resend { api_key } => {
                send_via_resend(
                    api_key,
                    &self.from_name,
                    &self.from_email,
                    to_email,
                    subject,
                    body,
                )
                .await
            }
        }
    }
}

/// 构造基于纯 Rust RustCrypto 提供者的 TLS 客户端配置。
fn build_tls_connector() -> Result<TlsConnector, String> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let provider = Arc::new(rustls_rustcrypto::provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("初始化纯 Rust TLS 协议版本失败: {e}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

#[allow(clippy::too_many_arguments)]
async fn send_via_smtp(
    host: &str,
    port: u16,
    security: SmtpSecurity,
    username: &str,
    password: &str,
    from_email: &str,
    to_email: &str,
    rfc5322_message: &str,
) -> Result<(), String> {
    let tcp = timeout(MAIL_IO_TIMEOUT, TcpStream::connect((host, port)))
        .await
        .map_err(|_| format!("连接 SMTP 服务器 {host}:{port} 超时"))?
        .map_err(|e| format!("连接 SMTP 服务器 {host}:{port} 失败: {e}"))?;

    match security {
        SmtpSecurity::Tls => {
            let connector = build_tls_connector()?;
            let server_name = ServerName::try_from(host.to_string())
                .map_err(|_| format!("无效的 SMTP 服务器主机名: {host}"))?;
            let tls = timeout(MAIL_IO_TIMEOUT, connector.connect(server_name, tcp))
                .await
                .map_err(|_| format!("SMTP TLS 握手超时 ({host}:{port})"))?
                .map_err(|e| format!("SMTP TLS 握手失败 ({host}:{port}): {e}"))?;
            let mut reader = BufReader::new(tls);
            smtp_expect(&mut reader, &[220]).await?;
            smtp_send_after_ehlo(
                &mut reader,
                username,
                password,
                from_email,
                to_email,
                rfc5322_message,
            )
            .await
        }
        SmtpSecurity::StartTls => {
            let mut reader = BufReader::new(tcp);
            smtp_expect(&mut reader, &[220]).await?;
            smtp_cmd(&mut reader, "EHLO telekin.local", &[250]).await?;
            smtp_cmd(&mut reader, "STARTTLS", &[220]).await?;
            let raw_tcp = reader.into_inner();
            let connector = build_tls_connector()?;
            let server_name = ServerName::try_from(host.to_string())
                .map_err(|_| format!("无效的 SMTP 服务器主机名: {host}"))?;
            let tls = timeout(MAIL_IO_TIMEOUT, connector.connect(server_name, raw_tcp))
                .await
                .map_err(|_| format!("SMTP STARTTLS 升级超时 ({host}:{port})"))?
                .map_err(|e| format!("SMTP STARTTLS 升级失败 ({host}:{port}): {e}"))?;
            let mut tls_reader = BufReader::new(tls);
            smtp_send_after_ehlo(
                &mut tls_reader,
                username,
                password,
                from_email,
                to_email,
                rfc5322_message,
            )
            .await
        }
        SmtpSecurity::None => {
            let mut reader = BufReader::new(tcp);
            smtp_expect(&mut reader, &[220]).await?;
            smtp_send_after_ehlo(
                &mut reader,
                username,
                password,
                from_email,
                to_email,
                rfc5322_message,
            )
            .await
        }
    }
}

async fn smtp_send_after_ehlo<S>(
    stream: &mut BufReader<S>,
    username: &str,
    password: &str,
    from_email: &str,
    to_email: &str,
    rfc5322_message: &str,
) -> Result<(), String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let ehlo_reply = smtp_cmd(stream, "EHLO telekin.local", &[250]).await?;
    let upper = ehlo_reply.to_ascii_uppercase();

    // 优先 AUTH LOGIN（QQ/163/企业邮兼容性最好），若服务端仅支持 PLAIN 则自动回退 AUTH PLAIN
    if upper.contains("LOGIN") || !upper.contains("PLAIN") {
        smtp_cmd(stream, "AUTH LOGIN", &[334]).await?;
        smtp_cmd(stream, &BASE64.encode(username.as_bytes()), &[334]).await?;
        smtp_cmd(stream, &BASE64.encode(password.as_bytes()), &[235]).await?;
    } else {
        let mut plain = Vec::with_capacity(username.len() + password.len() + 2);
        plain.push(0);
        plain.extend_from_slice(username.as_bytes());
        plain.push(0);
        plain.extend_from_slice(password.as_bytes());
        smtp_cmd(
            stream,
            &format!("AUTH PLAIN {}", BASE64.encode(&plain)),
            &[235],
        )
        .await?;
    }

    smtp_cmd(stream, &format!("MAIL FROM:<{from_email}>"), &[250]).await?;
    smtp_cmd(stream, &format!("RCPT TO:<{to_email}>"), &[250, 251]).await?;
    smtp_cmd(stream, "DATA", &[354]).await?;

    let payload = format!("{}\r\n.\r\n", dot_stuff_smtp(rfc5322_message));
    timeout(
        MAIL_IO_TIMEOUT,
        stream.get_mut().write_all(payload.as_bytes()),
    )
    .await
    .map_err(|_| "写入 SMTP 邮件正文超时".to_string())?
    .map_err(|e| format!("写入 SMTP 邮件正文失败: {e}"))?;
    timeout(MAIL_IO_TIMEOUT, stream.get_mut().flush())
        .await
        .map_err(|_| "刷新 SMTP 缓冲超时".to_string())?
        .map_err(|e| format!("刷新 SMTP 缓冲失败: {e}"))?;
    smtp_expect(stream, &[250]).await?;

    let _ = smtp_cmd(stream, "QUIT", &[221, 250]).await;
    Ok(())
}

async fn smtp_cmd<S>(
    stream: &mut BufReader<S>,
    cmd: &str,
    expected_codes: &[u16],
) -> Result<String, String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let wire = format!("{cmd}\r\n");
    timeout(MAIL_IO_TIMEOUT, stream.get_mut().write_all(wire.as_bytes()))
        .await
        .map_err(|_| "发送 SMTP 命令超时".to_string())?
        .map_err(|e| format!("发送 SMTP 命令失败: {e}"))?;
    timeout(MAIL_IO_TIMEOUT, stream.get_mut().flush())
        .await
        .map_err(|_| "刷新 SMTP 命令超时".to_string())?
        .map_err(|e| format!("刷新 SMTP 命令失败: {e}"))?;
    smtp_expect(stream, expected_codes).await
}

async fn smtp_expect<S>(stream: &mut BufReader<S>, expected_codes: &[u16]) -> Result<String, String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut full = String::new();
    loop {
        let mut line = String::new();
        let n = timeout(MAIL_IO_TIMEOUT, stream.read_line(&mut line))
            .await
            .map_err(|_| "读取 SMTP 响应超时".to_string())?
            .map_err(|e| format!("读取 SMTP 响应失败: {e}"))?;
        if n == 0 {
            return Err("SMTP 服务器意外关闭连接".to_string());
        }
        full.push_str(&line);
        let bytes = line.as_bytes();
        if bytes.len() >= 4 && bytes[3] == b'-' {
            continue;
        }
        let code = parse_smtp_code(&line)
            .ok_or_else(|| format!("无法解析 SMTP 响应码: {}", line.trim()))?;
        if !expected_codes.contains(&code) {
            return Err(format!("SMTP 服务端返回异常响应 ({code}): {}", line.trim()));
        }
        return Ok(full);
    }
}

fn parse_smtp_code(line: &str) -> Option<u16> {
    if line.len() < 3 {
        return None;
    }
    line[..3].parse::<u16>().ok()
}

fn dot_stuff_smtp(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 16);
    for (idx, line) in raw.split("\r\n").enumerate() {
        if idx > 0 {
            out.push_str("\r\n");
        }
        if line.starts_with('.') {
            out.push('.');
        }
        out.push_str(line);
    }
    out
}

fn encode_utf8_header(text: &str) -> String {
    format!("=?UTF-8?B?{}?=", BASE64.encode(text.as_bytes()))
}

fn build_rfc5322_message(
    from_name: &str,
    from_email: &str,
    to_email: &str,
    subject: &str,
    body_text: &str,
) -> String {
    let domain = from_email.split('@').nth(1).unwrap_or("telekin.local");
    let msg_id = format!("<{}@{domain}>", Uuid::new_v4());
    let encoded_body = wrap_base64_lines(&BASE64.encode(body_text.as_bytes()));
    format!(
        "From: {} <{from_email}>\r\n\
         To: <{to_email}>\r\n\
         Subject: {}\r\n\
         Message-ID: {msg_id}\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: text/plain; charset=UTF-8\r\n\
         Content-Transfer-Encoding: base64\r\n\
         \r\n\
         {encoded_body}",
        encode_utf8_header(from_name),
        encode_utf8_header(subject),
    )
}

fn wrap_base64_lines(b64: &str) -> String {
    let mut out = String::with_capacity(b64.len() + b64.len() / 38);
    for (i, chunk) in b64.as_bytes().chunks(76).enumerate() {
        if i > 0 {
            out.push_str("\r\n");
        }
        if let Ok(s) = std::str::from_utf8(chunk) {
            out.push_str(s);
        }
    }
    out
}

/// 通过纯 Rust TLS 直接调用 Resend HTTPS API 发送邮件。
async fn send_via_resend(
    api_key: &str,
    from_name: &str,
    from_email: &str,
    to_email: &str,
    subject: &str,
    body_text: &str,
) -> Result<(), String> {
    let host = "api.resend.com";
    let tcp = timeout(MAIL_IO_TIMEOUT, TcpStream::connect((host, 443)))
        .await
        .map_err(|_| "连接 Resend API 超时".to_string())?
        .map_err(|e| format!("连接 Resend API 失败: {e}"))?;
    let connector = build_tls_connector()?;
    let server_name =
        ServerName::try_from(host.to_string()).map_err(|_| "无效的 Resend 主机名".to_string())?;
    let mut tls = timeout(MAIL_IO_TIMEOUT, connector.connect(server_name, tcp))
        .await
        .map_err(|_| "Resend TLS 握手超时".to_string())?
        .map_err(|e| format!("Resend TLS 握手失败: {e}"))?;

    let payload = serde_json::json!({
        "from": format!("{from_name} <{from_email}>"),
        "to": [to_email],
        "subject": subject,
        "text": body_text,
    })
    .to_string();

    let request = format!(
        "POST /emails HTTP/1.1\r\n\
         Host: {host}\r\n\
         Authorization: Bearer {api_key}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n\
         {payload}",
        payload.len()
    );

    timeout(MAIL_IO_TIMEOUT, tls.write_all(request.as_bytes()))
        .await
        .map_err(|_| "写入 Resend 请求超时".to_string())?
        .map_err(|e| format!("写入 Resend 请求失败: {e}"))?;
    timeout(MAIL_IO_TIMEOUT, tls.flush())
        .await
        .map_err(|_| "刷新 Resend 请求超时".to_string())?
        .map_err(|e| format!("刷新 Resend 请求失败: {e}"))?;

    let mut resp_bytes = Vec::new();
    timeout(MAIL_IO_TIMEOUT, tls.read_to_end(&mut resp_bytes))
        .await
        .map_err(|_| "读取 Resend 响应超时".to_string())?
        .map_err(|e| format!("读取 Resend 响应失败: {e}"))?;

    let resp = String::from_utf8_lossy(&resp_bytes);
    let status_line = resp.lines().next().unwrap_or("");
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    if !(200..300).contains(&status_code) {
        return Err(format!(
            "Resend 返回异常状态 ({status_code}): {status_line}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{build_rfc5322_message, dot_stuff_smtp, parse_smtp_code};

    #[test]
    fn builds_valid_rfc5322_utf8_message_and_dot_stuffs() {
        let msg = build_rfc5322_message(
            "Telekin",
            "bot@example.com",
            "user@example.com",
            "Telekin 密码重置验证码",
            "验证码：123456",
        );
        assert!(msg.contains("From: =?UTF-8?B?"));
        assert!(msg.contains("To: <user@example.com>"));
        assert!(msg.contains("Content-Transfer-Encoding: base64"));
        assert_eq!(
            dot_stuff_smtp("hello\r\n.dot\r\nok"),
            "hello\r\n..dot\r\nok"
        );
        assert_eq!(parse_smtp_code("250-smtp.qq.com\r\n"), Some(250));
        assert_eq!(parse_smtp_code("bad"), None);
    }
}
