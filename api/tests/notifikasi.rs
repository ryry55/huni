//! Kotak masuk + pengaturan kanal (PR #16). Satu fungsi uji: rate limit dan
//! data seed tidak boleh saling mengganggu antar-tes paralel.

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header::AUTHORIZATION};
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

fn acak() -> u32 {
    use std::time::{SystemTime, UNIX_EPOCH};
    (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        % 1_000_000) as u32
}

async fn kirim(
    app: &mut axum::Router,
    token: Option<&str>,
    req: Request<Body>,
) -> (StatusCode, HeaderMap, Value) {
    let mut req = req;
    if let Some(t) = token {
        req.headers_mut()
            .insert(AUTHORIZATION, format!("Bearer {t}").parse().unwrap());
    }
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        headers,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn json_req(
    app: &mut axum::Router,
    token: Option<&str>,
    metode: &str,
    jalur: &str,
    bodi: Value,
) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(metode)
        .uri(jalur)
        .header("content-type", "application/json")
        .body(Body::from(bodi.to_string()))
        .unwrap();
    let (status, _, json) = kirim(app, token, req).await;
    (status, json)
}

async fn json_get(app: &mut axum::Router, token: &str, jalur: &str) -> (StatusCode, Value) {
    let (status, _, json) = kirim(
        app,
        Some(token),
        Request::get(jalur).body(Body::empty()).unwrap(),
    )
    .await;
    (status, json)
}

async fn token_login(app: &mut axum::Router, email: &str) -> String {
    let (_, json) = json_req(
        app,
        None,
        "POST",
        "/api/login",
        json!({ "email": email, "password": "password" }),
    )
    .await;
    json["data"]["token"].as_str().unwrap().to_string()
}

/// Akun baru tanpa penghuni; password disalin dari seed supaya bisa login.
async fn pengguna_baru(db: &PgPool, peran: &str) -> (i64, String) {
    let acak = acak();
    let email = format!("notif{acak}@huni.test");
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO users (name, email, password, peran, email_verified_at, created_at, updated_at) \
         SELECT $1, $2, password, $3, now(), now(), now() \
         FROM users WHERE email = 'penghuni@kos.test' RETURNING id",
    )
    .bind(format!("Uji Notifikasi {acak}"))
    .bind(&email)
    .bind(peran)
    .fetch_one(db)
    .await
    .unwrap();
    (id, email)
}

