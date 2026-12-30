mod transport;

use crate::settings::SystemSettings;
use axum::http::{HeaderMap, header};
use lettre::{Address, Message, message::header::ContentType};
use std::time::Duration;
use transport::Failure;

pub(crate) enum Mail<'a> {
    Test,
    Code(&'a str),
    Existing(&'a str),
    Reset(&'a str, &'a str),
}

#[derive(Clone, Copy)]
pub(crate) enum Language {
    En,
    Zh,
    Tw,
    Ja,
}

impl Language {
    pub(crate) fn from_headers(headers: &HeaderMap) -> Self {
        let language = headers
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split([',', ';'])
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match language.split('-').next() {
            Some("ja") => Self::Ja,
            Some("zh")
                if language.starts_with("zh-tw")
                    || language.starts_with("zh-hant")
                    || language.starts_with("zh-hk") =>
            {
                Self::Tw
            }
            Some("zh") => Self::Zh,
            _ => Self::En,
        }
    }
}

impl Mail<'_> {
    fn text(&self, lang: Language) -> (&'static str, String) {
        use Language::*;
        match (self, lang) {
            (Self::Test, Zh) => (
                "测试邮件",
                "如果你收到了这封邮件，说明发信设置可用。".into(),
            ),
            (Self::Test, Tw) => ("測試郵件", "如果你收到這封郵件，代表寄信設定可用。".into()),
            (Self::Test, Ja) => (
                "テストメール",
                "このメールが届いていれば、メールの送信設定は正常です。".into(),
            ),
            (Self::Test, En) => (
                "Test email",
                "If you received this message, your mail settings work.".into(),
            ),
            (Self::Code(code), Zh) => (
                "邮箱验证码",
                format!(
                    "验证码：{code}\n\n请在 10 分钟内输入验证码。请勿向他人透露。如果不是你本人操作，请忽略这封邮件。"
                ),
            ),
            (Self::Code(code), Tw) => (
                "電子信箱驗證碼",
                format!(
                    "驗證碼：{code}\n\n請在 10 分鐘內輸入驗證碼。請勿向他人透露。如果不是你本人操作，請忽略這封郵件。"
                ),
            ),
            (Self::Code(code), Ja) => (
                "メールアドレスの確認",
                format!(
                    "確認コード：{code}\n\n10 分以内に入力してください。誰にも教えないでください。心当たりがない場合はこのメールを無視してください。"
                ),
            ),
            (Self::Code(code), En) => (
                "Verify your email",
                format!(
                    "Your code is {code}.\n\nEnter it within 10 minutes. Don't share it. If you didn't request this code, ignore this email."
                ),
            ),
            (Self::Existing(name), Zh) => (
                "你已有账号",
                format!(
                    "这个邮箱已绑定账号 {name}。请用这个用户名登录，或在登录页选择“忘记密码”重设密码。"
                ),
            ),
            (Self::Existing(name), Tw) => (
                "你已有帳號",
                format!(
                    "這個電子信箱已綁定帳號 {name}。請用這個使用者名稱登入，或在登入頁選擇「忘記密碼」重設密碼。"
                ),
            ),
            (Self::Existing(name), Ja) => (
                "登録済みのアカウント",
                format!(
                    "このアドレスのユーザー名は {name} です。ログインするか、ログイン画面の「パスワードをお忘れですか？」から再設定してください。"
                ),
            ),
            (Self::Existing(name), En) => (
                "You already have an account",
                format!(
                    "Your username is {name}. Sign in or choose “Forgot password?” on the sign-in page to reset your password."
                ),
            ),
            (Self::Reset(name, link), Zh) => (
                "重设密码",
                format!(
                    "请在 30 分钟内打开下面的链接，为账号 {name} 重设密码：\n\n{link}\n\n如果不是你本人操作，请忽略这封邮件。"
                ),
            ),
            (Self::Reset(name, link), Tw) => (
                "重設密碼",
                format!(
                    "請在 30 分鐘內開啟以下連結，為帳號 {name} 重設密碼：\n\n{link}\n\n如果不是你本人操作，請忽略這封郵件。"
                ),
            ),
            (Self::Reset(name, link), Ja) => (
                "パスワードの再設定",
                format!(
                    "30 分以内に次のリンクを開いて、{name} のパスワードを再設定してください。\n\n{link}\n\n心当たりがない場合は、このメールを無視してください。"
                ),
            ),
            (Self::Reset(name, link), En) => (
                "Reset your password",
                format!(
                    "Use this link within 30 minutes to reset the password for {name}:\n\n{link}\n\nIf you didn't request a reset, ignore this email."
                ),
            ),
        }
    }
}

pub(crate) async fn send(
    settings: &SystemSettings,
    to: &str,
    language: Language,
    mail: Mail<'_>,
) -> Result<(), Failure> {
    let smtp = &settings.smtp;
    let (subject, body) = mail.text(language);
    let name: String = settings
        .site_name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let name = name.trim();
    let full_subject = if name.is_empty() {
        subject.to_owned()
    } else {
        format!("[{name}] {subject}")
    };
    let full_body = if name.is_empty() {
        format!("{body}\n")
    } else {
        format!("{body}\n\n{name}\n")
    };
    let message = Message::builder()
        .from(
            smtp.smtp_from
                .parse()
                .map_err(Failure::at("sender_rejected"))?,
        )
        .to(to
            .parse::<Address>()
            .map_err(Failure::at("recipient_rejected"))?
            .into())
        .subject(full_subject)
        .header(ContentType::TEXT_PLAIN)
        .body(full_body)
        .map_err(Failure::at("sender_rejected"))?;
    tokio::time::timeout(Duration::from_secs(20), transport::deliver(smtp, message))
        .await
        .map_err(|_| Failure::at("timeout")("SMTP delivery timed out after 20 seconds"))?
}
