//! Pembayaran daring Midtrans + pemicu cron (PR #12).
//!
//! Dua endpoint dengan sifat berbeda: `bayar-daring` dipanggil penghuni yang
//! sudah masuk, sedangkan `webhook` dipanggil Midtrans yang tidak punya akun —
//! satu-satunya bukti kesahannya adalah `signature_key` SHA512. Karena itu
//! webhook tidak pernah menjelaskan KENAPA gagal: 401 "Tidak sah." saja.

use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header::AUTHORIZATION};
use axum::response::IntoResponse;
use chrono::{Datelike, FixedOffset, NaiveDateTime};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};

use crate::AppState;
use crate::billing::nama_bulan;
use crate::fasilitas::galat_server;
use crate::pengguna::{Pengguna, peran};
use crate::tagihan::{
    CatatPembayaran, PenutupTransaksi, TolakanPembayaran, ambil_terlihat, catat_pembayaran,
    hari_ini, hitung_denda_tagihan, iso, terbitkan_massal,
};

/// Satu client untuk semua panggilan Midtrans: pool koneksi dan TLS dipakai
/// ulang, bukan dibangun ulang tiap klik bayar-daring (temuan audit #11).
static KLIEN_HTTP: std::sync::LazyLock<reqwest::Client> =
    std::sync::LazyLock::new(reqwest::Client::new);

const BELUM_SIAP: &str = "Pembayaran daring belum diaktifkan: MIDTRANS_SERVER_KEY belum diisi. \
Hubungi pemilik kos, atau bayar melalui transfer/QRIS seperti biasa.";
const MENOLAK: &str = "Pembayaran daring sedang tidak dapat diproses. Coba lagi beberapa saat, \
atau bayar melalui transfer/QRIS.";
/// Kunci advisory cron penerbitan harian; sampel uji memakai angka yang sama.
pub const KUNCI_CRON: i64 = 7_331_000_001;

/// transaksi menunggu: id, order_id, jumlah, redirect_url, kedaluwarsa_pada.
type BarisMenunggu = (i64, String, i64, Option<String>, Option<String>);

