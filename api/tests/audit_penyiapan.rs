//! Audit log, status penyiapan, dan denda (PR #11). DATABASE_URL + baseline +
//! seed, else skipped. Log audit append-only: setiap uji memakai nama entitas
//! unik dan memilih barisnya sendiri.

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

async fn get(app: &mut axum::Router, t: &str, jalur: &str) -> (StatusCode, Value) {
    kirim(
        app,
        Some(t),
        Request::get(jalur).body(Body::empty()).unwrap(),
    )
    .await
}

#[tokio::test]
async fn audit_log_filter_meta_waktu_dan_izin() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };
    let t = token("pemilik@kos.test").await.unwrap();
    let acak = acak();
    let entitas = format!("uji{acak}");

    // Dua baris: yang lebih baru harus tampil lebih dulu walau detiknya sama
    // (pemutus id). nilai_lama null, nilai_baru objek.
    let (id_lama,): (i64,) = sqlx::query_as(
        "INSERT INTO log_audit (aktor_id, aktor_nama, aksi, entitas, entitas_id, \
                nilai_lama, nilai_baru, dibuat_pada) \
         VALUES (1, 'Pemilik Kos', 'uji.satu', $1, $2, NULL, '{\"n\": 1}'::jsonb, now() - interval '1 minute') \
         RETURNING id",
    )
    .bind(&entitas)
    .bind(10_000 + acak as i64)
    .fetch_one(&db)
    .await
    .unwrap();
    let (id_baru,): (i64,) = sqlx::query_as(
        "INSERT INTO log_audit (aktor_id, aktor_nama, aksi, entitas, entitas_id, \
                nilai_lama, nilai_baru, dibuat_pada) \
         VALUES (1, 'Pemilik Kos', 'uji.dua', $1, $2, NULL, '{\"n\": 2}'::jsonb, now()) \
         RETURNING id",
    )
    .bind(&entitas)
    .bind(20_000 + acak as i64)
    .fetch_one(&db)
    .await
    .unwrap();

    let (status, json) = get(&mut app, &t, &format!("/api/audit-log?entitas={entitas}")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 2, "{json}");
    assert_eq!(data[0]["id"], id_baru);
    assert_eq!(data[1]["id"], id_lama);
    assert_eq!(data[0]["nilai_lama"], Value::Null);
    assert_eq!(data[0]["nilai_baru"], json!({ "n": 2 }));
    let waktu = data[0]["waktu"].as_str().unwrap();
    assert!(waktu.ends_with("+07:00"), "{waktu}");
    assert_eq!(waktu.len(), 25, "toIso8601String detik: {waktu}");
    assert_eq!(data[0]["aktor_nama"], "Pemilik Kos");
    assert_eq!(data[0]["aktor_id"], 1);
    assert_eq!(
        json["meta"],
        json!({ "jumlah": 2, "batas": 200, "dipotong": false })
    );

    // Filter aksi, entitas_id, aktor_id.
    let (_, json) = get(
        &mut app,
        &t,
        &format!("/api/audit-log?entitas={entitas}&aksi=uji.satu"),
    )
    .await;
    assert_eq!(json["data"].as_array().unwrap().len(), 1, "{json}");
    let (_, json) = get(
        &mut app,
        &t,
        &format!(
            "/api/audit-log?entitas={entitas}&entitas_id={}",
            20_000 + acak as i64
        ),
    )
    .await;
    assert_eq!(json["data"].as_array().unwrap().len(), 1, "{json}");
    assert_eq!(json["data"][0]["id"], id_baru);
    let (_, json) = get(
        &mut app,
        &t,
        &format!("/api/audit-log?entitas={entitas}&aktor_id=1"),
    )
    .await;
    assert_eq!(json["data"].as_array().unwrap().len(), 2, "{json}");

    // Batas + dipotong.
    let (_, json) = get(
        &mut app,
        &t,
        &format!("/api/audit-log?entitas={entitas}&batas=1"),
    )
    .await;
    assert_eq!(json["data"].as_array().unwrap().len(), 1, "{json}");
    assert_eq!(
        json["meta"],
        json!({ "jumlah": 1, "batas": 1, "dipotong": true })
    );
    let (_, json) = get(
        &mut app,
        &t,
        &format!("/api/audit-log?entitas={entitas}&batas=5"),
    )
    .await;
    assert_eq!(
        json["meta"],
        json!({ "jumlah": 2, "batas": 5, "dipotong": false })
    );

    // Validasi inline (pesan standar Laravel).
    for (jalur, bidang, pesan) in [
        (
            "/api/audit-log?batas=501".to_string(),
            "batas",
            "batas tidak boleh lebih dari 500.",
        ),
        (
            "/api/audit-log?batas=0".to_string(),
            "batas",
            "batas harus setidaknya 1.",
        ),
        (
            "/api/audit-log?batas=dua".to_string(),
            "batas",
            "batas harus berupa bilangan bulat.",
        ),
        (
            format!("/api/audit-log?entitas={}", "x".repeat(41)),
            "entitas",
            "entitas tidak boleh lebih dari 40 karakter.",
        ),
        (
            "/api/audit-log?entitas_id=abc".to_string(),
            "entitas_id",
            "entitas_id harus berupa bilangan bulat.",
        ),
    ] {
        let (status, json) = get(&mut app, &t, &jalur).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{jalur} → {json}");
        assert_eq!(json["errors"][bidang][0], pesan, "{jalur}");
    }

    // Penghuni ditolak; pengelola seed tidak punya baca_audit.
    let t_penghuni = token("penghuni@kos.test").await.unwrap();
    let (status, json) = get(&mut app, &t_penghuni, "/api/audit-log").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        json["message"],
        "Akun Anda tidak memiliki wewenang untuk tindakan ini."
    );
    let t_pengelola = token("pengelola@kos.test").await.unwrap();
    let (status, json) = get(&mut app, &t_pengelola, "/api/audit-log").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{json}");

    // Tidak ada jalur tulis.
    let (status, _) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/audit-log")
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn penyiapan_bentuk_data_dan_pemilik_saja() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };
    let t = token("pemilik@kos.test").await.unwrap();

    let (status, json) = get(&mut app, &t, "/api/penyiapan").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let d = &json["data"];
    assert_eq!(d["jumlah_wajib"], 4);
    let langkah = d["langkah"].as_array().unwrap();
    assert_eq!(langkah.len(), 5);
    assert_eq!(
        langkah
            .iter()
            .map(|l| l["kunci"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["kebijakan", "kamar", "tarif", "rekening", "penghuni"]
    );
    for l in langkah {
        for kunci in [
            "kunci",
            "judul",
            "keterangan",
            "selesai",
            "wajib",
            "rincian",
            "tautan",
            "aksi",
        ] {
            assert!(l.get(kunci).is_some(), "langkah kehilangan {kunci}: {l}");
        }
    }
    assert_eq!(langkah[4]["wajib"], false);
    assert_eq!(langkah[4]["rincian"], Value::Null);
    assert_eq!(
        d["selesai"],
        d["jumlah_selesai"].as_u64().unwrap() == 4,
        "{json}"
    );

    // Rincian dihitung dari data yang benar-benar ada.
    let kamar: Vec<(String, bool)> = sqlx::query_as(
        "SELECT k.nomor, EXISTS (SELECT 1 FROM tarif_sewa t WHERE t.kamar_id = k.id) \
         FROM kamar k ORDER BY k.nomor",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    let rekening: i64 = sqlx::query_scalar("SELECT count(*) FROM rekening WHERE aktif = true")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        langkah[1]["rincian"],
        format!("{} kamar terdaftar.", kamar.len())
    );
    let harapan_rekening = if rekening > 0 {
        format!("{rekening} rekening aktif.")
    } else {
        "Belum ada rekening aktif.".to_string()
    };
    assert_eq!(langkah[3]["rincian"], harapan_rekening);
    if kamar.iter().all(|(_, punya)| *punya) {
        assert_eq!(langkah[2]["rincian"], "Semua kamar sudah punya tarif.");
    } else {
        assert!(
            langkah[2]["rincian"]
                .as_str()
                .unwrap()
                .starts_with("Belum bertarif: "),
            "{json}"
        );
    }

    // Pengelola boleh membaca (tanpa wewenang), penghuni tidak.
    let t_pengelola = token("pengelola@kos.test").await.unwrap();
    let (status, _) = get(&mut app, &t_pengelola, "/api/penyiapan").await;
    assert_eq!(status, StatusCode::OK);
    let t_penghuni = token("penghuni@kos.test").await.unwrap();
    let (status, _) = get(&mut app, &t_penghuni, "/api/penyiapan").await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // /pemilik/saja
    let (status, json) = get(&mut app, &t, "/api/pemilik/saja").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["data"]["pesan"],
        "Hanya pemilik yang bisa membaca ini."
    );
    let (status, json) = get(&mut app, &t_pengelola, "/api/pemilik/saja").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{json}");
    assert_eq!(
        json["message"],
        "Peran Anda tidak berhak mengakses sumber daya ini."
    );
}

