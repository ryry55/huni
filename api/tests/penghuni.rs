//! Penghuni & kontrak integration tests (PR #6). DATABASE_URL + baseline +
//! seed, else skipped. Nama/email/nomor diacak — tabel append-only.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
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

async fn buat_kamar(app: &mut axum::Router, t: &str, nomor: &str) -> i64 {
    let (_, json) = kirim(
        app,
        Some(t),
        Request::post("/api/kamar")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "nomor": nomor }).to_string()))
            .unwrap(),
    )
    .await;
    json["data"]["id"].as_i64().unwrap()
}

async fn buat_penghuni(app: &mut axum::Router, t: &str, nama: &str) -> (i64, String) {
    let email = format!("uji{}.kos.test@huni.test", acak());
    let (_, json) = kirim(
        app,
        Some(t),
        Request::post("/api/penghuni")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "nama": nama, "email": email, "no_hp": "0812" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    (json["data"]["id"].as_i64().unwrap(), email)
}

#[tokio::test]
async fn penghuni_buat_ubah_email_aktif_ditolak() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let t = token("pemilik@kos.test").await.unwrap();
    let (id, email) = buat_penghuni(&mut app, &t, "Uji Penghuni").await;

    // Ubah nama: 200, sudah_aktif tetap false (akun belum aktivasi).
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::put(format!("/api/penghuni/{id}"))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "nama": "Uji Penghuni Baru", "email": email, "no_hp": "0813" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["nama"], "Uji Penghuni Baru");
    assert_eq!(json["data"]["sudah_aktif"], false);

    // Akun belum aktif: email boleh berganti (token aktivasi baru tertulis).
    // Pertama ubah nama saja → 200 (email tetap), lalu ganti email.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::put(format!("/api/penghuni/{id}"))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "nama": "Uji Penghuni Baru", "email": format!("ganti{id}@huni.test") })
                    .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["meta"]["tautan_aktivasi_terkirim"], false);

    // Email yang dipakai akun lain: 422 pesan Laravel.
    let (_, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/penghuni")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "nama": "Dupe", "email": "pemilik@kos.test" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(json["message"], "Email sudah dipakai akun lain.");

    // Kirim ulang aktivasi untuk penghuni tanpa akun → 409; kamar tidak
    // terlibat di sini, penghuni uji punya akun → cek jalur aktif nanti di
    // kontrak test.
}

#[tokio::test]
async fn penghuni_ubah_email_legacy_case_insensitive() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(url) = std::env::var("DATABASE_URL").ok() else {
        eprintln!("skip");
        return;
    };
    let db = huni_api::buat_pool(&url).await;
    let t = token("pemilik@kos.test").await.unwrap();
    let (id, _email) = buat_penghuni(&mut app, &t, "Legacy Email").await;
    let legacy = format!("Legacy{}@HUNI.TEST", acak());
    sqlx::query("UPDATE penghuni SET email = $1 WHERE id = $2")
        .bind(&legacy)
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET email = $1 WHERE penghuni_id = $2")
        .bind(&legacy)
        .bind(id)
        .execute(&db)
        .await
        .unwrap();

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::put(format!("/api/penghuni/{id}"))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "nama": "Legacy Email", "email": legacy.to_lowercase() }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["meta"]["tautan_aktivasi_terkirim"], Value::Null);
    assert_eq!(json["data"]["email"], legacy.to_lowercase());

    let (id_lain, _) = buat_penghuni(&mut app, &t, "Legacy Dupe").await;
    let email_lain = format!("LegacyDupe{}@HUNI.TEST", acak());
    sqlx::query("UPDATE penghuni SET email = $1 WHERE id = $2")
        .bind(&email_lain)
        .bind(id_lain)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET email = $1 WHERE penghuni_id = $2")
        .bind(&email_lain)
        .bind(id_lain)
        .execute(&db)
        .await
        .unwrap();
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::put(format!("/api/penghuni/{id}"))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "nama": "Legacy Email", "email": email_lain.to_lowercase() }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(json["message"], "Email sudah dipakai akun lain.");
}