fn server_key() -> String {
    std::env::var("MIDTRANS_SERVER_KEY")
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn produksi() -> bool {
    matches!(
        std::env::var("MIDTRANS_IS_PRODUCTION").ok().as_deref(),
        Some("1") | Some("true")
    )
}

fn kedaluwarsa_menit() -> i64 {
    std::env::var("MIDTRANS_KEDALUWARSA_MENIT")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(60)
}

fn alamat_snap() -> String {
    if let Ok(url) = std::env::var("MIDTRANS_SNAP_URL")
        && !url.trim().is_empty()
    {
        return url;
    }
    if produksi() {
        "https://app.midtrans.com/snap/v1/transactions".to_string()
    } else {
        "https://app.sandbox.midtrans.com/snap/v1/transactions".to_string()
    }
}

fn wib_now() -> NaiveDateTime {
    chrono::Utc::now()
        .with_timezone(&FixedOffset::east_opt(7 * 3600).expect("offset WIB tetap"))
        .naive_local()
}

/// `hash_equals`: panjang sama dan tidak ada byte yang berbeda; selisih waktu
/// tidak membocorkan berapa karakter awal yang sudah benar.
pub(crate) fn sama_waktu(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn tanda_tangan_sah(order_id: &str, status_code: &str, gross: &str, signature: &str) -> bool {
    let kunci = server_key();
    if kunci.is_empty() || signature.is_empty() {
        return false;
    }
    let harapan = format!("{order_id}{status_code}{gross}{kunci}");
    let harapan = crate::hex(Sha512::digest(harapan.as_bytes()).as_ref());
    sama_waktu(harapan.as_bytes(), signature.as_bytes())
}

fn status_dibayar(transaction_status: &str, fraud: Option<&str>) -> bool {
    transaction_status == "settlement"
        || (transaction_status == "capture" && matches!(fraud, None | Some("accept")))
}

fn status_gagal(transaction_status: &str) -> bool {
    matches!(transaction_status, "expire" | "cancel" | "deny" | "failure")
}

fn teks(n: &Value, kunci: &str) -> String {
    n.get(kunci)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn angka(gross: &str) -> Option<i64> {
    gross.trim().parse::<f64>().ok().map(|n| n.round() as i64)
}

fn pihak(n: &Value, kunci: &str) -> Option<String> {
    let v = teks(n, kunci);
    (!v.is_empty()).then_some(v)
}

fn kedaluwarsa(n: i64) -> String {
    (wib_now() + chrono::Duration::minutes(n))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

fn simpul_data(
    order_id: &str,
    jumlah: i64,
    redirect_url: Option<&str>,
    kedaluwarsa_pada: Option<&str>,
    baru: bool,
) -> Value {
    json!({
        "data": {
            "order_id": order_id,
            "jumlah": jumlah,
            "redirect_url": redirect_url,
            "kedaluwarsa_pada": iso(kedaluwarsa_pada),
            "baru": baru,
        }
    })
}

/// POST /api/tagihan/{id}/bayar-daring — tautan Snap untuk tagihan sendiri.
pub async fn mulai(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["penghuni"])?;

    // Isolasi R-07: tagihan penghuni lain dijawab 404, bukan 403.
    let row = ambil_terlihat(&state, &pengguna, id).await?;

    let kunci = server_key();
    if kunci.is_empty() {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "message": BELUM_SIAP, "kode": "gateway_belum_siap" })),
        ));
    }

    if row.status == "dibatalkan" {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "message": "Tagihan ini dibatalkan. Pembayaran tidak dapat dicatat untuk tagihan yang dibatalkan.",
                "kode": "pembayaran_ditolak",
            })),
        ));
    }
    if row.status == "lunas" {
        return Err(pembayaran_ditolak(format!(
            "Tagihan ini sudah lunas (dibayar {}). Tidak ada sisa yang bisa dibayar.",
            crate::tagihan::format_rp(row.total_dibayar)
        )));
    }

    // Transaksi menunggu dipakai ulang; tautannya masih berlaku.
    let menunggu: Option<BarisMenunggu> = sqlx::query_as(
        "SELECT id, order_id, jumlah::bigint, redirect_url, kedaluwarsa_pada::text \
         FROM transaksi_gateway WHERE tagihan_id = $1 AND status = 'menunggu' LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;

    if let Some((transaksi_id, order_id, jumlah, redirect, kedaluwarsa)) = menunggu {
        let tautan_hidup = kedaluwarsa
            .as_deref()
            .and_then(|s| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok())
            .is_some_and(|t| t > wib_now());
        if redirect.is_some() && tautan_hidup {
            return Ok((
                StatusCode::OK,
                Json(simpul_data(
                    &order_id,
                    jumlah,
                    redirect.as_deref(),
                    kedaluwarsa.as_deref(),
                    false,
                )),
            )
                .into_response());
        }
        if redirect.is_some() {
            // Simpan order bertautan agar settlement yang terlambat tetap
            // bisa dicatat setelah dibuat tautan pengganti.
            sqlx::query("UPDATE transaksi_gateway SET status = 'kedaluwarsa' WHERE id = $1")
                .bind(transaksi_id)
                .execute(&state.db)
                .await
                .map_err(galat_server)?;
        } else {
            // Sisa kegagalan parsial tak punya tautan yang bisa dibayar.
            sqlx::query("DELETE FROM transaksi_gateway WHERE id = $1")
                .bind(transaksi_id)
                .execute(&state.db)
                .await
                .map_err(galat_server)?;
        }
    }

    let total = match row
        .total_final
        .as_deref()
        .and_then(|t| t.parse::<i64>().ok())
    {
        Some(t) => t,
        None => {
            row.pokok
                + hitung_denda_tagihan(&state.db, &row, hari_ini())
                    .await
                    .denda
        }
    };
    let jumlah = total - row.total_dibayar;
    if jumlah <= 0 {
        return Err(pembayaran_ditolak(format!(
            "Tagihan ini sudah lunas (dibayar {}). Tidak ada sisa yang bisa dibayar.",
            crate::tagihan::format_rp(row.total_dibayar)
        )));
    }

    let now = wib_now();
    let order_id = format!("KOS-{id}-{}", now.format("%Y%m%d%H%M%S"));
    let kedaluwarsa_pada = kedaluwarsa(kedaluwarsa_menit());

    let (transaksi_id,): (i64,) = match sqlx::query_as(
        "INSERT INTO transaksi_gateway (tagihan_id, order_id, jumlah, total_beku, status, \
                kedaluwarsa_pada, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, 'menunggu', $5::timestamp, now(), now()) RETURNING id",
    )
    .bind(id)
    .bind(&order_id)
    .bind(jumlah)
    .bind(total)
    .bind(&kedaluwarsa_pada)
    .fetch_one(&state.db)
    .await
    {
        Ok(row) => row,
        Err(e) if kode_unik(&e) => {
            // Klik ganda: permintaan lain sudah menaruh baris menunggu.
            // Tautannya sah — kembalikan itu, jangan balas 500/konflik.
            let lain: Option<BarisMenunggu> = sqlx::query_as(
                "SELECT id, order_id, jumlah::bigint, redirect_url, kedaluwarsa_pada::text \
                 FROM transaksi_gateway WHERE tagihan_id = $1 AND status = 'menunggu' LIMIT 1",
            )
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
            let Some((_, order_id, jumlah, redirect, kedaluwarsa)) = lain else {
                return Err(galat_server_value());
            };
            return Ok((
                StatusCode::OK,
                Json(simpul_data(
                    &order_id,
                    jumlah,
                    redirect.as_deref(),
                    kedaluwarsa.as_deref(),
                    false,
                )),
            )
                .into_response());
        }
        Err(e) => {
            tracing::error!("midtrans.simpan_transaksi tagihan={id}: {e}");
            return Err(galat_server_value());
        }
    };

    let periode_tagihan =
        chrono::NaiveDate::parse_from_str(&row.periode, "%Y-%m-%d").unwrap_or(hari_ini());
    let keterangan = format!(
        "Sewa kamar {} - {} {}",
        row.kamar_nomor.as_deref().unwrap_or("kos"),
        nama_bulan(periode_tagihan.month()),
        periode_tagihan.year()
    );

    let mut badan = json!({
        "transaction_details": { "order_id": order_id, "gross_amount": jumlah },
        "customer_details": { "first_name": row.penghuni_nama.clone().unwrap_or_else(|| "Penghuni".into()) },
        "item_details": [{
            "id": order_id,
            "price": jumlah,
            "quantity": 1,
            "name": keterangan.chars().take(50).collect::<String>(),
        }],
    });
    let menit = kedaluwarsa_menit();
    if menit > 0 {
        badan["expiry"] = json!({ "unit": "minutes", "duration": menit });
    }

    let jawaban = KLIEN_HTTP
        .post(alamat_snap())
        .basic_auth(&kunci, Some(""))
        .json(&badan)
        .timeout(Duration::from_secs(20))
        .send()
        .await;

    let (token, redirect_url) = match jawaban {
        Ok(r) if r.status().is_success() => {
            let badan: Value = r.json().await.unwrap_or(Value::Null);
            let token = badan["token"].as_str().unwrap_or_default().to_string();
            if token.is_empty() {
                tracing::warn!("midtrans.token_kosong order_id={order_id}");
                buang_transaksi(&state, transaksi_id).await;
                return Err(gateway_menolak());
            }
            (
                token,
                badan["redirect_url"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        }
        Ok(r) => {
            tracing::warn!(
                "midtrans.buat_transaksi_gagal status={} order_id={order_id}",
                r.status()
            );
            buang_transaksi(&state, transaksi_id).await;
            return Err(gateway_menolak());
        }
        Err(e) => {
            tracing::warn!("midtrans.buat_transaksi_gagal order_id={order_id}: {e}");
            buang_transaksi(&state, transaksi_id).await;
            return Err(gateway_menolak());
        }
    };

    sqlx::query(
        "UPDATE transaksi_gateway SET token = $1, redirect_url = $2, updated_at = now() WHERE id = $3",
    )
    .bind(&token)
    .bind(&redirect_url)
    .bind(transaksi_id)
    .execute(&state.db)
    .await
    .map_err(galat_server)?;

    Ok((
        StatusCode::CREATED,
        Json(simpul_data(
            &order_id,
            jumlah,
            Some(&redirect_url),
            Some(&kedaluwarsa_pada),
            true,
        )),
    )
        .into_response())
}

fn pembayaran_ditolak(pesan: String) -> (StatusCode, Json<Value>) {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({ "message": pesan, "kode": "pembayaran_ditolak" })),
    )
}

