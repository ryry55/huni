//! Skeleton integration tests. DB-backed tests need DATABASE_URL pointing
//! at a Postgres loaded with `migrations/0001_baseline.sql` + `tests-e2e/seed.sql`
//! (CI does this); without it, only the offline health test runs.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

use huni_api::{AppState, router};

async fn app_dengan_db() -> Option<AppState> {
    let url = std::env::var("DATABASE_URL").ok()?;
    let pool = huni_api::buat_pool(&url).await;
    Some(AppState { db: pool })
}

async fn app_tanpa_db() -> AppState {
    // Lazy pool to an unroutable port: acquires fail, health reports down.
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://x:x@127.0.0.1:9/x")
        .expect("lazy pool");
    AppState { db: pool }
}

async fn kirim(app: &mut axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

async fn token(email: &str) -> Option<String> {
    let url = std::env::var("DATABASE_URL").ok()?;
    let pool = huni_api::buat_pool(&url).await;
    let mut app = router(AppState { db: pool });
    let (status, json) = kirim(
        &mut app,
        Request::post("/api/login")
            .header("content-type", "application/json")
            .body(Body::from(format!(
                r#"{{ "email": "{email}", "password": "password" }}"#
            )))
            .unwrap(),
    )
    .await;
    (status == 200).then(|| json["data"]["token"].as_str().unwrap().to_string())
}

#[tokio::test]
async fn health_melaporkan_db_tak_terjangkau() {
    let state = app_tanpa_db().await;
    let (status, json) = kirim(
        &mut router(state),
        Request::get("/api/health").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json["data"]["status"], "down");
    assert_eq!(json["data"]["database"], "tidak_terjangkau");
    assert_eq!(json["data"]["zona_waktu"], "Asia/Jakarta");
}

#[tokio::test]
async fn alur_masuk_saya_keluar_pemilik() {
    let Some(state) = app_dengan_db().await else {
        eprintln!("DATABASE_URL tidak ada — lewati");
        return;
    };
    let mut app = router(state);

    let (status, json) = kirim(
        &mut app,
        Request::post("/api/login")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{ "email": "pemilik@kos.test", "password": "password" }"#,
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["user"]["peran"], "pemilik");
    assert_eq!(
        json["data"]["user"]["wewenang"].as_array().map(|a| a.len()),
        Some(8)
    );
    let token = json["data"]["token"].as_str().unwrap().to_string();

    let (status, json) = kirim(
        &mut app,
        Request::get("/api/me")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["email"], "pemilik@kos.test");
    assert_eq!(json["meta"]["versi_pdp"], "1.0");
    assert!(json["meta"]["wajib_ganti_sandi"].is_boolean());

    let (status, _) = kirim(
        &mut app,
        Request::post("/api/logout")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = kirim(
        &mut app,
        Request::get("/api/me")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn header_simulasi_dipakai_selalu_dikirim() {
    let Some(state) = app_dengan_db().await else {
        eprintln!("DATABASE_URL tidak ada — lewati");
        return;
    };
    let app = router(state);
    let res = app
        .clone()
        .oneshot(
            Request::get("/api/health")
                .header("x-simulasi-tanggal", "2030-01-01")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    // Paritas Laravel: `X-Simulasi-Dipakai` selalu ada (mode demo mati → false,
    // dan header X-Tanggal-Sistem tidak boleh ikut).
    assert_eq!(res.headers()["x-simulasi-dipakai"], "false");
    assert!(res.headers().get("x-tanggal-sistem").is_none());
}

#[tokio::test]
async fn sandi_salah_dan_akun_lain() {
    let Some(state) = app_dengan_db().await else {
        eprintln!("DATABASE_URL tidak ada — lewati");
        return;
    };
    let mut app = router(state.clone());

    // Hitungan pembatas persisten di tabel cache; bersihkan kunci yang akan
    // diuji supaya rerun lokal dalam satu jam tidak menemukan jendela penuh.
    sqlx::query("DELETE FROM cache WHERE key IN ('masuk:pemilik@kos.test|lokal', 'masuk-email:pemilik@kos.test')")
        .execute(&state.db)
        .await
        .unwrap();

    let (status, json) = kirim(
        &mut app,
        Request::post("/api/login")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{ "email": "pemilik@kos.test", "password": "salah-total" }"#,
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(json["message"], "Email atau kata sandi salah.");

    // Pengelola demo: wewenang datang dari tabel, bukan dari peran.
    let (status, json) = kirim(
        &mut app,
        Request::post("/api/login")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{ "email": "pengelola@kos.test", "password": "password" }"#,
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["user"]["peran"], "pengelola");
    assert!(
        !json["data"]["user"]["wewenang"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn identitas_kos_dari_kebijakan() {
    let Some(state) = app_dengan_db().await else {
        eprintln!("DATABASE_URL tidak ada — lewati");
        return;
    };
    let (status, json) = kirim(
        &mut router(state),
        Request::get("/api/identitas-kos")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(json["data"]["nama"].as_str().is_some_and(|s| !s.is_empty()));
}

/// Regresi #10: per_page bukan angka harus 422, bukan diam-diam tanpa batas.
#[tokio::test]
async fn per_page_bukan_angka_ditolak() {
    let Some(state) = app_dengan_db().await else {
        eprintln!("DATABASE_URL tidak ada — lewati");
        return;
    };
    let mut app = router(state);
    let (status, json) = kirim(
        &mut app,
        Request::post("/api/login")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{ "email": "pemilik@kos.test", "password": "password" }"#,
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let token = json["data"]["token"].as_str().unwrap();
    let (status, json) = kirim(
        &mut app,
        Request::get("/api/tagihan?per_page=abc")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(
        json["errors"]["per_page"][0],
        "per_page harus berupa bilangan bulat."
    );
}

/// Regresi T9: /api/tagihan adalah ruang kerja pemilik/pengelola (paritas
/// routes/api.php). Daftar milik penghuni hanya lewat /api/penghuni/tagihan.
#[tokio::test]
async fn tagihan_index_menolak_penghuni() {
    let Some(state) = app_dengan_db().await else {
        eprintln!("DATABASE_URL tidak ada — lewati");
        return;
    };
    let mut app = router(state);
    let Some(t_penghuni) = token("penghuni@kos.test").await else {
        eprintln!("skip");
        return;
    };
    let (status, json) = kirim(
        &mut app,
        Request::get("/api/tagihan")
            .header("authorization", format!("Bearer {t_penghuni}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{json}");
    assert_eq!(
        json["message"],
        "Peran Anda tidak berhak mengakses sumber daya ini."
    );
}

/// Rute /api tak dikenal tetap JSON 404, bukan jatuh ke fallback SPA
/// (index.html) — paritas fallback Laravel routes/api.php.
#[tokio::test]
async fn api_tak_dikenal_tetap_json_404() {
    let Some(state) = app_dengan_db().await else {
        eprintln!("DATABASE_URL tidak ada — lewati");
        return;
    };
    let mut app = router(state);
    let (status, json) = kirim(
        &mut app,
        Request::get("/api/hamil-balik")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    assert_eq!(json["message"], "Route tidak ditemukan.");
}