/// Buat tagihan langsung dengan dokumen kebijakan beku; menghindari alur
/// penerbitan yang sudah diuji PR #7 dan membuat angka denda deterministik.
async fn buat_tagihan(
    db: &PgPool,
    kontrak: i64,
    jatuh_tempo_offset: i32,
    kebijakan: Value,
    dimaafkan: i64,
) -> i64 {
    // Hari WIB yang dipakai aplikasi, bukan CURRENT_DATE DB (UTC) —
    // antara 00:00-07:00 WIB offsetnya bergeser satu.
    let wib = chrono::Utc::now()
        .with_timezone(&chrono::FixedOffset::east_opt(7 * 3600).unwrap())
        .date_naive()
        .to_string();
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO tagihan (kontrak_id, periode, pokok, jatuh_tempo, status, \
                tarif_terpakai, terbit_pada, created_at, updated_at, kebijakan_terpakai, denda_dimaafkan, alasan_maaf_denda) \
         VALUES ($1, DATE '2100-01-01' + $2::int, 1500000, $6::date - $3::int, 'belum_bayar', \
                '{}'::json, now(), now(), now(), $4::jsonb, $5, CASE WHEN $5 > 0 THEN 'Uji pemaafan' END) \
         RETURNING id",
    )
    .bind(kontrak)
    .bind(acak() as i32)
    .bind(jatuh_tempo_offset)
    .bind(kebijakan.to_string())
    .bind(dimaafkan)
    .bind(&wib)
    .fetch_one(db)
    .await
    .unwrap();
    id
}