fn gateway_menolak() -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_GATEWAY,
        Json(json!({ "message": MENOLAK, "kode": "gateway_menolak" })),
    )
}

async fn buang_transaksi(state: &AppState, id: i64) {
    if let Err(e) = sqlx::query("DELETE FROM transaksi_gateway WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await
    {
        tracing::error!("midtrans.buang_transaksi id={id}: {e}");
    }
}

/// POST /api/webhook/midtrans — tanpa auth; sah hanya dengan tanda tangan.
pub async fn webhook(
    State(state): State<AppState>,
    Json(n): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let order_id = teks(&n, "order_id");
    let status_code = teks(&n, "status_code");
    let gross = teks(&n, "gross_amount");
    let signature = teks(&n, "signature_key");

    if !tanda_tangan_sah(&order_id, &status_code, &gross, &signature) {
        // Tidak ditulis ke log_audit: siapa pun yang tahu alamat endpoint bisa
        // mengirim notifikasi palsu, dan log_audit append-only.
        tracing::warn!("midtrans.tanda_tangan_tidak_sah order_id={order_id}");
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "message": "Tidak sah." })),
        );
    }

    let transaksi: Option<(i64, i64, String, i64, Option<i64>)> = match sqlx::query_as(
        "SELECT id, tagihan_id, status, jumlah::bigint, total_beku::bigint \
         FROM transaksi_gateway WHERE order_id = $1",
    )
    .bind(&order_id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(row) => row,
        Err(e) => {
            // DB galat tidak boleh disamarkan sebagai "order tidak dikenal":
            // Midtrans akan berhenti mencoba ulang dan uang bisa hilang.
            return galat_cari_transaksi(&order_id, e);
        }
    };

    let Some((trx_id, tagihan_id, status_trx, jumlah_diminta, total_beku)) = transaksi else {
        tracing::warn!("midtrans.order_tidak_dikenal order_id={order_id}");
        return diabaikan("order_id tidak dikenal");
    };

    let transaction_status = teks(&n, "transaction_status");
    let fraud = pihak(&n, "fraud_status");
    let transaction_id = pihak(&n, "transaction_id");

    if status_dibayar(&transaction_status, fraud.as_deref()) {
        return catat_dibayar(
            &state,
            trx_id,
            tagihan_id,
            status_trx,
            jumlah_diminta,
            total_beku,
            &n,
            &gross,
            transaction_id.as_deref(),
            &transaction_status,
            fraud.as_deref(),
        )
        .await;
    }

    if status_gagal(&transaction_status) {
        // Yang sudah dibayar/dibatalkan tidak boleh mundur: Midtrans kadang
        // mengirim `expire` untuk transaksi lama setelah `settlement`.
        if matches!(status_trx.as_str(), "dibayar" | "dibatalkan") {
            return diabaikan(format!(
                "transaksi sudah selesai ({status_trx}), status gagal diabaikan"
            ));
        }
        let status_baru = if transaction_status == "expire" {
            "kedaluwarsa"
        } else {
            "gagal"
        };
        let hasil = sqlx::query(
            "UPDATE transaksi_gateway SET status = $1, transaction_id = $2, \
                    transaction_status = $3, fraud_status = $4, updated_at = now() \
             WHERE id = $5 AND status = 'menunggu'",
        )
        .bind(status_baru)
        .bind(transaction_id.as_deref())
        .bind(&transaction_status)
        .bind(fraud.as_deref())
        .bind(trx_id)
        .execute(&state.db)
        .await;
        if let Err(e) = hasil {
            tracing::error!("midtrans.update_gagal id={trx_id}: {e}");
            return galat_server_value();
        }
        return diabaikan(format!("status gateway: {transaction_status}"));
    }

    // `pending` dan status lain: dicatat apa adanya, tanpa mengubah tagihan.
    let hasil = sqlx::query(
        "UPDATE transaksi_gateway SET transaction_id = $1, transaction_status = $2, \
                fraud_status = $3, updated_at = now() \
         WHERE id = $4 AND status = 'menunggu'",
    )
    .bind(transaction_id.as_deref())
    .bind(&transaction_status)
    .bind(fraud.as_deref())
    .bind(trx_id)
    .execute(&state.db)
    .await;
    if let Err(e) = hasil {
        tracing::error!("midtrans.update_pending id={trx_id}: {e}");
        return galat_server_value();
    }
    diabaikan(format!("status gateway: {transaction_status}"))
}

