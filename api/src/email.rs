use lettre::message::{Mailbox, Message, SinglePart, header};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};

/// Send one plaintext message through the configured SMTP transport.
/// Missing SMTP configuration is a safe, explicit no-op for local development.
async fn kirim_pesan(email: &str, subject: &str, body: &str, konteks: &str) -> bool {
    let Ok(host) = std::env::var("SMTP_HOST") else {
        tracing::warn!("Email tidak dikirim: SMTP_HOST belum disetel ({konteks})");
        return false;
    };
    let port = std::env::var("SMTP_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(587);
    let from = match std::env::var("MAIL_FROM") {
        Ok(v) => v,
        Err(_) => {
            tracing::warn!("Email tidak dikirim: MAIL_FROM belum disetel ({konteks})");
            return false;
        }
    };
    let pesan = match Message::builder()
        .from(match from.parse::<Mailbox>() {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("Tautan akun tidak dikirim: MAIL_FROM tidak valid: {e}");
                return false;
            }
        })
        .to(match email.parse::<Mailbox>() {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("Email tidak dikirim: penerima tidak valid: {e} ({konteks})");
                return false;
            }
        })
        .subject(subject)
        .header(header::ContentType::TEXT_PLAIN)
        .singlepart(SinglePart::plain(body.to_string()))
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("Email tidak dikirim: pesan tidak valid: {e} ({konteks})");
            return false;
        }
    };

    let username = std::env::var("SMTP_USERNAME").unwrap_or_default();
    let password = std::env::var("SMTP_PASSWORD").unwrap_or_default();
    let creds = (!username.is_empty()).then(|| Credentials::new(username, password));
    let tls = std::env::var("SMTP_TLS").unwrap_or_else(|_| "starttls".to_string());
    let builder = match tls.as_str() {
        "none" => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&host),
        "tls" => match AsyncSmtpTransport::<Tokio1Executor>::relay(&host) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("Tautan akun tidak dikirim: SMTP TLS gagal disiapkan: {e}");
                return false;
            }
        },
        _ => match AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&host) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("Tautan akun tidak dikirim: SMTP STARTTLS gagal disiapkan: {e}");
                return false;
            }
        },
    };
    let mut builder = builder
        .port(port)
        .timeout(Some(std::time::Duration::from_secs(10)));
    if let Some(creds) = creds {
        builder = builder.credentials(creds);
    }
    if let Err(e) = builder.build().send(pesan).await {
        tracing::warn!("Email tidak dikirim oleh SMTP ({konteks}): {e}");
        return false;
    }
    true
}

/// Send account links through a provider-neutral SMTP configuration.
pub(crate) async fn kirim_tautan(email: &str, nama: &str, jenis: &str, token: &str) -> bool {
    let Ok(base) = std::env::var("HUNI_PUBLIC_URL") else {
        tracing::warn!("Tautan akun tidak dikirim: HUNI_PUBLIC_URL belum disetel (jenis={jenis})");
        return false;
    };
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        tracing::warn!("Tautan akun tidak dikirim: HUNI_PUBLIC_URL kosong (jenis={jenis})");
        return false;
    }
    let tautan = format!("{base}/atur-sandi?token={token}&jenis={jenis}");
    let judul = if jenis == "aktivasi" {
        "Aktifkan akun Huni"
    } else {
        "Atur ulang sandi Huni"
    };
    let masa = if jenis == "aktivasi" {
        "7 hari"
    } else {
        "60 menit"
    };
    let isi = format!(
        "Halo {nama},\n\nBuka tautan berikut untuk {judul_text}:\n{tautan}\n\nTautan ini berlaku selama {masa} dan hanya dapat dipakai sekali.\n\nJika Anda tidak meminta email ini, abaikan pesan ini.",
        judul_text = judul.to_lowercase(),
    );
    kirim_pesan(email, judul, &isi, &format!("jenis={jenis}")).await
}

/// Send a post-commit domain notification. A relative SPA link is expanded
/// using the same public URL as account links.
pub(crate) async fn kirim_notifikasi(
    email: &str,
    nama: &str,
    peristiwa: &str,
    judul: &str,
    pesan: &str,
    tautan: Option<&str>,
) -> bool {
    let Ok(base) = std::env::var("HUNI_PUBLIC_URL") else {
        tracing::warn!(
            "Email notifikasi tidak dikirim: HUNI_PUBLIC_URL belum disetel (peristiwa={peristiwa})"
        );
        return false;
    };
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        tracing::warn!(
            "Email notifikasi tidak dikirim: HUNI_PUBLIC_URL kosong (peristiwa={peristiwa})"
        );
        return false;
    }
    let tautan = tautan.map(|path| format!("{base}{path}"));
    let isi = match tautan.as_deref() {
        Some(url) => format!("Halo {nama},\n\n{pesan}\n\nBuka aplikasi: {url}"),
        None => format!("Halo {nama},\n\n{pesan}"),
    };
    kirim_pesan(email, judul, &isi, &format!("peristiwa={peristiwa}")).await
}
