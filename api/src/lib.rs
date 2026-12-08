use axum::Router;
use axum::routing::{get, post};
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tower_http::services::{ServeDir, ServeFile};

pub mod akun;
pub mod aturan;
pub mod audit;
pub mod auth;
pub mod backup;
pub mod billing;
pub(crate) mod email;
pub mod error;
pub mod fasilitas;
pub mod gateway;
pub mod health;
pub mod identitas;
pub mod kamar;
pub mod kebijakan;
pub mod kerusakan;
pub mod kontrak;
pub mod kripto;
pub mod notifikasi;
pub mod pembatas;
pub mod pembayaran;
pub mod pengelola;
pub mod pengguna;
pub mod penghuni;
pub mod perangkat;
pub mod portal;
pub mod rekening;
pub mod simulasi;
pub mod tagihan;
pub mod tarif;
pub mod tunggakan;
pub mod usulan;

/// The eight capabilities — closed list, CHECK-enforced in the database.
pub const WEWENANG_SEMUA: [&str; 8] = [
    "catat_pembayaran",
    "kelola_kamar",
    "kelola_penghuni",
    "terbitkan_tagihan",
    "ubah_tarif",
    "ubah_kebijakan",
    "verifikasi_pembayaran",
    "baca_audit",
];

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
}

/// Hex lowercase for digests; `digest` 0.11 output no longer implements `LowerHex`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// SQL assembled from constants and numeric ids only. `sqlx` 0.9 requires an
/// explicit injection audit before accepting a non-literal query string.
pub(crate) fn sql_aman(sql: String) -> sqlx::AssertSqlSafe<String> {
    sqlx::AssertSqlSafe(sql)
}

pub async fn buat_pool(url: &str) -> PgPool {
    PgPoolOptions::new()
        .max_connections(10)
        .connect(url)
        .await
        .expect("database reachable")
}