#[allow(clippy::too_many_arguments)]
async fn catat_dibayar(
    state: &AppState,
    trx_id: i64,
    tagihan_id: i64,
    status_trx: String,
    jumlah_diminta: i64,
    total_beku: Option<i64>,
    n: &Value,
    gross: &str,
    transaction_id: Option<&str>,
    transaction_status: &str,
    fraud: Option<&str>,
) -> (StatusCode, Json<Value>) {
    // Idempoten: Midtrans mengulang notifikasi sampai menerima 200.
    if status_trx == "dibayar" {
        return diabaikan("transaksi sudah dibayar sebelumnya");
    }

    let Some(diterima) = angka(gross) else {
        return diabaikan(format!(
            "nominal tidak cocok (diminta {jumlah_diminta}, diterima 0)"
        ));
    };
    if jumlah_diminta != diterima {
        tracing::warn!("midtrans.nominal_tidak_cocok diminta={jumlah_diminta} diterima={diterima}");
        return diabaikan(format!(
            "nominal tidak cocok (diminta {jumlah_diminta}, diterima {diterima})"
        ));
    }

    let sekarang = wib_now();
    let tanggal = sekarang.format("%Y-%m-%d").to_string();
    let dibayar_pada = sekarang.format("%Y-%m-%d %H:%M:%S").to_string();
    let n_status = teks(n, "transaction_status");
    let order_id = teks(n, "order_id");

    let hasil = catat_pembayaran(
        state,
        CatatPembayaran {
            tagihan_id,
            jumlah: jumlah_diminta,
            metode: "gateway",
            sumber: "gateway_webhook",
            referensi: Some(&order_id),
            catatan: Some("Pembayaran daring (Midtrans)"),
            diterima_oleh: None,
            pencatat: None,
            tanggal: &tanggal,
            aktor: None,
            total_beku,
            terima_pada_batal: true,
            transaksi: Some(PenutupTransaksi {
                id: trx_id,
                transaction_id,
                transaction_status: &n_status,
                fraud_status: fraud,
                dibayar_pada: &dibayar_pada,
            }),
        },
    )
    .await;

    match hasil {
        Ok(p) => {
            if p.status_sebelum == "dibatalkan" {
                return perlu_tindakan(
                    "Pembayaran tercatat berlabel perlu tindakan: tagihannya sudah dibatalkan. \
                     Uangnya dikembalikan lewat Midtrans, di luar aplikasi.",
                );
            }
            (
                StatusCode::OK,
                Json(json!({ "message": "Pembayaran tercatat.", "keadaan": "dibayar" })),
            )
        }
        Err(TolakanPembayaran::Lunas(dibayar)) => {
            // Tagihan sudah lunas lewat jalur lain; uang tetap diterima gateway.
            let pesan = format!(
                "Tagihan ini sudah lunas (dibayar {}). Tidak ada sisa yang bisa dibayar.",
                crate::tagihan::format_rp(dibayar)
            );
            tracing::warn!("midtrans.pembayaran_ditolak order_id={order_id}: {pesan}");
            tandai_dibayar(
                state,
                trx_id,
                transaction_status,
                transaction_id,
                fraud,
                pesan,
            )
            .await
        }
        Err(TolakanPembayaran::MelebihiSisa { jumlah, sisa }) => {
            let pesan = format!(
                "Pembayaran Rp {} melebihi sisa tagihan Rp {}. Kelebihan bayar tidak disimpan sebagai saldo.",
                crate::tagihan::format_rp(jumlah),
                crate::tagihan::format_rp(sisa)
            );
            tandai_dibayar(
                state,
                trx_id,
                transaction_status,
                transaction_id,
                fraud,
                pesan,
            )
            .await
        }
        Err(TolakanPembayaran::Gagal(e)) if kode_unik(&e) => {
            diabaikan("notifikasi ganda (kalah balapan)")
        }
        Err(TolakanPembayaran::Gagal(e)) => {
            tracing::error!("midtrans.catat_gagal: {e}");
            galat_server_value()
        }
        Err(TolakanPembayaran::Audit(e)) => e,
        Err(TolakanPembayaran::TidakDitemukan | TolakanPembayaran::Dibatalkan) => {
            galat_server_value()
        }
    }
}

