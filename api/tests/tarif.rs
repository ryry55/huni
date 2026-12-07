//! Tarif/kebijakan/komponen/usulan integration tests (PR #5). DATABASE_URL +
//! baseline + seed, else skipped. Nomor & tanggal diacak — tabel append-only.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use huni_api::{AppState, router};

async fn app() -> Option<axum::Router> {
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

#[tokio::test]
async fn tarif_dual_path_dan_duplikat() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let t_pemilik = token("pemilik@kos.test").await.unwrap();
    let t_pengelola = token("pengelola@kos.test").await.unwrap();
    let nomor = format!("TR{}", acak());
    let kamar_id = buat_kamar(&mut app, &t_pemilik, &nomor).await;
    let dari = format!("2027-{:02}-{:02}", acak() % 12 + 1, acak() % 27 + 1);

    // Pemilik: 201, baris tertulis, meta.diajukan=false.
    let (status, json) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::post("/api/tarif")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "kamar_id": kamar_id, "nilai": 750000, "berlaku_dari": dari }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    assert_eq!(json["meta"]["diajukan"], false);
    assert_eq!(json["data"]["nilai"], 750000);

    // Duplikat tanggal: 422 pesan Laravel.
    let (status, json) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::post("/api/tarif")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "kamar_id": kamar_id, "nilai": 800000, "berlaku_dari": dari }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        json["message"],
        "Kamar ini sudah punya tarif yang berlaku dari tanggal tersebut."
    );

    // Tanggal lain — pengelola: 202 usulan, tarif BELUM berubah.
    let dari2 = format!("2028-{:02}-{:02}", acak() % 12 + 1, acak() % 27 + 1);
    let (status, json) = kirim(
        &mut app,
        Some(&t_pengelola),
        Request::post("/api/tarif")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "kamar_id": kamar_id, "nilai": 900000, "berlaku_dari": dari2 }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    assert_eq!(json["meta"]["diajukan"], true);
    let usulan_id = json["data"]["id"].as_i64().unwrap();
    let ringkasan = json["data"]["ringkasan"].as_str().unwrap().to_string();

    let (_, antrean_awal) = kirim(
        &mut app,
        Some(&t_pengelola),
        Request::get("/api/usulan?status=menunggu")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let usulan_json = antrean_awal["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["id"] == usulan_id)
        .expect("usulan baru ada di antrean pengelola");
    assert_eq!(usulan_json["status"], "menunggu");
    assert_eq!(usulan_json["status_efektif"], "menunggu");

    // Pengajuan usulan memberi tahu pemilik melalui kotak masuk dalam transaksi.
    let (_, notifikasi) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::get("/api/notifikasi").body(Body::empty()).unwrap(),
    )
    .await;
    assert!(
        notifikasi["data"].as_array().unwrap().iter().any(|n| {
            n["peristiwa"] == "usulan.diajukan"
                && n["judul"] == "Usulan perubahan menunggu keputusan"
                && n["pesan"]
                    == format!("Sari Pengelola mengusulkan: {ringkasan} Usulan ditutup otomatis dalam 7 hari.")
        }),
        "usulan #{usulan_id} tidak menimbulkan notifikasi pemilik: {notifikasi}"
    );
    let (_, notifikasi_pengusul) = kirim(
        &mut app,
        Some(&t_pengelola),
        Request::get("/api/notifikasi").body(Body::empty()).unwrap(),
    )
    .await;
    assert!(
        !notifikasi_pengusul["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| {
                n["peristiwa"] == "usulan.diajukan"
                    && n["pesan"].as_str().is_some_and(|p| p.contains(&ringkasan))
            }),
        "pengusul tidak boleh menerima notifikasi usulannya sendiri: {notifikasi_pengusul}"
    );

    // GET /tarif: riwayat hanya 1 baris (usulan belum diterapkan).
    let (_, daftar) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::get(format!("/api/tarif?kamar_id={kamar_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(daftar["data"].as_array().unwrap().len(), 1, "{daftar}");

    // Pemilik menyetujui: baris tertulis + usulan disetujui.
    let (status, json) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::post(format!("/api/usulan/{usulan_id}/setujui"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["status"], "disetujui");

    // Kini 2 baris tarif.
    let (_, daftar2) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::get(format!("/api/tarif?kamar_id={kamar_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(daftar2["data"].as_array().unwrap().len(), 2);

    // Menyetujui ulang: 409 (keadaan berubah, bukan kiriman salah).
    let (status, _) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::post(format!("/api/usulan/{usulan_id}/setujui"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Pengelola tidak boleh memutuskan usulan (peran:pemilik).
    let (_, j2) = kirim(
        &mut app,
        Some(&t_pengelola),
        Request::post("/api/tarif")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "kamar_id": kamar_id, "nilai": 950000, "berlaku_dari": format!("2029-{}-15", acak() % 9 + 1) }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    let uid2 = j2["data"]["id"].as_i64().unwrap();
    let (status, json) = kirim(
        &mut app,
        Some(&t_pengelola),
        Request::post(format!("/api/usulan/{uid2}/setujui"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{json}");

    // Tolak dengan alasan wajib.
    let (status, json) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::post(format!("/api/usulan/{uid2}/tolak"))
            .header("content-type", "application/json")
            .body(Body::from(json!({ "alasan": "" }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    let (status, json) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::post(format!("/api/usulan/{uid2}/tolak"))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "alasan": "terlalu mahal untuk kamar ini" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["status"], "ditolak");
    assert_eq!(json["data"]["alasan"], "terlalu mahal untuk kamar ini");

    // Antrean: pengelola hanya melihat miliknya.
    let (_, antrean) = kirim(
        &mut app,
        Some(&t_pengelola),
        Request::get("/api/usulan").body(Body::empty()).unwrap(),
    )
    .await;
    for u in antrean["data"].as_array().unwrap() {
        assert_eq!(u["diajukan_oleh"]["nama"], "Sari Pengelola", "{u}");
    }
}

#[tokio::test]
async fn kebijakan_meta_dan_pratinjau() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let t_pemilik = token("pemilik@kos.test").await.unwrap();

    let (status, json) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::get("/api/kebijakan").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let meta = &json["meta"];
    for kunci in [
        "berlaku_pada",
        "berlaku",
        "kurang",
        "lengkap",
        "tipe",
        "pilihan",
        "kolom",
        "label_tipe",
        "tipe_global",
        "tipe_teks",
        "maks_teks",
        "boleh_menetapkan",
    ] {
        assert!(meta.get(kunci).is_some(), "meta.{kunci} hilang");
    }
    assert_eq!(meta["boleh_menetapkan"], true);

    // Pratinjau denda tanpa kebijakan: data null + alasan.
    let (status, json) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::get("/api/kebijakan/pratinjau-denda?pokok=1000000&hari_terlambat=3")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(
        json["data"].is_null() || json["data"]["denda"].is_i64(),
        "{json}"
    );

    // Tetapkan denda persen harian (seed mungkin sudah punya — skip bila bentrok).
    let dari = format!("2030-01-{:02}", acak() % 20 + 5);
    let (status, json) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::post("/api/kebijakan")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "tipe": "denda", "nilai": "persen_harian", "berlaku_dari": dari,
                    "persen": "1.00", "plafon_persen": "30", "masa_tenggang": 7
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    if status == StatusCode::CREATED {
        // Pratinjau pada masa berlaku kebijakan baru: 1.000.000 telat 10 hari,
        // tenggang 7 → hari denda 3 → 1%×3 = 30.000 (kebijakan seed 2026 tidak
        // berlaku lagi pada 2031).
        let (_, pratinjau) = kirim(
            &mut app,
            Some(&t_pemilik),
            Request::get(
                "/api/kebijakan/pratinjau-denda?pokok=1000000&hari_terlambat=10&berlaku_pada=2031-01-01",
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await;
        assert_eq!(pratinjau["data"]["denda"], 30000, "{pratinjau}");
        assert_eq!(pratinjau["data"]["plafon"], 300000);
        assert_eq!(pratinjau["data"]["hari_denda"], 3);
        assert_eq!(pratinjau["data"]["bentuk"], "persen");
    } else {
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    }

    // Kolom tak relevan ditolak: denda tanpa_denda + persen → 422.
    let (status, _) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::post("/api/kebijakan")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "tipe": "denda", "nilai": "tanpa_denda", "berlaku_dari": "2031-02-01",
                    "persen": "1.00"
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Tipe global menolak kamar_id.
    let (status, _) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::post("/api/kebijakan")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "tipe": "pola_tagihan", "nilai": "tanggal_1", "berlaku_dari": "2031-03-01", "kamar_id": 1 })
                    .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn komponen_biaya_dual_path() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let t_pemilik = token("pemilik@kos.test").await.unwrap();
    let t_pengelola = token("pengelola@kos.test").await.unwrap();
    let nama = format!("Keamanan {}", acak());

    // Pemilik: 201.
    let (status, json) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::post("/api/komponen-biaya")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "nama": nama, "nilai": 25000, "berlaku_dari": "2032-01-01" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    assert_eq!(json["meta"]["diajukan"], false);

    // Pengelola: 202 usulan.
    let nama2 = format!("Internet {}", acak());
    let (status, json) = kirim(
        &mut app,
        Some(&t_pengelola),
        Request::post("/api/komponen-biaya")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "nama": nama2, "nilai": 50000, "berlaku_dari": "2032-01-01" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    assert_eq!(json["meta"]["diajukan"], true);

    // GET /komponen-biaya hanya memuat komponen yang ditetapkan (bukan usulan).
    let (_, daftar) = kirim(
        &mut app,
        Some(&t_pemilik),
        Request::get("/api/komponen-biaya")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let ada = daftar["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|k| k["nama"].as_str() == Some(nama2.as_str()));
    assert!(!ada, "usulan belum boleh muncul di daftar: {daftar}");
}

/// Regresi #4: kebijakan khusus kamar menang atas global yang lebih baru —
/// persis pilihan `tagihan::kebijakan_berlaku`.
#[tokio::test]
async fn kebijakan_khusus_kamar_menang_atas_global_terbaru() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let t = token("pemilik@kos.test").await.unwrap();
    let kamar_id = buat_kamar(&mut app, &t, &format!("KP{}", acak())).await;
    let url = std::env::var("DATABASE_URL").unwrap();
    let db = huni_api::buat_pool(&url).await;

    let global = chrono::NaiveDate::from_ymd_opt(2089, 1, 1).unwrap()
        + chrono::Duration::days(i64::from(acak()) % 900_000);
    let khusus = global - chrono::Duration::days(30);
    sqlx::query(
        "INSERT INTO kebijakan_kos (tipe, kamar_id, nilai, persen, plafon_persen, masa_tenggang, \
                nominal, tanggal, berlaku_dari, dibuat_pada) \
         VALUES ('denda', NULL, 'persen_harian', '2.00', '40.00', 5, NULL, NULL, $1::date, now())",
    )
    .bind(global.to_string())
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO kebijakan_kos (tipe, kamar_id, nilai, persen, plafon_persen, masa_tenggang, \
                nominal, tanggal, berlaku_dari, dibuat_pada) \
         VALUES ('denda', $1, 'nominal_tetap', NULL, NULL, NULL, 100000, NULL, $2::date, now())",
    )
    .bind(kamar_id)
    .bind(khusus.to_string())
    .execute(&db)
    .await
    .unwrap();

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::get(format!(
            "/api/kebijakan?kamar_id={kamar_id}&berlaku_pada={global}"
        ))
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let denda = &json["meta"]["berlaku"]["denda"];
    assert_eq!(denda["nilai"], "nominal_tetap", "{json}");
    assert_eq!(denda["kamar"]["id"], kamar_id, "{json}");
    assert_eq!(denda["nominal"], 100_000, "{json}");

    // Tanpa kamar_id hanya kebijakan global; baris kamar tidak bocor.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::get(format!("/api/kebijakan?berlaku_pada={global}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["meta"]["berlaku"]["denda"]["nilai"], "persen_harian");
}

/// Regresi #3: usulan lewat 7 hari tidak boleh disetujui.
#[tokio::test]
async fn usulan_kedaluwarsa_ditolak_saat_diputuskan() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let t = token("pemilik@kos.test").await.unwrap();
    let url = std::env::var("DATABASE_URL").unwrap();
    let db = huni_api::buat_pool(&url).await;
    let pengelola: i64 =
        sqlx::query_scalar("SELECT id FROM users WHERE peran = 'pengelola' ORDER BY id LIMIT 1")
            .fetch_one(&db)
            .await
            .unwrap();
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO usulan_perubahan (tipe, payload, ringkasan, status, diajukan_oleh, \
                dibuat_pada, kedaluwarsa_pada) \
         VALUES ('kebijakan', '{}'::jsonb, 'Uji kedaluwarsa', 'menunggu', $1, \
                now() - interval '8 days', now() - interval '1 day') RETURNING id",
    )
    .bind(pengelola)
    .fetch_one(&db)
    .await
    .unwrap();

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post(format!("/api/usulan/{id}/setujui"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    // Pesan paritas Laravel: "ditutup otomatis", bukan kata "kedaluwarsa".
    assert!(
        json["message"]
            .as_str()
            .unwrap_or_default()
            .contains("ditutup otomatis"),
        "{json}"
    );
    let status_db: String = sqlx::query_scalar("SELECT status FROM usulan_perubahan WHERE id = $1")
        .bind(id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(status_db, "menunggu");
}
