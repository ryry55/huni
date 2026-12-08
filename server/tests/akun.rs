//! Auth lanjutan + PDP (PR #17). Satu fungsi uji: rate limiter (tabel cache,
//! dibagi lintas instance) dan tabel append-only tidak boleh saling
//! mengganggu antar-tes paralel.

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header::AUTHORIZATION};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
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
    // Tes mengirim X-Forwarded-For untuk memisahkan IP; produksi menyetel ini
    // hanya saat benar-benar di belakang proxy (temuan audit #10).
    unsafe { std::env::set_var("HUNI_PERCAYA_PROXY", "1") };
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

fn hash_sha256(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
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

async fn json_req_ip(
    app: &mut axum::Router,
    ip: &str,
    jalur: &str,
    bodi: Value,
) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("POST")
        .uri(jalur)
        .header("content-type", "application/json")
        .header("x-forwarded-for", ip)
        .body(Body::from(bodi.to_string()))
        .unwrap();
    let (status, _, json) = kirim(app, None, req).await;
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

async fn token_login(app: &mut axum::Router, email: &str, password: &str) -> Option<String> {
    let (status, json) = json_req(
        app,
        None,
        "POST",
        "/api/login",
        json!({ "email": email, "password": password }),
    )
    .await;
    assert!(status.is_success(), "login {email}: {json}");
    json["data"]["token"].as_str().map(str::to_string)
}

struct Akun {
    id: i64,
    email: String,
}

async fn user_baru(
    db: &PgPool,
    awalan: &str,
    peran: &str,
    terverifikasi: bool,
    wajib_ganti: bool,
    penghuni_id: Option<i64>,
) -> Akun {
    let acak = acak();
    let email = format!("{awalan}{acak}@huni.test");
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO users (name, email, password, peran, penghuni_id, email_verified_at, \
                wajib_ganti_sandi, created_at, updated_at) \
         SELECT $1, $2, password, $3, $4, \
                CASE WHEN $5 THEN now() ELSE NULL END, $6, now(), now() \
         FROM users WHERE email = 'penghuni@kos.test' RETURNING id",
    )
    .bind(if awalan.starts_with("budi") {
        "Budi Santoso".to_string()
    } else {
        format!("Uji {awalan} {acak}")
    })
    .bind(&email)
    .bind(peran)
    .bind(penghuni_id)
    .bind(terverifikasi)
    .bind(wajib_ganti)
    .fetch_one(db)
    .await
    .unwrap();
    Akun { id, email }
}

async fn penghuni_baru(db: &PgPool, awalan: &str) -> Akun {
    let acak = acak();
    let email = format!("{awalan}{acak}@huni.test");
    let (penghuni,): (i64,) = sqlx::query_as(
        "INSERT INTO penghuni (nama, email, no_hp, created_at, updated_at) \
         VALUES ($1, $2, '08123456789', now(), now()) RETURNING id",
    )
    .bind(format!("Uji {awalan} {acak}"))
    .bind(&email)
    .fetch_one(db)
    .await
    .unwrap();
    user_baru(db, awalan, "penghuni", true, false, Some(penghuni)).await
}

async fn token_akun(db: &PgPool, user_id: i64, jenis: &str, mentah: &str, menit: i32) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO token_akun (user_id, jenis, token_hash, kedaluwarsa_pada, dibuat_pada) \
         VALUES ($1, $2, $3, now() + make_interval(mins => $4), now()) RETURNING id",
    )
    .bind(user_id)
    .bind(jenis)
    .bind(hash_sha256(mentah))
    .bind(menit)
    .fetch_one(db)
    .await
    .unwrap()
}

fn samarkan(email: &str) -> String {
    let (lokal, domain) = email.split_once('@').unwrap();
    let lokal: Vec<char> = lokal.chars().collect();
    let awal: String = lokal.iter().take(2).collect();
    format!(
        "{awal}{}@{domain}",
        "*".repeat((lokal.len().saturating_sub(awal.chars().count())).max(3))
    )
}