async fn tandai_dibayar(
    state: &AppState,
    trx_id: i64,
    transaction_status: &str,
    transaction_id: Option<&str>,
    fraud: Option<&str>,
    pesan: String,
) -> (StatusCode, Json<Value>) {
    let dibayar_pada = wib_now().format("%Y-%m-%d %H:%M:%S").to_string();
    let hasil = sqlx::query(
        "UPDATE transaksi_gateway SET status = 'dibayar', transaction_id = $1, \
                transaction_status = $2, fraud_status = $3, dibayar_pada = $4::timestamp, \
                updated_at = now() WHERE id = $5 AND status <> 'dibayar'",
    )
    .bind(transaction_id)
    .bind(transaction_status)
    .bind(fraud)
    .bind(&dibayar_pada)
    .bind(trx_id)
    .execute(&state.db)
    .await;
    if let Err(e) = hasil {
        tracing::error!("midtrans.tandai_dibayar id={trx_id}: {e}");
        return galat_server_value();
    }
    perlu_tindakan(&pesan)
}

fn kode_unik(e: &sqlx::Error) -> bool {
    e.to_string().contains("23505")
}

fn diabaikan(pesan: impl Into<String>) -> (StatusCode, Json<Value>) {
    (
        StatusCode::OK,
        Json(json!({ "message": pesan.into(), "keadaan": "diabaikan" })),
    )
}

