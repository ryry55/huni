use axum::Router;
use axum::routing::{get, post};
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

pub mod auth;
pub mod error;
pub mod fasilitas;
pub mod health;
pub mod identitas;
pub mod kamar;
pub mod kerusakan;
pub mod pengguna;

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

pub async fn buat_pool(url: &str) -> PgPool {
    PgPoolOptions::new()
        .max_connections(10)
        .connect(url)
        .await
        .expect("database reachable")
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/api/health", get(health::health))
        .route("/api/identitas-kos", get(identitas::tampilkan))
        .route("/api/login", post(auth::masuk))
        .route("/api/logout", post(auth::keluar))
        .route("/api/me", get(auth::saya))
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
        .route("/api/lampiran-kerusakan/{id}", get(kerusakan::lampiran))
        .with_state(state)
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