#[tokio::test]
async fn pemulihan_akun_dan_pdp() {
    let Some(mut app) = app().await else {
        eprintln!("skip: DATABASE_URL tidak disetel");
        return;
    };
    let db = pool().await.unwrap();
    let acak = acak();

    // Hitungan pembatas kini persisten di tabel cache. Kunci unik acak
    // (email/IP per-run) tidak menumpuk; yang menumpuk hanya kunci IP
    // "lokal" milik pemanggilan tanpa header. Bersihkan itu saja — cache
    // juga dipakai tes paralel lain, jangan hapus seluruh tabel.
    sqlx::query("DELETE FROM cache WHERE key = 'periksa-token:lokal'")
        .execute(&db)
        .await
        .unwrap();

    // --- lupa-sandi ------------------------------------------------------
    let a = user_baru(&db, "lupa", "penghuni", true, false, None).await;
    let (status, json) = json_req(
        &mut app,
        None,
        "POST",
        "/api/lupa-sandi",
        json!({ "email": a.email.to_uppercase() }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["data"]["pesan"],
        "Bila email itu terdaftar, tautan untuk mengatur kata sandi sudah dikirim."
    );
    let (jenis, panjang): (String, i64) = sqlx::query_as(
        "SELECT jenis, length(token_hash)::bigint FROM token_akun WHERE user_id = $1",
    )
    .bind(a.id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(jenis, "reset");
    assert_eq!(panjang, 64);
    let masih: bool = sqlx::query_scalar(
        "SELECT kedaluwarsa_pada > now() + interval '50 minutes' FROM token_akun WHERE user_id = $1",
    )
    .bind(a.id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(masih);

    // 3/jam per email lower-case; panggilan ke-4 ditolak.
    assert_eq!(
        json_req(
            &mut app,
            None,
            "POST",
            "/api/lupa-sandi",
            json!({"email": a.email})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        json_req(
            &mut app,
            None,
            "POST",
            "/api/lupa-sandi",
            json!({"email": a.email})
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, json) = json_req(
        &mut app,
        None,
        "POST",
        "/api/lupa-sandi",
        json!({"email": a.email}),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .starts_with("Terlalu banyak permintaan tautan")
    );
    assert!(json["message"].as_str().unwrap().ends_with("menit."));
    assert_eq!(json["errors"]["email"][0], json["message"]);

    // Akun belum aktif -> tautan aktivasi.
    let b = user_baru(&db, "lupaaktif", "penghuni", false, false, None).await;
    let (status, _) = json_req(
        &mut app,
        None,
        "POST",
        "/api/lupa-sandi",
        json!({"email": b.email}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let jenis: String = sqlx::query_scalar("SELECT jenis FROM token_akun WHERE user_id = $1")
        .bind(b.id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(jenis, "aktivasi");

    // Tidak terdaftar tetap 200; validasi verbatim.
    let (status, _) = json_req(
        &mut app,
        None,
        "POST",
        "/api/lupa-sandi",
        json!({"email": format!("tidakada{acak}@huni.test")}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, json) = json_req(&mut app, None, "POST", "/api/lupa-sandi", json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Email wajib diisi.");
    assert_eq!(json["errors"]["email"][0], "Email wajib diisi.");
    let (status, json) = json_req(
        &mut app,
        None,
        "POST",
        "/api/lupa-sandi",
        json!({"email": "bukan-email"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Format email tidak valid.");

    // --- periksa-token ---------------------------------------------------
    let c = user_baru(&db, "budi", "penghuni", true, false, None).await;
    let mentah = format!("token-reset-{acak}");
    token_akun(&db, c.id, "reset", &mentah, 60).await;
    let (status, json) = json_req(
        &mut app,
        None,
        "POST",
        "/api/periksa-token",
        json!({"token": mentah, "jenis": "reset"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["berlaku"], true);
    assert_eq!(json["data"]["nama"], "Budi Santoso");
    assert_eq!(json["data"]["email"], samarkan(&c.email));

    // Jenis salah / token tidak ada / tanpa token.
    let (_, json) = json_req(
        &mut app,
        None,
        "POST",
        "/api/periksa-token",
        json!({"token": mentah, "jenis": "aktivasi"}),
    )
    .await;
    assert_eq!(
        json["data"],
        json!({ "berlaku": false, "nama": null, "email": null })
    );
    let (_, json) = json_req(
        &mut app,
        None,
        "POST",
        "/api/periksa-token",
        json!({"token": "tidak-ada"}),
    )
    .await;
    assert_eq!(
        json["data"],
        json!({ "berlaku": false, "nama": null, "email": null })
    );
    let (status, json) = json_req(&mut app, None, "POST", "/api/periksa-token", json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "token wajib diisi.");
    assert_eq!(json["errors"]["token"][0], "token wajib diisi.");

    // Token kedaluwarsa / sudah dipakai.
    let lewat = format!("token-lewat-{acak}");
    let id_lewat = token_akun(&db, c.id, "reset", &lewat, -1).await;
    let (_, json) = json_req(
        &mut app,
        None,
        "POST",
        "/api/periksa-token",
        json!({"token": lewat}),
    )
    .await;
    assert_eq!(json["data"]["berlaku"], false);
    let dipakai = format!("token-pakai-{acak}");
    let id_pakai = token_akun(&db, c.id, "reset", &dipakai, 60).await;
    sqlx::query("UPDATE token_akun SET dipakai_pada = now() WHERE id = $1")
        .bind(id_pakai)
        .execute(&db)
        .await
        .unwrap();
    let (_, json) = json_req(
        &mut app,
        None,
        "POST",
        "/api/periksa-token",
        json!({"token": dipakai}),
    )
    .await;
    assert_eq!(json["data"]["berlaku"], false);
    let _ = id_lewat;

    // 20/menit per IP.
    let ip = format!("203.0.113.{}", acak % 200 + 1);
    for i in 0..20 {
        let (status, _) = json_req_ip(
            &mut app,
            &ip,
            "/api/periksa-token",
            json!({"token": format!("salah-{i}")}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "percobaan {i}");
    }
    let (status, json) = json_req_ip(
        &mut app,
        &ip,
        "/api/periksa-token",
        json!({"token": "salah-lagi"}),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .starts_with("Terlalu banyak pemeriksaan tautan")
    );
    assert!(json["message"].as_str().unwrap().ends_with("detik."));
    assert_eq!(json["errors"]["token"][0], json["message"]);

    // --- atur-sandi ------------------------------------------------------
    let d = user_baru(&db, "atur", "penghuni", false, false, None).await;
    let mentah_d = format!("atur-{acak}");
    token_akun(&db, d.id, "reset", &mentah_d, 60).await;

    let kasus = [
        (
            json!({"password": "sandiBaru123", "password_confirmation": "sandiBaru123"}),
            "Tautan tidak lengkap.",
            "token",
        ),
        (
            json!({"token": mentah_d}),
            "Kata sandi baru wajib diisi.",
            "password",
        ),
        (
            json!({"token": mentah_d, "password": "pendek", "password_confirmation": "pendek"}),
            "Kata sandi minimal 8 karakter.",
            "password",
        ),
        (
            json!({"token": mentah_d, "password": "sandiBaru123", "password_confirmation": "beda"}),
            "Ulangan kata sandi tidak sama.",
            "password",
        ),
    ];
    for (bodi, pesan, bidang) in kasus {
        let (status, json) = json_req(&mut app, None, "POST", "/api/atur-sandi", bodi).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
        assert_eq!(json["message"], pesan);
        assert_eq!(json["errors"][bidang][0], pesan);
    }

    let (status, json) = json_req(
        &mut app,
        None,
        "POST",
        "/api/atur-sandi",
        json!({
            "token": mentah_d,
            "password": "sandiBaru123",
            "password_confirmation": "sandiBaru123"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["data"]["pesan"],
        "Kata sandi tersimpan. Silakan masuk dengan kata sandi baru Anda."
    );
    assert_eq!(json["data"]["email"], d.email);

    let (hash, verif, wajib): (String, bool, bool) = sqlx::query_as(
        "SELECT password, email_verified_at IS NOT NULL, wajib_ganti_sandi FROM users WHERE id = $1",
    )
    .bind(d.id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(bcrypt::verify("sandiBaru123", &hash).unwrap());
    assert!(verif);
    assert!(!wajib);
    let dipakai: bool = sqlx::query_scalar(
        "SELECT dipakai_pada IS NOT NULL FROM token_akun WHERE user_id = $1 AND jenis = 'reset'",
    )
    .bind(d.id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(dipakai);
    let sisa: i64 =
        sqlx::query_scalar("SELECT count(*) FROM personal_access_tokens WHERE tokenable_id = $1")
            .bind(d.id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(sisa, 0);
    assert!(
        token_login(&mut app, &d.email, "sandiBaru123")
            .await
            .is_some()
    );

    // Token sekali pakai -> 410 verbatim.
    let (status, json) = json_req(
        &mut app,
        None,
        "POST",
        "/api/atur-sandi",
        json!({
            "token": mentah_d,
            "password": "sandiLain123",
            "password_confirmation": "sandiLain123"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::GONE, "{json}");
    let pesan = "Tautan ini sudah tidak berlaku. Minta tautan baru lewat \"Lupa kata sandi\".";
    assert_eq!(json["message"], pesan);
    assert_eq!(json["errors"]["token"][0], pesan);

    // Jenis aktivasi harus dikirim eksplisit.
    let e = user_baru(&db, "aktivasi", "penghuni", false, false, None).await;
    let mentah_e = format!("aktivasi-{acak}");
    token_akun(&db, e.id, "aktivasi", &mentah_e, 60).await;
    let (status, _) = json_req(
        &mut app,
        None,
        "POST",
        "/api/atur-sandi",
        json!({
            "token": mentah_e, "password": "sandiBaru123", "password_confirmation": "sandiBaru123"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::GONE);
    let (status, _) = json_req(
        &mut app,
        None,
        "POST",
        "/api/atur-sandi",
        json!({
            "token": mentah_e, "jenis": "aktivasi",
            "password": "sandiBaru123", "password_confirmation": "sandiBaru123"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // --- ganti-sandi -----------------------------------------------------
    let f = user_baru(&db, "ganti", "penghuni", true, false, None).await;
    let t1 = token_login(&mut app, &f.email, "password").await.unwrap();
    let t2 = token_login(&mut app, &f.email, "password").await.unwrap();

    let (status, json) = json_req(
        &mut app,
        Some(&t2),
        "POST",
        "/api/ganti-sandi",
        json!({
            "password": "sandiBaru123", "password_confirmation": "sandiBaru123"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Kata sandi lama wajib diisi.");
    let (status, json) = json_req(
        &mut app,
        Some(&t2),
        "POST",
        "/api/ganti-sandi",
        json!({
            "password": "sandiBaru123", "password_confirmation": "sandiBaru123",
            "password_lama": "salah"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{json}");
    assert_eq!(json["message"], "Kata sandi lama tidak cocok.");
    assert_eq!(
        json["errors"]["password_lama"][0],
        "Kata sandi lama tidak cocok."
    );

    let (status, json) = json_req(
        &mut app,
        Some(&t2),
        "POST",
        "/api/ganti-sandi",
        json!({
            "password": "sandiBaru123", "password_confirmation": "sandiBaru123",
            "password_lama": "password"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["pesan"], "Kata sandi diperbarui.");
    assert_eq!(json_get(&mut app, &t2, "/api/me").await.0, StatusCode::OK);
    assert_eq!(
        json_get(&mut app, &t1, "/api/me").await.0,
        StatusCode::UNAUTHORIZED
    );

    // Akun wajib-ganti tidak ditanya sandi lama.
    let g = user_baru(&db, "wajibganti", "penghuni", true, true, None).await;
    let tg = token_login(&mut app, &g.email, "password").await.unwrap();
    let (status, json) = json_get(&mut app, &tg, "/api/me").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["meta"]["wajib_ganti_sandi"], true);
    let (status, json) = json_req(
        &mut app,
        Some(&tg),
        "POST",
        "/api/ganti-sandi",
        json!({
            "password": "sandiBaru123", "password_confirmation": "sandiBaru123",
            "password_lama": "salah-pun-diabaikan"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json_get(&mut app, &tg, "/api/me").await.0, StatusCode::OK);

    // --- persetujuan PDP + data-saya ------------------------------------
    let h = penghuni_baru(&db, "pdp").await;
    let th = token_login(&mut app, &h.email, "password").await.unwrap();
    sqlx::query(
        "INSERT INTO log_audit (aktor_id, aktor_nama, aksi, entitas, entitas_id, nilai_baru, dibuat_pada) \
         VALUES ($1, 'Uji PDP', 'uji.aksi', 'uji', 7, '{}'::jsonb, now())",
    )
    .bind(h.id)
    .execute(&db)
    .await
    .unwrap();

    let (status, json) = json_req(
        &mut app,
        Some(&th),
        "POST",
        "/api/persetujuan-pdp",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["pesan"], "Persetujuan tersimpan.");
    assert_eq!(json["data"]["versi"], "1.0");
    let (status, _) = json_req(
        &mut app,
        Some(&th),
        "POST",
        "/api/persetujuan-pdp",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM persetujuan_pdp WHERE user_id = $1")
        .bind(h.id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(n, 1);

    let (status, json) = json_get(&mut app, &th, "/api/pdp/data-saya").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["akun"]["email"], h.email);
    assert_eq!(json["data"]["akun"]["peran"], "penghuni");
    assert_eq!(json["data"]["akun"]["email_terverifikasi"], true);
    assert!(
        json["data"]["akun"]["dibuat_pada"]
            .as_str()
            .unwrap()
            .ends_with("+07:00")
    );
    assert_eq!(json["data"]["penghuni"]["no_hp"], "08123456789");
    assert_eq!(json["data"]["kontrak"], json!([]));
    assert_eq!(json["data"]["persetujuan"][0]["versi"], "1.0");
    assert!(
        json["data"]["persetujuan"][0]["disetujui_pada"]
            .as_str()
            .unwrap()
            .ends_with("+07:00")
    );
    assert_eq!(json["data"]["jejak_terkait"][0]["aksi"], "uji.aksi");
    assert_eq!(json["data"]["jejak_terkait"][0]["entitas_id"], 7);
    assert_eq!(
        json["meta"],
        json!({"versi_pdp": "1.0", "sudah_menyetujui": true})
    );

    // Pemilik/pengelola: penghuni null, kontrak [].
    let tp = token_login(&mut app, "pemilik@kos.test", "password")
        .await
        .unwrap();
    let (status, json) = json_get(&mut app, &tp, "/api/pdp/data-saya").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["data"]["penghuni"], Value::Null);
    assert_eq!(json["data"]["kontrak"], json!([]));

    // --- hapus data-saya -------------------------------------------------
    // Konfirmasi salah 422, bahkan sebelum alasan 409.
    let (status, json) = json_req(
        &mut app,
        Some(&tp),
        "DELETE",
        "/api/pdp/data-saya",
        json!({"konfirmasi": "hapus"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(
        json["message"],
        "Ketik HAPUS (huruf besar) untuk mengonfirmasi."
    );
    assert_eq!(json["errors"]["konfirmasi"][0], json["message"]);
    let (status, json) = json_req(
        &mut app,
        Some(&tp),
        "DELETE",
        "/api/pdp/data-saya",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Ketik HAPUS untuk mengonfirmasi.");

    let (status, json) = json_req(
        &mut app,
        Some(&tp),
        "DELETE",
        "/api/pdp/data-saya",
        json!({"konfirmasi": "HAPUS"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(
        json["message"],
        "Akun pemilik tidak bisa dihapus dari aplikasi. Hubungi pengelola sistem."
    );
    assert_eq!(json["kode"], "penghapusan_belum_dapat_dilakukan");

    let tkel = token_login(&mut app, "pengelola@kos.test", "password")
        .await
        .unwrap();
    let (status, json) = json_req(
        &mut app,
        Some(&tkel),
        "DELETE",
        "/api/pdp/data-saya",
        json!({"konfirmasi": "HAPUS"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        json["message"],
        "Akun pengelola dicabut oleh pemilik lebih dulu, bukan dihapus sendiri."
    );

    // Kontrak aktif menghalangi.
    let i = penghuni_baru(&db, "kontrakaktif").await;
    let ti = token_login(&mut app, &i.email, "password").await.unwrap();
    let kamar: i64 = sqlx::query_scalar(
        "INSERT INTO kamar (nomor, status_huni, created_at, updated_at) \
         VALUES ($1, 'kosong', now(), now()) RETURNING id",
    )
    .bind(format!("AK{acak}"))
    .fetch_one(&db)
    .await
    .unwrap();
    let penghuni_i: i64 = sqlx::query_scalar("SELECT penghuni_id FROM users WHERE id = $1")
        .bind(i.id)
        .fetch_one(&db)
        .await
        .unwrap();
    let kontrak: i64 = sqlx::query_scalar(
        "INSERT INTO kontrak (kamar_id, penghuni_id, tgl_masuk, tarif_awal, status, created_at, updated_at) \
         SELECT $1, $2, CURRENT_DATE - 30, 1000000, 'aktif', now(), now() RETURNING id",
    )
    .bind(kamar)
    .bind(penghuni_i)
    .fetch_one(&db)
    .await
    .unwrap();
    let (status, json) = json_req(
        &mut app,
        Some(&ti),
        "DELETE",
        "/api/pdp/data-saya",
        json!({"konfirmasi": "HAPUS"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        json["message"],
        "Anda masih punya kontrak aktif. Ajukan penghapusan setelah kontrak berakhir."
    );
    sqlx::query("DELETE FROM kontrak WHERE id = $1")
        .bind(kontrak)
        .execute(&db)
        .await
        .unwrap();

    // Tunggakan menghalangi walau kontrak sudah selesai.
    let j = penghuni_baru(&db, "tunggakan").await;
    let tj = token_login(&mut app, &j.email, "password").await.unwrap();
    let kamar2: i64 = sqlx::query_scalar(
        "SELECT k.id FROM kamar k \
         WHERE NOT EXISTS (SELECT 1 FROM kontrak c WHERE c.kamar_id = k.id AND c.status IN ('aktif','dipesan')) \
         ORDER BY k.id LIMIT 1",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let penghuni_j: i64 = sqlx::query_scalar("SELECT penghuni_id FROM users WHERE id = $1")
        .bind(j.id)
        .fetch_one(&db)
        .await
        .unwrap();
    let kontrak2: i64 = sqlx::query_scalar(
        "INSERT INTO kontrak (kamar_id, penghuni_id, tgl_masuk, tgl_keluar, tarif_awal, status, created_at, updated_at) \
         VALUES ($1, $2, CURRENT_DATE - 60, CURRENT_DATE - 1, 1000000, 'selesai', now(), now()) RETURNING id",
    )
    .bind(kamar2)
    .bind(penghuni_j)
    .fetch_one(&db)
    .await
    .unwrap();
    let periode = format!("{}-01-01", 2080 + (acak % 20));
    sqlx::query(
        "INSERT INTO tagihan (kontrak_id, periode, pokok, jatuh_tempo, status, tarif_terpakai, \
                terbit_pada, created_at, updated_at) \
         VALUES ($1, $2::date, 1000000, CURRENT_DATE, 'belum_bayar', '{}'::json, now(), now(), now())",
    )
    .bind(kontrak2)
    .bind(&periode)
    .execute(&db)
    .await
    .unwrap();
    let (status, json) = json_req(
        &mut app,
        Some(&tj),
        "DELETE",
        "/api/pdp/data-saya",
        json!({"konfirmasi": "HAPUS"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(
        json["message"],
        "Anda masih punya tagihan yang belum lunas. Selesaikan pembayarannya sebelum mengajukan penghapusan akun."
    );

    // Sukses akun yatim: users tidak dihapus, identitas dilepas.
    let k = user_baru(&db, "hapusyatim", "penghuni", true, false, None).await;
    let tk = token_login(&mut app, &k.email, "password").await.unwrap();
    sqlx::query(
        "INSERT INTO notifications (id, type, notifiable_type, notifiable_id, data, created_at, updated_at) \
         VALUES ($1::uuid, 'App\\Notifications\\NotifikasiKos', 'App\\Models\\User', $2, '{}', now(), now())",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(k.id)
    .execute(&db)
    .await
    .unwrap();
    token_akun(&db, k.id, "reset", &format!("hapus-{acak}"), 60).await;
    sqlx::query(
        "INSERT INTO log_audit (aktor_id, aktor_nama, aksi, entitas, entitas_id, nilai_baru, dibuat_pada) \
         VALUES ($1, 'Uji Hapus', 'uji.hapus', 'uji', 8, '{}'::jsonb, now())",
    )
    .bind(k.id)
    .execute(&db)
    .await
    .unwrap();

    let (status, json) = json_req(
        &mut app,
        Some(&tk),
        "DELETE",
        "/api/pdp/data-saya",
        json!({"konfirmasi": "HAPUS"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["data"]["pesan"],
        "Identitas Anda sudah dilepas dari catatan kos ini. Riwayat pembayaran tetap tersimpan tanpa nama, karena catatan keuangan tidak boleh dihapus."
    );

    let (nama, email, peran, penghuni, pemilik, verif, wajib, hash): (
        String,
        String,
        String,
        Option<i64>,
        Option<i64>,
        bool,
        bool,
        String,
    ) = sqlx::query_as(
        "SELECT name, email, peran, penghuni_id, pemilik_id, \
                email_verified_at IS NOT NULL, wajib_ganti_sandi, password \
         FROM users WHERE id = $1",
    )
    .bind(k.id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(nama, "pengguna dihapus");
    assert_eq!(email, format!("dihapus+{}@invalid.local", k.id));
    assert_eq!(peran, "penghuni");
    assert_eq!(penghuni, None);
    assert_eq!(pemilik, None);
    assert!(!verif);
    assert!(!wajib);
    assert!(!bcrypt::verify("password", &hash).unwrap());
    for (tabel, kolom) in [
        ("personal_access_tokens", "tokenable_id"),
        ("notifications", "notifiable_id"),
        ("token_akun", "user_id"),
    ] {
        let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM {tabel} WHERE {kolom} = $1"
        )))
        .bind(k.id)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(n, 0, "{tabel}");
    }
    let (aktor, anon): (Option<i64>, String) = sqlx::query_as(
        "SELECT aktor_id, aktor_nama FROM log_audit \
         WHERE aksi = 'uji.hapus' AND entitas = 'uji' AND entitas_id = 8",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(aktor, None);
    assert_eq!(anon, "pengguna dihapus");
    assert_eq!(
        json_get(&mut app, &tk, "/api/me").await.0,
        StatusCode::UNAUTHORIZED
    );

    // Sukses penghuni: baris penghuni dianonimkan, tidak dihapus.
    let l = penghuni_baru(&db, "hapuspenghuni").await;
    let tl = token_login(&mut app, &l.email, "password").await.unwrap();
    let (penghuni_id,): (i64,) = sqlx::query_as("SELECT penghuni_id FROM users WHERE id = $1")
        .bind(l.id)
        .fetch_one(&db)
        .await
        .unwrap();
    let (status, _) = json_req(
        &mut app,
        Some(&tl),
        "DELETE",
        "/api/pdp/data-saya",
        json!({"konfirmasi": "HAPUS"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (nama, email, hp): (String, Option<String>, Option<String>) =
        sqlx::query_as("SELECT nama, email, no_hp FROM penghuni WHERE id = $1")
            .bind(penghuni_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(nama, "pengguna dihapus");
    assert_eq!(email, None);
    assert_eq!(hp, None);
}

/// Temuan audit #3: token login tidak boleh hidup selamanya di server.
#[tokio::test]
async fn token_login_kedaluwarsa_ditolak() {
    let Some(mut app) = app().await else { return };
    let Some(db) = pool().await else { return };

    let a = penghuni_baru(&db, "kedaluwarsa").await;
    let token = token_login(&mut app, &a.email, "password").await.unwrap();
    assert_eq!(
        json_get(&mut app, &token, "/api/me").await.0,
        StatusCode::OK
    );

    let id: i64 = token.split('|').next().unwrap().parse().unwrap();
    sqlx::query(
        "UPDATE personal_access_tokens SET expires_at = now() - interval '1 day' WHERE id = $1",
    )
    .bind(id)
    .execute(&db)
    .await
    .unwrap();

    let (status, json) = json_get(&mut app, &token, "/api/me").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{json}");
}

/// Regresi #6: baris users bisa tersimpan dengan kapital (data lama/impor);
/// lupa-sandi tetap harus menemukannya lewat lower(email).
#[tokio::test]
async fn lupa_sandi_menemukan_email_kapital() {
    let Some(mut app) = app().await else {
        eprintln!("skip: DATABASE_URL tidak disetel");
        return;
    };
    let db = pool().await.unwrap();
    let email = format!("Lupa{}@Huni.Test", acak());
    let (user_id,): (i64,) = sqlx::query_as(
        "INSERT INTO users (name, email, password, peran, email_verified_at, wajib_ganti_sandi, \
                created_at, updated_at) \
         SELECT $1, $2, password, 'penghuni', now(), false, now(), now() \
         FROM users WHERE email = 'penghuni@kos.test' RETURNING id",
    )
    .bind("Uji Email Kapital")
    .bind(&email)
    .fetch_one(&db)
    .await
    .unwrap();

    let (status, json) = json_req(
        &mut app,
        None,
        "POST",
        "/api/lupa-sandi",
        json!({ "email": email.to_lowercase() }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let ada: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM token_akun WHERE user_id = $1 AND jenis = 'reset')",
    )
    .bind(user_id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(ada, "token reset tidak ditulis untuk email kapital");
}

/// Regresi lintas-instance: hitungan pembatas disimpan di tabel `cache`
/// (paritas `CACHE_STORE=database`), bukan memori proses. Dua router atas
/// DB yang sama adalah dua instance; permintaan ke-4 (batas tautan 3/jam)
/// dari instance kedua harus tetap ditolak, dan lapis masuk (5 gagal/menit)
/// juga harus berlaku lintas instance.
#[tokio::test]
async fn pembatas_dibagi_lintas_instance() {
    let url = match std::env::var("DATABASE_URL") {
        Ok(u) if !u.is_empty() => u,
        _ => {
            eprintln!("skip: DATABASE_URL tidak disetel");
            return;
        }
    };
    let acak = acak();
    let db_a = huni_api::buat_pool(&url).await;
    let db_b = huni_api::buat_pool(&url).await;
    let mut app_a = router(AppState { db: db_a });
    let mut app_b = router(AppState { db: db_b });
    let email = format!("lintas{acak}@huni.test");

    // Tiga permintaan lupa-sandi lewat instance A: semuanya 200 (email tak
    // terdaftar pun dijawab 200 — paritas privasi Laravel).
    for _ in 0..3 {
        let (status, json) = json_req(
            &mut app_a,
            None,
            "POST",
            "/api/lupa-sandi",
            json!({ "email": &email }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{json}");
    }
    // Panggilan ke-4 lewat instance B: 429 — instance kedua melihat
    // hitungan instance pertama.
    let (status, json) = json_req(
        &mut app_b,
        None,
        "POST",
        "/api/lupa-sandi",
        json!({ "email": &email }),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap_or_default()
            .starts_with("Terlalu banyak permintaan tautan")
    );

    // Lapis masuk: lima gagal lewat instance A, percobaan ke-6 dari
    // instance B ditolak 429.
    let login = json!({ "email": &email, "password": "tebakan" });
    for _ in 0..5 {
        let (status, _) = json_req(&mut app_a, None, "POST", "/api/login", login.clone()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let (status, json) = json_req(&mut app_b, None, "POST", "/api/login", login).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap_or_default()
            .starts_with("Terlalu banyak percobaan masuk")
    );
}