fn perlu_tindakan(pesan: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::OK,
        Json(json!({ "message": pesan, "keadaan": "perlu_tindakan" })),
    )
}

fn galat_server_value() -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "message": "Kesalahan server." })),
    )
}

/// Pencarian transaksi gagal → 500 (Midtrans retry), bukan 200 "diabaikan".
fn galat_cari_transaksi(order_id: &str, e: sqlx::Error) -> (StatusCode, Json<Value>) {
    tracing::error!("midtrans.cari_transaksi order_id={order_id}: {e}");
    galat_server_value()
}

pub(crate) fn bearer(headers: &HeaderMap) -> String {
    headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
        .to_string()
}

/// GET /api/cron/tagihan — pemicu penerbitan harian dari luar container.
pub async fn cron_tagihan(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    let rahasia = std::env::var("CRON_SECRET").unwrap_or_default();
    if rahasia.is_empty() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "message": "Endpoint cron belum dikonfigurasi. Setel CRON_SECRET." })),
        );
    }
    let dikirim = bearer(&headers);
    if dikirim.is_empty() || !sama_waktu(rahasia.as_bytes(), dikirim.as_bytes()) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "message": "Tidak berwenang." })),
        );
    }

    let mut koneksi = match state.db.acquire().await {
        Ok(k) => k,
        Err(e) => {
            tracing::error!("cron.koneksi: {e}");
            return galat_server_value();
        }
    };
    let dapat: bool = match sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(KUNCI_CRON)
        .fetch_one(&mut *koneksi)
        .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("cron.kunci: {e}");
            return galat_server_value();
        }
    };
    if !dapat {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "data": { "dijalankan": false, "keluaran": "Penerbitan lain sedang berjalan." }
            })),
        );
    }

    let hari = hari_ini();
    let hasil = terbitkan_massal(&state, None, hari, Some(hari)).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(KUNCI_CRON)
        .execute(&mut *koneksi)
        .await;
    drop(koneksi);

    let keluaran = match hasil {
        Ok(h) => {
            let mut teks = format!(
                "Periode {}\n  terbit   : {}\n  dilewati : {}\n  gagal    : {}",
                h.periode, h.terbit, h.dilewati, h.gagal
            );
            for baris in &h.rincian {
                if baris["status"] == "gagal" {
                    teks.push_str(&format!(
                        "\n  ! {} ({}): {}",
                        baris["penghuni"].as_str().unwrap_or(""),
                        baris["kamar"].as_str().unwrap_or(""),
                        baris["alasan"].as_str().unwrap_or(""),
                    ));
                }
            }
            teks
        }
        Err((_, body)) => body
            .0
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Penerbitan gagal.")
            .to_string(),
    };

    (
        StatusCode::OK,
        Json(json!({ "data": { "dijalankan": true, "keluaran": keluaran } })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn galat_pencarian_transaksi_menjadi_500() {
        let (status, _) = galat_cari_transaksi("KOS-1", sqlx::Error::RowNotFound);
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    }
}