#[tokio::test]
async fn kontrak_tarif_dari_riwayat_dan_akhiri() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let t = token("pemilik@kos.test").await.unwrap();
    let nomor = format!("KT{}", acak());
    let kamar_id = buat_kamar(&mut app, &t, &nomor).await;
    let (penghuni_id, _) = buat_penghuni(&mut app, &t, "Penyewa Uji").await;

    // Belum ada tarif + tidak dikirim → 422.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/kontrak")
            .header("content-type", "application/json")
            .body(
                Body::from(
                    json!({ "kamar_id": kamar_id, "penghuni_id": penghuni_id, "tgl_masuk": "2027-03-01" })
                        .to_string(),
                ),
            )
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(
        json["message"],
        "Tarif kamar belum ditetapkan. Isi tarif pada formulir, atau atur tarif kamar lebih dulu."
    );

    // Pemilik kirim tarif lewat kontrak → 201, tarif_awal = angka itu,
    // kamar terisi, kontrak aktif.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/kontrak")
            .header("content-type", "application/json")
            .body(
                Body::from(
                    json!({ "kamar_id": kamar_id, "penghuni_id": penghuni_id, "tgl_masuk": "2027-03-01", "tarif": 1500000 })
                        .to_string(),
                ),
            )
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    assert_eq!(json["data"]["tarif_awal"], 1_500_000);
    assert_eq!(json["data"]["status"], "dipesan");
    assert_eq!(json["data"]["kamar"]["id"], kamar_id);
    let kontrak_id = json["data"]["id"].as_i64().unwrap();

    // Kontrak kedua kamar sama → 422 sudah punya kontrak.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/kontrak")
            .header("content-type", "application/json")
            .body(
                Body::from(
                    json!({ "kamar_id": kamar_id, "penghuni_id": penghuni_id, "tgl_masuk": "2027-04-01", "tarif": 1500000 })
                        .to_string(),
                ),
            )
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        json["message"],
        "Kamar ini sudah punya kontrak aktif atau sudah dipesan. Pilih kamar lain, atau akhiri kontrak yang ada."
    );

    // Kontrak uji berstatus 'dipesan' (tgl masa depan) — kontrak_aktif
    // mengikuti definisi model (status='aktif'), jadi null di sini. Cukup
    // pastikan penghuni muncul di daftar dengan bentuk lengkap.
    let (_, json) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/penghuni").body(Body::empty()).unwrap(),
    )
    .await;
    let baris = json["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"].as_i64() == Some(penghuni_id))
        .cloned()
        .unwrap();
    assert_eq!(baris["nama"], "Penyewa Uji", "{baris}");
    assert!(baris.get("kontrak_aktif").is_some());

    // Akhiri: kamar kosong, tgl_keluar terisi.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post(format!("/api/kontrak/{kontrak_id}/akhiri"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["status"], "selesai");

    let (_, kamar) = kirim(
        &mut app,
        Some(&t),
        Request::get(format!("/api/kamar/{kamar_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(kamar["data"]["status_huni"], "kosong");

    // Akhiri ulang → 422.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post(format!("/api/kontrak/{kontrak_id}/akhiri"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Kontrak ini sudah berstatus selesai.");
}

#[tokio::test]
async fn kontrak_tarif_mismatch_dan_dipesan() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let t = token("pemilik@kos.test").await.unwrap();
    let nomor = format!("KM{}", acak());
    let kamar_id = buat_kamar(&mut app, &t, &nomor).await;
    let (penghuni_id, _) = buat_penghuni(&mut app, &t, "Penyewa Dua").await;

    // Tarif lewat kontrak (baris pertama riwayat).
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/kontrak")
            .header("content-type", "application/json")
            .body(
                Body::from(
                    json!({ "kamar_id": kamar_id, "penghuni_id": penghuni_id, "tgl_masuk": "2027-05-01", "tarif": 900000 })
                        .to_string(),
                ),
            )
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let kontrak_id = json["data"]["id"].as_i64().unwrap();

    // Akhiri supaya kamar bebas, lalu kontrak baru dengan tarif TIDAK sama →
    // 422 pesan berisi nomor kamar + tarif berlaku.
    let (_, _) = kirim(
        &mut app,
        Some(&t),
        Request::post(format!("/api/kontrak/{kontrak_id}/akhiri"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/kontrak")
            .header("content-type", "application/json")
            .body(
                Body::from(
                    json!({ "kamar_id": kamar_id, "penghuni_id": penghuni_id, "tgl_masuk": "2027-06-01", "tarif": 777000 })
                        .to_string(),
                ),
            )
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("sudah punya tarif Rp 900.000 yang berlaku sejak 2027-05-01"),
        "{json}"
    );

    // Kamar baru + tarif, tgl masa depan (≤ 1 tahun) → status dipesan, kamar dipesan.
    let nomor2 = format!("KM{}", acak());
    let kamar2 = buat_kamar(&mut app, &t, &nomor2).await;
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/kontrak")
            .header("content-type", "application/json")
            .body(
                Body::from(
                    json!({ "kamar_id": kamar2, "penghuni_id": penghuni_id, "tgl_masuk": "2027-08-05", "tarif": 800000 })
                        .to_string(),
                ),
            )
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    assert_eq!(json["data"]["status"], "dipesan", "{json}");
    let (_, kamar_json) = kirim(
        &mut app,
        Some(&t),
        Request::get(format!("/api/kamar/{kamar2}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(kamar_json["data"]["status_huni"], "dipesan");
}
