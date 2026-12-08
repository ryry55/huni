//! Cron kontrak:mulai (00:05 WIB): dipesan -> aktif, kamar -> terisi.

use axum::body::Body;
use axum::http::{Request, StatusCode, header::AUTHORIZATION};
use http_body_util::BodyExt;
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;

use huni_api::{AppState, router};

async fn app() -> Option<axum::Router> {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("huni_api=error")),
        )
        .with_target(false)
        .try_init();
    let url = std::env::var("DATABASE_URL").ok()?;
    let pool = huni_api::buat_pool(&url).await;
    Some(router(AppState { db: pool }))
}

async fn pool() -> Option<PgPool> {
    let url = std::env::var("DATABASE_URL").ok()?;
    Some(huni_api::buat_pool(&url).await)
}

fn acak() -> u32 {
    use std::time::{SystemTime, UNIX_EPOCH};
    (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        % 1_000_000) as u32
}

async fn get(app: &mut axum::Router, token: Option<&str>) -> (StatusCode, Value) {
    let mut req = Request::get("/api/cron/kontrak")
        .body(Body::empty())
        .unwrap();
    if let Some(t) = token {
        req.headers_mut()
            .insert(AUTHORIZATION, format!("Bearer {t}").parse().unwrap());
    }
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn cron_memulai_kontrak_dipesan() {
    let Some(mut app) = app().await else {
        eprintln!("skip: DATABASE_URL tidak disetel");
        return;
    };
    let db = pool().await.unwrap();
    let acak = acak();

    unsafe { std::env::remove_var("CRON_SECRET") };
    let (status, json) = get(&mut app, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        json["message"],
        "Endpoint cron belum dikonfigurasi. Setel CRON_SECRET."
    );
    unsafe { std::env::set_var("CRON_SECRET", "rahasia-kontrak") };
    let (status, json) = get(&mut app, Some("salah")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(json["message"], "Tidak berwenang.");

    // Kamar baru + penghuni + kontrak bertanggal hari ini, status dipesan.
    // Kamar baru menghindari bergantung pada kamar kosong sisa tes lain.
    let kamar: i64 = sqlx::query_scalar(
        "INSERT INTO kamar (nomor, tipe, status_huni, created_at, updated_at) \
         VALUES ($1, 'uji', 'kosong', now(), now()) RETURNING id",
    )
    .bind(format!("CRON-{acak}"))
    .fetch_one(&db)
    .await
    .unwrap();
    let email = format!("kontrakcron{acak}@huni.test");
    let (penghuni,): (i64,) = sqlx::query_as(
        "INSERT INTO penghuni (nama, email, created_at, updated_at) \
         VALUES ($1, $2, now(), now()) RETURNING id",
    )
    .bind(format!("Uji Kontrak Cron {acak}"))
    .bind(&email)
    .fetch_one(&db)
    .await
    .unwrap();
    let kontrak: i64 = sqlx::query_scalar(
        "INSERT INTO kontrak (kamar_id, penghuni_id, tgl_masuk, tarif_awal, status, created_at, updated_at) \
         VALUES ($1, $2, CURRENT_DATE, 1000000, 'dipesan', now(), now()) RETURNING id",
    )
    .bind(kamar)
    .bind(penghuni)
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("UPDATE kamar SET status_huni = 'dipesan' WHERE id = $1")
        .bind(kamar)
        .execute(&db)
        .await
        .unwrap();

    let mut koneksi = db.acquire().await.unwrap();
    let dapat: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock(7331000003)")
        .fetch_one(&mut *koneksi)
        .await
        .unwrap();
    assert!(dapat);
    let (status, json) = get(&mut app, Some("rahasia-kontrak")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(json["data"]["dijalankan"], false);
    sqlx::query("SELECT pg_advisory_unlock(7331000003)")
        .execute(&mut *koneksi)
        .await
        .unwrap();
    drop(koneksi);

    let (status, json) = get(&mut app, Some("rahasia-kontrak")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["dijalankan"], true);
    assert!(
        json["data"]["keluaran"]
            .as_str()
            .unwrap()
            .contains("1 dari 1")
    );
    let (status_kontrak, status_kamar): (String, String) = sqlx::query_as(
        "SELECT k.status, ka.status_huni FROM kontrak k JOIN kamar ka ON ka.id = k.kamar_id \
         WHERE k.id = $1",
    )
    .bind(kontrak)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(status_kontrak, "aktif");
    assert_eq!(status_kamar, "terisi");

    let (status, json) = get(&mut app, Some("rahasia-kontrak")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        json["data"]["keluaran"]
            .as_str()
            .unwrap()
            .contains("Tidak ada kontrak")
    );

    sqlx::query("DELETE FROM kontrak WHERE id = $1")
        .bind(kontrak)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM kamar WHERE id = $1")
        .bind(kamar)
        .execute(&db)
        .await
        .unwrap();
    unsafe { std::env::remove_var("CRON_SECRET") };
}