pub fn router(state: AppState) -> Router {
    // Produksi menanam SPA di image (Dockerfile akar repo): satu origin,
    // /api tetap JSON, sisanya jatuh ke berkas statis lalu index.html —
    // pola yang sama dengan Dockerfile.vercel Laravel. Tanpa env ini
    // (tes lokal), path non-API tetap 404 seperti sebelumnya.
    let web_dist = std::env::var("HUNI_WEB_DIST").unwrap_or_else(|_| "/app/web-dist".to_string());
    let index_html = format!("{web_dist}/index.html");
    Router::new()
        .route("/api/health", get(health::health))
        .route("/api/identitas-kos", get(identitas::tampilkan))
        .route("/api/login", post(auth::masuk))
        .route("/api/logout", post(auth::keluar))
        .route("/api/lupa-sandi", post(akun::lupa_sandi))
        .route("/api/periksa-token", post(akun::periksa_token))
        .route("/api/atur-sandi", post(akun::atur_sandi))
        .route("/api/ganti-sandi", post(akun::ganti_sandi))
        .route("/api/persetujuan-pdp", post(akun::setujui_pdp))
        .route(
            "/api/pdp/data-saya",
            get(akun::data_saya).delete(akun::hapus_saya),
        )
        .route("/api/me", get(auth::saya))
        .route("/api/notifikasi", get(notifikasi::index))
        .route("/api/notifikasi/baca-semua", post(notifikasi::baca_semua))
        .route("/api/notifikasi/{notifikasi}/baca", post(notifikasi::baca))
        .route(
            "/api/pengaturan-notifikasi",
            get(notifikasi::pengaturan_show).put(notifikasi::pengaturan_update),
        )
        .route("/api/kamar", get(kamar::index).post(kamar::simpan))
        .route("/api/kamar/{kamar}", get(kamar::tampilkan).put(kamar::ubah))
        .route(
            "/api/kamar/{kamar}/tarif-berlaku",
            get(kamar::tarif_berlaku),
        )
        .route(
            "/api/kamar/{kamar}/fasilitas",
            axum::routing::put(fasilitas::pasang_untuk_kamar),
        )
        .route(
            "/api/fasilitas",
            get(fasilitas::index).post(fasilitas::simpan),
        )
        .route(
            "/api/fasilitas/{id}",
            axum::routing::put(fasilitas::ubah).delete(fasilitas::hapus),
        )
        .route(
            "/api/laporan-kerusakan",
            get(kerusakan::index).post(kerusakan::simpan),
        )
        .route(
            "/api/laporan-kerusakan/{laporan}/selesai",
            post(kerusakan::selesai),
        )
        .route(
            "/api/penghuni/laporan-kerusakan",
            get(kerusakan::index_penghuni).post(kerusakan::simpan_penghuni),
        )
        .route("/api/penghuni/perangkat", get(perangkat::index_penghuni))
        .route("/api/penghuni/tagihan", get(portal::tagihan))
        .route("/api/penghuni/aturan", get(portal::aturan))
        .route("/api/penghuni/rekening", get(portal::rekening))
        .route("/api/penghuni/kontrak", get(portal::kontrak))
        .route("/api/lampiran-kerusakan/{id}", get(kerusakan::lampiran))
        .route(
            "/api/tarif",
            get(tarif::tarif_index).post(tarif::tarif_simpan),
        )
        .route(
            "/api/komponen-biaya",
            get(tarif::komponen_index).post(tarif::komponen_simpan),
        )
        .route(
            "/api/kebijakan",
            get(tarif::kebijakan_index).post(tarif::kebijakan_simpan),
        )
        .route(
            "/api/kebijakan/pratinjau-denda",
            get(tarif::pratinjau_denda),
        )
        .route("/api/usulan", get(usulan::index))
        .route("/api/usulan/{usulan}/setujui", post(usulan::setujui))
        .route("/api/usulan/{usulan}/tolak", post(usulan::tolak))
        .route("/api/penghuni", get(penghuni::index).post(penghuni::simpan))
        .route(
            "/api/penghuni/{id}",
            get(penghuni::tampilkan).put(penghuni::ubah),
        )
        .route(
            "/api/penghuni/{id}/kirim-ulang-aktivasi",
            post(penghuni::kirim_ulang_aktivasi),
        )
        .route(
            "/api/pengelola",
            get(pengelola::index).post(pengelola::simpan),
        )
        .route(
            "/api/pengelola/{id}",
            get(pengelola::tampilkan)
                .put(pengelola::ubah)
                .delete(pengelola::hapus),
        )
        .route(
            "/api/pengelola/{id}/kirim-ulang-aktivasi",
            post(pengelola::kirim_ulang_aktivasi),
        )
        .route("/api/rekening", get(rekening::index).post(rekening::simpan))
        // POST ikut didaftarkan: SPA mengirim berkas lewat POST +
        // `_method=PUT` karena PHP tidak mengurai multipart pada PUT.
        .route(
            "/api/rekening/{id}",
            axum::routing::put(rekening::ubah)
                .post(rekening::ubah)
                .delete(rekening::hapus),
        )
        .route("/api/rekening/{id}/gambar", get(rekening::gambar))
        .route(
            "/api/perangkat",
            get(perangkat::index).post(perangkat::simpan),
        )
        .route(
            "/api/perangkat/{id}",
            axum::routing::put(perangkat::ubah).delete(perangkat::hapus),
        )
        .route("/api/perangkat/{id}/sandi", get(perangkat::sandi))
        .route("/api/aturan", get(aturan::index).post(aturan::simpan))
        .route(
            "/api/aturan/{id}",
            axum::routing::put(aturan::ubah).delete(aturan::hapus),
        )
        .route("/api/kontrak", get(kontrak::index).post(kontrak::simpan))
        .route("/api/kontrak/{id}", get(kontrak::tampilkan))
        .route("/api/kontrak/{id}/akhiri", post(kontrak::akhiri))
        // `terbitkan` (massal) harus sebelum `{id}` — kalau tidak, "terbitkan"
        // diambil sebagai id (T4).
        .route("/api/tagihan/terbitkan", post(tagihan::terbitkan))
        .route("/api/tagihan", get(tagihan::index).post(tagihan::simpan))
        .route("/api/tagihan/{id}", get(tagihan::tampilkan))
        .route("/api/tagihan/{id}/pembayaran", post(tagihan::bayar))
        .route("/api/tagihan/{id}/bayar-daring", post(gateway::mulai))
        .route("/api/webhook/midtrans", post(gateway::webhook))
        .route("/api/cron/kontrak", get(kontrak::cron_mulai))
        .route("/api/cron/tagihan", get(gateway::cron_tagihan))
        .route("/api/cron/backup", get(backup::cron_backup))
        .route("/api/tagihan/{id}/batal", post(tagihan::batal))
        .route("/api/tagihan/{id}/maaf-denda", post(tagihan::maaf_denda))
        .route("/api/tagihan/{id}/denda", get(tagihan::denda))
        .route("/api/audit-log", get(audit::audit_index))
        .route("/api/penyiapan", get(audit::penyiapan))
        .route("/api/pemilik/saja", get(audit::pemilik_saja))
        .route("/api/pembayaran", get(pembayaran::index))
        .route("/api/pembayaran/penerima", get(pembayaran::penerima))
        .route("/api/pembayaran/tunai-saya", get(pembayaran::tunai_saya))
        .route("/api/rekap", get(pembayaran::rekap))
        .route(
            "/api/pembayaran/{id}/verifikasi",
            post(pembayaran::verifikasi),
        )
        .route("/api/pembayaran/{id}/pembalik", post(pembayaran::pembalik))
        .route("/api/tunggakan", get(tunggakan::index))
        .route("/api/ekspor/rekap", get(tunggakan::ekspor_rekap))
        .route("/api/ekspor/tunggakan", get(tunggakan::ekspor_tunggakan))
        .route("/api/ekspor/pembayaran", get(tunggakan::ekspor_pembayaran))
        // Tangkap /api yang tak cocok dengan rute mana pun supaya tetap
        // JSON 404, bukan jatuh ke fallback SPA (index.html).
        .route("/api", axum::routing::any(api_tak_ditemukan))
        .route("/api/{*sisa}", axum::routing::any(api_tak_ditemukan))
        .fallback_service(
            ServeDir::new(web_dist)
                .append_index_html_on_directories(true)
                .fallback(ServeFile::new(index_html)),
        )
        // Laravel `post_max_size = 8M`; default axum 2MB menolak unggahan
        // yang sebenarnya sah (gambar QRIS 2 MB + pembungkus multipart).
        .layer(axum::extract::DefaultBodyLimit::max(8 * 1024 * 1024))
        .layer(axum::middleware::from_fn(simulasi::middleware))
        .with_state(state)
}

/// 404 JSON untuk path /api yang tidak dikenal (paritas Laravel fallback).
async fn api_tak_ditemukan() -> impl axum::response::IntoResponse {
    (
        axum::http::StatusCode::NOT_FOUND,
        axum::Json(json!({"message": "Route tidak ditemukan."})),
    )
}

/// UserResource parity: `wewenang` is always sent so screens can ask
/// "is `ubah_tarif` in this list" without role branching.
#[derive(sqlx::FromRow)]
pub struct BarisUser {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub password: String,
    pub peran: String,
    pub penghuni_id: Option<i64>,
    pub pemilik_id: Option<i64>,
    pub wajib_ganti_sandi: bool,
    pub email_verified_at: Option<chrono::NaiveDateTime>,
}

pub fn json_user(u: &BarisUser, wewenang: Vec<String>) -> Value {
    json!({
        "id": u.id, "nama": u.name, "email": u.email, "peran": u.peran,
        "penghuni_id": u.penghuni_id, "pemilik_id": u.pemilik_id,
        "wewenang": wewenang
    })
}
