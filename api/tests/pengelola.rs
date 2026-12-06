//! Akun pengelola & wewenang (PR #8). DATABASE_URL + baseline + seed, else
//! skipped. Email diacak — tabel users tidak append-only.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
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

async fn kirim(
    app: &mut axum::Router,
    token: Option<&str>,
    req: Request<Body>,
) -> (StatusCode, Value) {
    let mut req = req;
    if let Some(t) = token {
        use axum::http::header::{AUTHORIZATION, HeaderValue};
        req.headers_mut().insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {t}")).unwrap(),
        );
    }
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

fn acak() -> u32 {
    use std::time::{SystemTime, UNIX_EPOCH};
    (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        % 1_000_000) as u32
}

async fn token(email: &str) -> Option<String> {
    let mut app = app().await?;
    let (_, json) = kirim(
        &mut app,
        None,
        Request::post("/api/login")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "email": email, "password": "password" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    json["data"]["token"].as_str().map(|s| s.to_string())
}

async fn buat_pengelola(
    app: &mut axum::Router,
    t: &str,
    email: &str,
    wewenang: Value,
) -> (StatusCode, Value) {
    kirim(
        app,
        Some(t),
        Request::post("/api/pengelola")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "nama": "Kelola Uji", "email": email, "wewenang": wewenang }).to_string(),
            ))
            .unwrap(),
    )
    .await
}