fn denda_kebijakan(
    tipe: &str,
    persen: Option<&str>,
    plafon: Option<&str>,
    tenggang: i64,
    nominal: i64,
) -> Value {
    json!({ "denda": {
        "tipe": tipe, "persen": persen, "plafon_persen": plafon,
        "masa_tenggang": tenggang, "nominal": nominal
    }})
}

#[tokio::test]
async fn denda_19_field_plafon_pemaafan_dan_404() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };
    let t = token("pemilik@kos.test").await.unwrap();
    let (kontrak,): (i64,) = sqlx::query_as("SELECT id FROM kontrak ORDER BY id LIMIT 1")
        .fetch_one(&db)
        .await
        .unwrap();

    // 1%/hari, plafon 30%, tenggang 7. Terlambat 8 hari → 1 hari denda = 15.000.
    let id_ringan = buat_tagihan(
        &db,
        kontrak,
        8,
        denda_kebijakan("persen_harian", Some("1.00"), Some("30.00"), 7, 0),
        0,
    )
    .await;
    let (status, json) = get(&mut app, &t, &format!("/api/tagihan/{id_ringan}/denda")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let d = &json["data"];
    assert_eq!(d.as_object().unwrap().len(), 19, "{d}");
    // SQL_TAGIHAN dipakai juga oleh index/show; pastikan kolom bersalias benar.
    let (status, json) = get(&mut app, &t, "/api/tagihan").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(
        json["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["id"] == id_ringan)
    );
    let (status, json) = get(&mut app, &t, &format!("/api/tagihan/{id_ringan}")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["id"], id_ringan);
    assert_eq!(json["data"]["kontrak"]["id"], kontrak);
    assert_eq!(d["tipe"], "persen_harian");
    assert_eq!(d["bentuk"], "persen");
    assert_eq!(d["berjalan"], true);
    assert_eq!(d["pokok"], 1_500_000);
    assert_eq!(d["hari_terlambat"], 8);
    assert_eq!(d["masa_tenggang"], 7);
    assert_eq!(d["hari_denda"], 1);
    assert_eq!(d["denda"], 15_000);
    assert_eq!(d["denda_sebelum_maaf"], 15_000);
    assert_eq!(d["dimaafkan"], 0);
    assert_eq!(d["ada_pemaafan"], false);
    assert_eq!(d["plafon"], 450_000);
    assert_eq!(d["sisa_hari_ke_plafon"], 29);
    assert_eq!(d["total"], 1_515_000);
    assert_eq!(d["status"], "belum_bayar");
    assert_eq!(d["berhenti"], false);
    assert_eq!(d["alasan_berhenti"], "");

    // Terlambat 40 hari → denda menyentuh plafon 30%.
    let id_lama = buat_tagihan(
        &db,
        kontrak,
        40,
        denda_kebijakan("persen_harian", Some("1.00"), Some("30.00"), 7, 0),
        0,
    )
    .await;
    let (_, json) = get(&mut app, &t, &format!("/api/tagihan/{id_lama}/denda")).await;
    let d = &json["data"];
    assert_eq!(d["hari_terlambat"], 40);
    assert_eq!(d["hari_denda"], 33);
    assert_eq!(d["denda"], 450_000);
    assert_eq!(d["sisa_hari_ke_plafon"], 0);
    assert_eq!(d["total"], 1_950_000);

    // Pemaafan mengurangi denda, bukan riwayatnya.
    let id_maaf = buat_tagihan(
        &db,
        kontrak,
        8,
        denda_kebijakan("persen_harian", Some("1.00"), Some("30.00"), 7, 0),
        10_000,
    )
    .await;
    let (_, json) = get(&mut app, &t, &format!("/api/tagihan/{id_maaf}/denda")).await;
    let d = &json["data"];
    assert_eq!(d["denda_sebelum_maaf"], 15_000);
    assert_eq!(d["dimaafkan"], 10_000);
    assert_eq!(d["denda"], 5_000);
    assert_eq!(d["ada_pemaafan"], true);
    assert_eq!(d["total"], 1_505_000);

    // Nominal tetap: tak berplafon, tak berjalan.
    let id_nominal = buat_tagihan(
        &db,
        kontrak,
        8,
        denda_kebijakan("nominal_tetap", None, None, 0, 50_000),
        0,
    )
    .await;
    let (_, json) = get(&mut app, &t, &format!("/api/tagihan/{id_nominal}/denda")).await;
    let d = &json["data"];
    assert_eq!(d["tipe"], "nominal_tetap");
    assert_eq!(d["bentuk"], "nominal");
    assert_eq!(d["berjalan"], false);
    assert_eq!(d["denda"], 50_000);
    assert_eq!(d["plafon"], Value::Null);
    assert_eq!(d["sisa_hari_ke_plafon"], Value::Null);
    assert_eq!(d["total"], 1_550_000);

    // Tanpa denda.
    let id_tanpa = buat_tagihan(
        &db,
        kontrak,
        8,
        denda_kebijakan("tanpa_denda", None, None, 0, 0),
        0,
    )
    .await;
    let (_, json) = get(&mut app, &t, &format!("/api/tagihan/{id_tanpa}/denda")).await;
    let d = &json["data"];
    assert_eq!(d["bentuk"], "tanpa");
    assert_eq!(d["denda"], 0);
    assert_eq!(d["plafon"], Value::Null);
    assert_eq!(d["total"], 1_500_000);

    // Pengelola boleh; penghuni lain → 404 (bukan 403, R-07).
    let t_pengelola = token("pengelola@kos.test").await.unwrap();
    let (status, _) = get(
        &mut app,
        &t_pengelola,
        &format!("/api/tagihan/{id_ringan}/denda"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let acak = acak();
    let email = format!("denda{acak}@huni.test");
    sqlx::query(
        "INSERT INTO users (name, email, password, peran, penghuni_id, email_verified_at, \
                wajib_ganti_sandi, created_at, updated_at) \
         SELECT 'Uji Denda Lain', $1, password, 'penghuni', NULL, now(), false, now(), now() \
         FROM users WHERE email = 'penghuni@kos.test'",
    )
    .bind(&email)
    .execute(&db)
    .await
    .unwrap();
    let t_lain = token(&email).await.unwrap();
    let (status, json) = get(
        &mut app,
        &t_lain,
        &format!("/api/tagihan/{id_ringan}/denda"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json["message"], "Tagihan tidak ditemukan.");

    // Bersihkan tagihan uji (tanpa menyentuh audit).
    sqlx::query("DELETE FROM tagihan WHERE id = ANY($1)")
        .bind(&[id_ringan, id_lama, id_maaf, id_nominal, id_tanpa][..])
        .execute(&db)
        .await
        .unwrap();
}