async fn sisip_notifikasi(
    db: &PgPool,
    user_id: i64,
    id: &str,
    peristiwa: &str,
    created: &str,
    read: bool,
) {
    let data = json!({
        "peristiwa": peristiwa,
        "label_peristiwa": huni_api::notifikasi::label(peristiwa),
        "judul": "Judul uji",
        "pesan": "Pesan uji.",
        "tautan": "/penghuni"
    });
    sqlx::query(
        "INSERT INTO notifications (id, type, notifiable_type, notifiable_id, data, read_at, created_at, updated_at) \
         VALUES ($1::uuid, 'App\\Notifications\\NotifikasiKos', 'App\\Models\\User', $2, $3, \
                 CASE WHEN $4 THEN now() ELSE NULL END, $5::timestamp, $5::timestamp)",
    )
    .bind(id)
    .bind(user_id)
    .bind(data.to_string())
    .bind(read)
    .bind(created)
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn kotak_masuk_dan_pengaturan_notifikasi() {
    let Some(mut app) = app().await else {
        eprintln!("skip: DATABASE_URL tidak disetel");
        return;
    };
    let db = pool().await.unwrap();
    let (uid, email) = pengguna_baru(&db, "penghuni").await;
    let t = token_login(&mut app, &email).await;

    let id1 = uuid::Uuid::new_v4().to_string();
    let id2 = uuid::Uuid::new_v4().to_string();
    let id3 = uuid::Uuid::new_v4().to_string();
    sisip_notifikasi(
        &db,
        uid,
        &id1,
        "tagihan.terbit",
        "2026-11-01 08:00:00",
        false,
    )
    .await;
    sisip_notifikasi(&db, uid, &id2, "tarif.diubah", "2026-11-02 08:00:00", true).await;
    sisip_notifikasi(
        &db,
        uid,
        &id3,
        "pembayaran.diverifikasi",
        "2026-11-03 08:00:00",
        false,
    )
    .await;

    // index: 3 terbaru, urut created_at DESC, meta global.
    let (status, json) = json_get(&mut app, &t, "/api/notifikasi").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"].as_array().unwrap().len(), 3);
    assert_eq!(json["data"][0]["peristiwa"], "pembayaran.diverifikasi");
    assert_eq!(json["data"][0]["label_peristiwa"], "Pembayaran diperiksa");
    assert_eq!(json["data"][0]["judul"], "Judul uji");
    assert_eq!(json["data"][0]["tautan"], "/penghuni");
    assert_eq!(json["data"][0]["dibaca_pada"], Value::Null);
    assert!(
        json["data"][0]["dibuat_pada"]
            .as_str()
            .unwrap()
            .ends_with("+07:00")
    );
    assert_eq!(json["meta"]["belum_dibaca"], 2);

    // Filter + batas; meta tidak ikut terbatas.
    let (_, json) = json_get(&mut app, &t, "/api/notifikasi?saja_belum_dibaca=true").await;
    assert_eq!(json["data"].as_array().unwrap().len(), 2);
    assert_eq!(json["meta"]["belum_dibaca"], 2);
    let (_, json) = json_get(&mut app, &t, "/api/notifikasi?saja_belum_dibaca=1&batas=1").await;
    assert_eq!(json["data"].as_array().unwrap().len(), 1);
    assert_eq!(json["meta"]["belum_dibaca"], 2);

    // 422 verbatim.
    let (status, json) = json_get(&mut app, &t, "/api/notifikasi?batas=0").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "batas harus setidaknya 1.");
    assert_eq!(json["errors"]["batas"][0], "batas harus setidaknya 1.");
    let (status, json) = json_get(&mut app, &t, "/api/notifikasi?batas=101").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "batas tidak boleh lebih dari 100.");
    let (status, json) = json_get(&mut app, &t, "/api/notifikasi?batas=abc").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "batas harus berupa bilangan bulat.");
    let (status, json) = json_get(&mut app, &t, "/api/notifikasi?saja_belum_dibaca=abc").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        json["message"],
        "saja_belum_dibaca harus bernilai benar atau salah."
    );

    // Milik akun lain -> 404 persis, bukan 403. Milik sendiri idempoten.
    let (uid_lain, _) = pengguna_baru(&db, "penghuni").await;
    let id_lain = uuid::Uuid::new_v4().to_string();
    sisip_notifikasi(
        &db,
        uid_lain,
        &id_lain,
        "tagihan.terbit",
        "2026-11-04 08:00:00",
        false,
    )
    .await;
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "POST",
        &format!("/api/notifikasi/{id_lain}/baca"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        json["message"],
        format!("No query results for model [App\\Notifications\\DatabaseNotification] {id_lain}")
    );
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "POST",
        &format!("/api/notifikasi/{id2}/baca"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["pesan"], "Ditandai terbaca.");
    let (status, _) = json_req(
        &mut app,
        Some(&t),
        "POST",
        &format!("/api/notifikasi/{id2}/baca"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "POST",
        "/api/notifikasi/baca-semua",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["data"]["ditandai"], 2);
    let (_, json) = json_req(
        &mut app,
        Some(&t),
        "POST",
        "/api/notifikasi/baca-semua",
        json!({}),
    )
    .await;
    assert_eq!(json["data"]["ditandai"], 0);

    // Pengaturan: bawaan 9×2.
    let (status, json) = json_get(&mut app, &t, "/api/pengaturan-notifikasi").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let matriks = &json["data"]["matriks"];
    assert_eq!(matriks.as_object().unwrap().len(), 9);
    assert_eq!(matriks["usulan.diajukan"]["in_app"], true);
    assert_eq!(matriks["usulan.diajukan"]["email"], true);
    assert_eq!(matriks["tagihan.terbit"]["email"], true);
    assert_eq!(matriks["pembayaran.dicatat"]["in_app"], true);
    assert_eq!(matriks["pembayaran.dicatat"]["email"], false);
    assert_eq!(matriks["pembayaran.diverifikasi"]["email"], false);
    assert_eq!(json["meta"]["peristiwa"].as_array().unwrap().len(), 9);
    assert_eq!(json["meta"]["peristiwa"][0], "usulan.diajukan");
    assert_eq!(
        json["meta"]["label_peristiwa"]["komponen.diubah"],
        "Komponen biaya diubah"
    );
    assert_eq!(json["meta"]["kanal"], json!(["in_app", "email"]));
    assert_eq!(json["meta"]["label_kanal"]["email"], "Email");
    assert_eq!(json["meta"]["kanal_wajib"], json!(["in_app"]));

    // Simpan dua penyimpangan; in_app:false dipaksa true dan tidak ditulis.
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "PUT",
        "/api/pengaturan-notifikasi",
        json!({"matriks": {
            "tarif.diubah": {"email": false},
            "pembayaran.dicatat": {"email": true, "in_app": false}
        }}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["meta"]["pesan"], "Pengaturan notifikasi disimpan.");
    assert_eq!(json["data"]["matriks"]["tarif.diubah"]["email"], false);
    assert_eq!(json["data"]["matriks"]["pembayaran.dicatat"]["email"], true);
    assert_eq!(
        json["data"]["matriks"]["pembayaran.dicatat"]["in_app"],
        true
    );

    let baris: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT peristiwa, kanal, aktif FROM pengaturan_notifikasi WHERE user_id = $1 \
         ORDER BY peristiwa, kanal",
    )
    .bind(uid)
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        baris,
        vec![
            ("pembayaran.dicatat".into(), "email".into(), true),
            ("tarif.diubah".into(), "email".into(), false),
        ]
    );

    // Peristiwa yang tidak dikirim tidak disentuh.
    let (status, _) = json_req(
        &mut app,
        Some(&t),
        "PUT",
        "/api/pengaturan-notifikasi",
        json!({"matriks": {"kebijakan.diubah": {"email": false}}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let n: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pengaturan_notifikasi WHERE user_id = $1")
            .bind(uid)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(n, 3);

    // Validasi 422 verbatim.
    let kasus = [
        (json!({}), "Matriks pengaturan wajib dikirim.", "matriks"),
        (
            json!({"matriks": []}),
            "Matriks pengaturan harus berupa objek.",
            "matriks",
        ),
        (
            json!({"matriks": {"tarif.diubah": true}}),
            "Setiap peristiwa harus berisi pasangan kanal dan nilai.",
            "matriks.tarif.diubah",
        ),
        (
            json!({"matriks": {"tarif.diubah": {"email": "ya"}}}),
            "Nilai kanal harus benar atau salah.",
            "matriks.tarif.diubah.email",
        ),
    ];
    for (bodi, pesan, bidang) in kasus {
        let (status, json) = json_req(
            &mut app,
            Some(&t),
            "PUT",
            "/api/pengaturan-notifikasi",
            bodi,
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
        assert_eq!(json["message"], pesan);
        assert_eq!(json["errors"][bidang][0], pesan);
    }
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "PUT",
        "/api/pengaturan-notifikasi",
        json!({"matriks": {"tarif.diubahkan": {"email": false}}}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        json["message"],
        "Peristiwa \"tarif.diubahkan\" tidak dikenal."
    );
    assert_eq!(json["errors"]["matriks"][0], json["message"]);
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "PUT",
        "/api/pengaturan-notifikasi",
        json!({"matriks": {"tarif.diubah": {"sms": true}}}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        json["message"],
        "Kanal \"sms\" pada peristiwa \"tarif.diubah\" tidak dikenal."
    );

    // Bersih-bersih (notifikasi/pengaturan ikut cascade saat user dihapus).
    let _ = sqlx::query("DELETE FROM users WHERE id = ANY($1)")
        .bind(&[uid, uid_lain][..])
        .execute(&db)
        .await;
}
