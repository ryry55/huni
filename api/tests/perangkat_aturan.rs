//! Perangkat & aturan kos integration tests (PR #10). Needs DATABASE_URL and
//! APP_KEY with baseline + seed, else skipped. log_audit is append-only, so
//! names are randomized and assertions select by the id returned this run.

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

async fn json_req(
    app: &mut axum::Router,
    t: Option<&str>,
    metode: &str,
    jalur: &str,
    bodi: Value,
) -> (StatusCode, Value) {
    kirim(
        app,
        t,
        Request::builder()
            .method(metode)
            .uri(jalur)
            .header("content-type", "application/json")
            .body(Body::from(bodi.to_string()))
            .unwrap(),
    )
    .await
}

/// Kunci uji sama dengan fixture kripto.rs; tes dilewati tanpa APP_KEY.
fn kunci_ada() -> bool {
    if std::env::var("APP_KEY").is_err() {
        eprintln!("skip: APP_KEY tidak diset");
        return false;
    }
    true
}

#[tokio::test]
async fn perangkat_sandi_tidak_bocor_dan_audit_diff() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    if !kunci_ada() {
        return;
    }
    let Some(db) = pool().await else { return };
    let t = token("pemilik@kos.test").await.unwrap();
    let acak = acak();
    let nama = format!("WiFi Uji {acak}");
    let nama2 = format!("WiFi Lama {acak}");
    let sandi = format!("melati-{acak}");

    // Tambah: default jenis wifi/aktif/urutan, sandi tidak ikut di resource.
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "POST",
        "/api/perangkat",
        json!({
            "nama": &nama, "lokasi": "Lorong depan", "nama_pengguna": "kos_huni",
            "sandi": &sandi, "catatan": "Ganti tiap 3 bulan"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let id = json["data"]["id"].as_i64().unwrap();
    assert_eq!(json["data"]["jenis"], "wifi");
    assert_eq!(json["data"]["label_jenis"], "WiFi");
    assert_eq!(json["data"]["aktif"], true);
    assert_eq!(json["data"]["urutan"], 0);
    assert_eq!(json["data"]["ada_sandi"], true);
    assert!(json["data"].get("sandi").is_none(), "{json}");

    // Kolom DB terenkripsi, bukan teks biasa; huni bisa membacanya lagi.
    let tersimpan: String = sqlx::query_scalar("SELECT sandi FROM perangkat WHERE id = $1")
        .bind(id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_ne!(tersimpan, sandi);
    assert_eq!(huni_api::kripto::dekripsi(&tersimpan).unwrap(), sandi);

    // Index tidak pernah memuat sandi, baik kunci maupun nilainya.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/perangkat").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(
        json["meta"]["jenis"],
        json!(["wifi", "cctv", "rfid", "lainnya"])
    );
    assert_eq!(json["meta"]["label_jenis"]["rfid"], "Kartu RFID");
    let baris = json["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["id"] == id)
        .unwrap()
        .clone();
    assert!(baris.get("sandi").is_none(), "{baris}");
    assert_eq!(baris["ada_sandi"], true);
    assert!(!json.to_string().contains(&sandi));

    // Sandi hanya keluar lewat endpoint khusus.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::get(format!("/api/perangkat/{id}/sandi"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["sandi"], sandi);

    // Sandi kosong = jangan ganti, dan tidak ada perubahan = tidak ada audit.
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "PUT",
        &format!("/api/perangkat/{id}"),
        json!({ "nama": &nama, "sandi": "" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let sandi_sesudah: String = sqlx::query_scalar("SELECT sandi FROM perangkat WHERE id = $1")
        .bind(id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(sandi_sesudah, tersimpan);
    let jumlah: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM log_audit WHERE aksi = 'perangkat.ubah' AND entitas_id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(jumlah, 0);

    // Ganti sandi saja: audit mencatat fakta penggantian, bukan nilainya.
    let sandi2 = format!("baru-{acak}");
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "PUT",
        &format!("/api/perangkat/{id}"),
        json!({ "nama": &nama, "sandi": &sandi2 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let (lama, baru): (Option<Value>, Value) = sqlx::query_as(
        "SELECT nilai_lama, nilai_baru FROM log_audit \
         WHERE aksi = 'perangkat.ubah' AND entitas_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(lama, Some(json!([])), "PHP array kosong → []");
    assert_eq!(baru, json!({ "sandi_diganti": true }));
    let sandi_sesudah: String = sqlx::query_scalar("SELECT sandi FROM perangkat WHERE id = $1")
        .bind(id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(huni_api::kripto::dekripsi(&sandi_sesudah).unwrap(), sandi2);

    // Ubah nama: audit hanya kolom berubah.
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "PUT",
        &format!("/api/perangkat/{id}"),
        json!({ "nama": &nama2 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let (lama, baru): (Option<Value>, Value) = sqlx::query_as(
        "SELECT nilai_lama, nilai_baru FROM log_audit \
         WHERE aksi = 'perangkat.ubah' AND entitas_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(lama, Some(json!({ "nama": &nama })));
    assert_eq!(baru, json!({ "nama": &nama2 }));

    // Filter aktif: perangkat nonaktif tidak muncul di daftar aktif.
    let nama_mati = format!("CCTV Mati {acak}");
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "POST",
        "/api/perangkat",
        json!({ "jenis": "cctv", "nama": &nama_mati, "aktif": false, "urutan": 3 }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let id_mati = json["data"]["id"].as_i64().unwrap();
    assert_eq!(json["data"]["jenis"], "cctv");
    assert_eq!(json["data"]["label_jenis"], "CCTV");
    assert_eq!(json["data"]["ada_sandi"], false);
    let (_, json) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/perangkat?aktif=0")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert!(
        json["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["id"] == id_mati)
    );
    let (_, json) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/perangkat?aktif=1")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert!(
        !json["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["id"] == id_mati)
    );

    // Hapus: audit menyimpan salinan lengkap, tetap tanpa sandi.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::delete(format!("/api/perangkat/{id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["id"], id);
    let lama: Option<Value> = sqlx::query_scalar(
        "SELECT nilai_lama FROM log_audit \
         WHERE aksi = 'perangkat.hapus' AND entitas_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    let lama = lama.unwrap();
    assert_eq!(lama["id"], id);
    assert_eq!(lama["ada_sandi"], true);
    assert!(lama.get("sandi").is_none(), "{lama}");
    assert!(!lama.to_string().contains(&sandi2));
    let baru_null: bool = sqlx::query_scalar(
        "SELECT nilai_baru IS NULL FROM log_audit \
         WHERE aksi = 'perangkat.hapus' AND entitas_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(baru_null, "hapus = PHP null, bukan objek kosong");

    let _ = kirim(
        &mut app,
        Some(&t),
        Request::delete(format!("/api/perangkat/{id_mati}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
}

#[tokio::test]
async fn validasi_perangkat_dan_aturan_verbatim() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let t = token("pemilik@kos.test").await.unwrap();

    let kasus = [
        (
            json!({ "nama": "A" }),
            "nama",
            "Nama perangkat minimal 2 huruf.",
        ),
        (
            json!({ "jenis": "kulkas", "nama": "WiFi Uji" }),
            "jenis",
            "Jenis perangkat harus WiFi, CCTV, kartu RFID, atau lainnya.",
        ),
        (
            json!({ "nama": "WiFi Uji", "lokasi": "x".repeat(81) }),
            "lokasi",
            "Letak perangkat maksimal 80 huruf.",
        ),
        (
            json!({ "nama": "WiFi Uji", "nama_pengguna": "x".repeat(81) }),
            "nama_pengguna",
            "Nama pengguna atau SSID maksimal 80 huruf.",
        ),
        (
            json!({ "nama": "WiFi Uji", "sandi": "x".repeat(121) }),
            "sandi",
            "Sandi maksimal 120 huruf.",
        ),
        (
            json!({ "nama": "WiFi Uji", "catatan": "x".repeat(201) }),
            "catatan",
            "Catatan maksimal 200 huruf.",
        ),
        (
            json!({ "nama": "WiFi Uji", "urutan": "dua" }),
            "urutan",
            "Urutan harus angka bulat.",
        ),
        (
            json!({ "nama": "WiFi Uji", "urutan": 70000 }),
            "urutan",
            "urutan tidak boleh lebih besar dari 65535.",
        ),
        (
            json!({ "nama": "WiFi Uji", "aktif": "ya" }),
            "aktif",
            "aktif harus bernilai benar atau salah.",
        ),
    ];
    for (bodi, bidang, pesan) in kasus {
        let (status, json) =
            json_req(&mut app, Some(&t), "POST", "/api/perangkat", bodi.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bodi} → {json}");
        assert_eq!(json["message"], pesan, "{bodi}");
        assert_eq!(json["errors"][bidang][0], pesan, "{bodi}");
    }
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "POST",
        "/api/perangkat",
        json!({ "nama": "x".repeat(61) }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Nama perangkat maksimal 60 huruf.");
    let (status, json) = json_req(&mut app, Some(&t), "POST", "/api/perangkat", json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Nama perangkat wajib diisi.");

    // 404 binding sebelum validasi.
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "PUT",
        "/api/perangkat/99999999",
        json!({ "nama": "A" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json["message"], "Perangkat tidak ditemukan.");

    // Aturan: required/max verbatim.
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "POST",
        "/api/aturan",
        json!({ "isi": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Judul aturan wajib diisi.");
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "POST",
        "/api/aturan",
        json!({ "judul": "x".repeat(121), "isi": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Judul aturan maksimal 120 karakter.");
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "POST",
        "/api/aturan",
        json!({ "judul": "Judul" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Isi aturan wajib diisi.");
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "POST",
        "/api/aturan",
        json!({ "judul": "Judul", "isi": "x".repeat(5001) }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Isi aturan maksimal 5000 karakter.");
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "PUT",
        "/api/aturan/99999999",
        json!({ "judul": "Judul", "isi": "Isi" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json["message"], "Aturan tidak ditemukan.");
}

#[tokio::test]
async fn aturan_default_diff_audit_dan_hapus() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };
    let t = token("pemilik@kos.test").await.unwrap();
    let judul = format!("Jam malam {}", acak());

    // Kunci absen jatuh ke default kolom: kategori umum, aktif, urutan 0.
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "POST",
        "/api/aturan",
        json!({ "judul": &judul, "isi": "Tamat 23:00." }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let id = json["data"]["id"].as_i64().unwrap();
    assert_eq!(json["data"]["kategori"], "umum");
    assert_eq!(json["data"]["aktif"], true);
    assert_eq!(json["data"]["urutan"], 0);
    assert_eq!(json["data"]["sanksi"], Value::Null);

    let (_, json) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/aturan").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(
        json["meta"]["kategori"],
        json!([
            "umum",
            "kebersihan",
            "keamanan",
            "tamu",
            "pembayaran",
            "lainnya"
        ])
    );

    // Audit tambah: salinan domain tanpa id.
    let baru: Value = sqlx::query_scalar(
        "SELECT nilai_baru FROM log_audit \
         WHERE aksi = 'aturan.tambah' AND entitas = 'aturan_kos' AND entitas_id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        baru,
        json!({
            "judul": &judul, "kategori": "umum", "isi": "Tamat 23:00.",
            "sanksi": null, "urutan": 0, "aktif": true
        })
    );
    assert!(baru.get("id").is_none());

    // Ubah hanya judul → audit hanya judul.
    let judul2 = format!("Jam malam baru {}", acak());
    let (status, json) = json_req(
        &mut app,
        Some(&t),
        "PUT",
        &format!("/api/aturan/{id}"),
        json!({ "judul": &judul2, "isi": "Tamat 23:00." }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let (lama, baru): (Option<Value>, Value) = sqlx::query_as(
        "SELECT nilai_lama, nilai_baru FROM log_audit \
         WHERE aksi = 'aturan.ubah' AND entitas_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(lama, Some(json!({ "judul": &judul })));
    assert_eq!(baru, json!({ "judul": &judul2 }));
    let jumlah: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM log_audit WHERE aksi = 'aturan.ubah' AND entitas_id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();

    // Tanpa perubahan → tidak ada baris audit baru.
    let (status, _) = json_req(
        &mut app,
        Some(&t),
        "PUT",
        &format!("/api/aturan/{id}"),
        json!({ "judul": &judul2, "isi": "Tamat 23:00." }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let jumlah2: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM log_audit WHERE aksi = 'aturan.ubah' AND entitas_id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(jumlah2, jumlah);

    // Hapus: nilai_lama domain lengkap tanpa id.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::delete(format!("/api/aturan/{id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["id"], id);
    let lama: Option<Value> = sqlx::query_scalar(
        "SELECT nilai_lama FROM log_audit \
         WHERE aksi = 'aturan.hapus' AND entitas_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        lama.unwrap(),
        json!({
            "judul": &judul2, "kategori": "umum", "isi": "Tamat 23:00.",
            "sanksi": null, "urutan": 0, "aktif": true
        })
    );
}

#[tokio::test]
async fn peran_wewenang_dan_perangkat_penghuni() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    if !kunci_ada() {
        return;
    }
    let Some(db) = pool().await else { return };
    let t = token("pemilik@kos.test").await.unwrap();

    // Penghuni tidak boleh melihat daftar pengurus.
    let Some(t_penghuni) = token("penghuni@kos.test").await else {
        eprintln!("skip: login penghuni");
        return;
    };
    let (status, json) = kirim(
        &mut app,
        Some(&t_penghuni),
        Request::get("/api/perangkat").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        json["message"],
        "Peran Anda tidak berhak mengakses sumber daya ini."
    );
    let (status, _json) = kirim(
        &mut app,
        Some(&t_penghuni),
        Request::get("/api/aturan").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, json) = json_req(
        &mut app,
        Some(&t_penghuni),
        "POST",
        "/api/perangkat",
        json!({ "nama": "WiFi Liar" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        json["message"],
        "Akun Anda tidak memiliki wewenang untuk tindakan ini."
    );

    // Tanpa kontrak aktif: [] (200), bukan galat. Kontrak aktif sisa run yang
    // gagal dibersihkan dulu supaya asersi ini tidak bergantung pada riwayat.
    sqlx::query(
        "DELETE FROM kontrak WHERE status = 'aktif' AND penghuni_id = \
         (SELECT penghuni_id FROM users WHERE email = 'penghuni@kos.test')",
    )
    .execute(&db)
    .await
    .unwrap();
    let (status, json) = kirim(
        &mut app,
        Some(&t_penghuni),
        Request::get("/api/penghuni/perangkat")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"], json!([]));

    // Dengan kontrak aktif: hanya WiFi aktif, sandi ikut.
    let acak = acak();
    let nama = format!("WiFi Penghuni {acak}");
    let nama_mati = format!("WiFi Mati {acak}");
    let nama_cctv = format!("CCTV Rahasia {acak}");
    let mut ids = Vec::new();
    for bodi in [
        json!({ "nama": &nama, "sandi": "rahasia123" }),
        json!({ "nama": &nama_mati, "sandi": "mati123", "aktif": false }),
        json!({ "jenis": "cctv", "nama": &nama_cctv, "sandi": "cctv123" }),
    ] {
        let (status, json) = json_req(&mut app, Some(&t), "POST", "/api/perangkat", bodi).await;
        assert_eq!(status, StatusCode::CREATED, "{json}");
        ids.push(json["data"]["id"].as_i64().unwrap());
    }

    // Kontrak aktif untuk penghuni seed (users.penghuni_id = 1).
    let kontrak: Option<i64> = sqlx::query_scalar(
        "INSERT INTO kontrak (kamar_id, penghuni_id, tgl_masuk, tarif_awal, status, created_at, updated_at) \
         SELECT k.id, 1, CURRENT_DATE, 1000000, 'aktif', now(), now() FROM kamar k \
         WHERE NOT EXISTS (SELECT 1 FROM kontrak c WHERE c.kamar_id = k.id AND c.status IN ('aktif','dipesan')) \
         ORDER BY k.id LIMIT 1 RETURNING id",
    )
    .fetch_optional(&db)
    .await
    .unwrap();

    if kontrak.is_some() {
        let (status, json) = kirim(
            &mut app,
            Some(&t_penghuni),
            Request::get("/api/penghuni/perangkat")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{json}");
        let data = json["data"].as_array().unwrap();
        let baris = data.iter().find(|b| b["nama"] == nama);
        assert!(baris.is_some(), "{json}");
        let baris = baris.unwrap();
        assert_eq!(baris["sandi"], "rahasia123");
        let obj = baris.as_object().unwrap();
        assert_eq!(obj.len(), 6, "{baris}");
        for kunci in ["id", "nama", "lokasi", "nama_pengguna", "sandi", "catatan"] {
            assert!(obj.contains_key(kunci), "{baris}");
        }
        assert!(!data.iter().any(|b| b["nama"] == nama_mati));
        assert!(!data.iter().any(|b| b["nama"] == nama_cctv));
    }

    if let Some(id) = kontrak {
        let _ = sqlx::query("DELETE FROM kontrak WHERE id = $1")
            .bind(id)
            .execute(&db)
            .await;
    }
    for id in ids {
        let _ = kirim(
            &mut app,
            Some(&t),
            Request::delete(format!("/api/perangkat/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    }
}