#[tokio::test]
async fn pengelola_buat_daftar_meta_dan_validasi() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let t = token("pemilik@kos.test").await.unwrap();
    let email = format!("kelola{}@huni.test", acak());

    // Duplikat dibuang, urutan kemunculan pertama tetap.
    let (status, json) = buat_pengelola(
        &mut app,
        &t,
        &email,
        json!(["kelola_kamar", "baca_audit", "kelola_kamar"]),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    assert_eq!(json["data"]["nama"], "Kelola Uji");
    assert_eq!(json["data"]["email"], email);
    assert_eq!(json["data"]["peran"], "pengelola");
    assert_eq!(json["data"]["sudah_aktif"], false);
    assert_eq!(
        json["data"]["wewenang"],
        json!(["kelola_kamar", "baca_audit"])
    );
    assert!(json["data"]["pemilik_id"].as_i64().is_some());
    assert_eq!(json["meta"]["tautan_aktivasi_terkirim"], false);
    assert_eq!(json["meta"]["email"], email);
    let id = json["data"]["id"].as_i64().unwrap();

    // Email ganda → 422 pesan Laravel.
    let (status, json) = buat_pengelola(&mut app, &t, &email, json!([])).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(json["message"], "Email sudah dipakai akun lain.");
    assert_eq!(json["errors"]["email"][0], "Email sudah dipakai akun lain.");

    // wewenang wajib ada (present) dan harus dikenal.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/pengelola")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "nama": "Tanpa Wewenang", "email": format!("x{}@huni.test", acak()) })
                    .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(json["message"], "wewenang harus ada.");
    assert_eq!(json["errors"]["wewenang"][0], "wewenang harus ada.");

    let (status, json) = buat_pengelola(
        &mut app,
        &t,
        &format!("y{}@huni.test", acak()),
        json!(["hapus_semua"]),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(
        json["message"],
        "Ada wewenang yang tidak dikenal. Muat ulang halaman lalu coba lagi."
    );
    assert_eq!(
        json["errors"]["wewenang.0"][0],
        "Ada wewenang yang tidak dikenal. Muat ulang halaman lalu coba lagi."
    );

    // Index: baris uji ada + meta persis.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/pengelola").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let baris = json["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"].as_i64() == Some(id))
        .cloned()
        .unwrap();
    assert_eq!(baris["wewenang"], json!(["kelola_kamar", "baca_audit"]));
    assert_eq!(
        json["meta"]["semua_wewenang"],
        json!([
            "catat_pembayaran",
            "kelola_kamar",
            "kelola_penghuni",
            "terbitkan_tagihan",
            "ubah_tarif",
            "ubah_kebijakan",
            "verifikasi_pembayaran",
            "baca_audit"
        ])
    );
    assert_eq!(
        json["meta"]["label_wewenang"]["ubah_tarif"],
        "Mengusulkan perubahan tarif sewa"
    );
    assert_eq!(
        json["meta"]["wewenang_sensitif"],
        json!(["ubah_tarif", "ubah_kebijakan"])
    );

    // Id pemilik bukan pengelola → 404 berbentuk errors.pengelola.
    let (_, me) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/me").body(Body::empty()).unwrap(),
    )
    .await;
    let pemilik_id = me["data"]["id"].as_i64().unwrap();
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::get(format!("/api/pengelola/{pemilik_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    assert_eq!(json["message"], "Akun ini bukan pengelola.");
    assert_eq!(json["errors"]["pengelola"][0], "Akun ini bukan pengelola.");
}

#[tokio::test]
async fn pengelola_ubah_batalkan_aktivasi_dan_kirim_ulang() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else {
        eprintln!("skip");
        return;
    };
    let t = token("pemilik@kos.test").await.unwrap();
    let email = format!("ubah{}@huni.test", acak());
    let (_, json) = buat_pengelola(&mut app, &t, &email, json!(["kelola_kamar"])).await;
    let id = json["data"]["id"].as_i64().unwrap();

    // Audit tambah: hanya wewenang, tanpa nama/email.
    let (lama, baru): (Option<Value>, Value) = sqlx::query_as(
        "SELECT nilai_lama, nilai_baru FROM log_audit \
         WHERE aksi = 'pengelola.tambah' AND entitas = 'users' AND entitas_id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(lama.is_none());
    assert_eq!(baru, json!({ "wewenang": ["kelola_kamar"] }));

    // Ganti email + wewenang → 200; aktivasi lama dibatalkan (sudah_aktif
    // false), satu token aktivasi baru tertulis.
    let email_baru = format!("baru{}@huni.test", acak());
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::put(format!("/api/pengelola/{id}"))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "nama": "Kelola Diubah",
                    "email": email_baru,
                    "wewenang": ["baca_audit", "kelola_kamar"]
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["nama"], "Kelola Diubah");
    assert_eq!(json["data"]["email"], email_baru);
    assert_eq!(
        json["data"]["wewenang"],
        json!(["baca_audit", "kelola_kamar"])
    );
    assert_eq!(json["data"]["sudah_aktif"], false);
    assert_eq!(json["meta"]["tautan_aktivasi_terkirim"], false);
    assert_eq!(json["meta"]["email"], email_baru);

    let token_aktif: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM token_akun WHERE user_id = $1 AND jenis = 'aktivasi'",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(token_aktif, 1);

    // Audit ubah: wewenang lama & baru terurut.
    let (lama, baru): (Option<Value>, Value) = sqlx::query_as(
        "SELECT nilai_lama, nilai_baru FROM log_audit \
         WHERE aksi = 'pengelola.ubah' AND entitas = 'users' AND entitas_id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(lama, Some(json!({ "wewenang": ["kelola_kamar"] })));
    assert_eq!(baru, json!({ "wewenang": ["baca_audit", "kelola_kamar"] }));

    // Belum aktif → kirim ulang 200.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post(format!("/api/pengelola/{id}/kirim-ulang-aktivasi"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["pesan"], "Tautan aktivasi dikirim ulang.");
    assert_eq!(json["meta"]["email"], email_baru);

    // Setelah aktivasi → 409 dengan pesan verbatim.
    sqlx::query("UPDATE users SET email_verified_at = now() WHERE id = $1")
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post(format!("/api/pengelola/{id}/kirim-ulang-aktivasi"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(
        json["message"],
        "Akun ini sudah aktif. Minta pemiliknya memakai \"lupa kata sandi\" di halaman masuk."
    );
    assert_eq!(
        json["errors"]["pengelola"][0],
        "Akun ini sudah aktif. Minta pemiliknya memakai \"lupa kata sandi\" di halaman masuk."
    );
}

#[tokio::test]
async fn pengelola_email_legacy_case_insensitive() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else {
        eprintln!("skip");
        return;
    };
    let t = token("pemilik@kos.test").await.unwrap();
    let email = format!("legacy{}@huni.test", acak());
    let (_, json) = buat_pengelola(&mut app, &t, &email, json!(["kelola_kamar"])).await;
    let id = json["data"]["id"].as_i64().unwrap();
    let legacy = format!("LegacyPengelola{}@HUNI.TEST", acak());
    sqlx::query("UPDATE users SET email = $1 WHERE id = $2")
        .bind(&legacy)
        .bind(id)
        .execute(&db)
        .await
        .unwrap();

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::put(format!("/api/pengelola/{id}"))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "nama": "Kelola Lama",
                    "email": legacy.to_lowercase(),
                    "wewenang": ["kelola_kamar"]
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["meta"]["tautan_aktivasi_terkirim"], Value::Null);
}

#[tokio::test]
async fn pengelola_cabut_akses_bukan_hapus_baris() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else {
        eprintln!("skip");
        return;
    };
    let t = token("pemilik@kos.test").await.unwrap();
    let email = format!("cabut{}@huni.test", acak());
    let (_, json) = buat_pengelola(&mut app, &t, &email, json!(["kelola_penghuni"])).await;
    let id = json["data"]["id"].as_i64().unwrap();

    // Satu token aktif untuk membuktikan pencabutan.
    sqlx::query(
        "INSERT INTO personal_access_tokens \
         (tokenable_type, tokenable_id, name, token, abilities, created_at, updated_at) \
         VALUES ('App\\Models\\User', $1, 'uji', $2, '[\"*\"]', now(), now())",
    )
    .bind(id)
    .bind(format!("{:064x}", acak()))
    .execute(&db)
    .await
    .unwrap();

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::delete(format!("/api/pengelola/{id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["data"]["pesan"],
        "Akses pengelola dicabut. Akunnya tidak bisa mengurus kos lagi."
    );

    // Baris users tetap, peran turun, wewenang & token bersih.
    let (peran, pemilik): (String, Option<i64>) =
        sqlx::query_as("SELECT peran, pemilik_id FROM users WHERE id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(peran, "penghuni");
    assert!(pemilik.is_none());
    let wewenang: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pengelola_kewenangan WHERE user_id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(wewenang, 0);
    let token: i64 =
        sqlx::query_scalar("SELECT count(*) FROM personal_access_tokens WHERE tokenable_id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(token, 0);

    // Audit cabut: lama wewenang, baru peran + daftar kosong.
    let (lama, baru): (Option<Value>, Value) = sqlx::query_as(
        "SELECT nilai_lama, nilai_baru FROM log_audit \
         WHERE aksi = 'pengelola.cabut' AND entitas = 'users' AND entitas_id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(lama, Some(json!({ "wewenang": ["kelola_penghuni"] })));
    assert_eq!(baru, json!({ "peran": "penghuni", "wewenang": [] }));

    // Sekarang bukan pengelola: show & delete ulang → 404 pesan yang sama.
    for req in [
        Request::get(format!("/api/pengelola/{id}")),
        Request::delete(format!("/api/pengelola/{id}")),
    ] {
        let (status, json) = kirim(&mut app, Some(&t), req.body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
        assert_eq!(json["message"], "Akun ini bukan pengelola.");
    }
}
