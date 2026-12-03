//! Portal penghuni (PR #13): 4 endpoint baca. DATABASE_URL wajib.
//! Satu fungsi uji karena kontrak/aturan/rekening memakai data bersama.

use axum::body::{Body, Bytes};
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
) -> (StatusCode, Bytes) {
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
    (status, bytes)
}

async fn get(app: &mut axum::Router, token: Option<&str>, jalur: &str) -> (StatusCode, Value) {
    let (status, bytes) = kirim(app, token, Request::get(jalur).body(Body::empty()).unwrap()).await;
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn json_req(
    app: &mut axum::Router,
    token: &str,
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
    let (status, bytes) = kirim(app, Some(token), req).await;
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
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
    let (_, bytes) = kirim(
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
    let json: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    json["data"]["token"].as_str().map(|s| s.to_string())
}

/// Penghuni + pengguna baru, terpisah dari seed supaya tes paralel tidak
/// saling menghapus kontrak penghuni 1 (perangkat_aturan).
async fn pengguna_penghuni(db: &PgPool) -> (String, i64, String) {
    let acak = acak();
    let email = format!("portal{acak}@huni.test");
    let nama = format!("Penghuni Portal {acak}");
    let (penghuni,): (i64,) = sqlx::query_as(
        "INSERT INTO penghuni (nama, email, no_hp, created_at, updated_at) \
         VALUES ($1, $2, '08123456789', now(), now()) RETURNING id",
    )
    .bind(&nama)
    .bind(&email)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO users (name, email, password, peran, penghuni_id, email_verified_at, \
                created_at, updated_at) \
         SELECT $1, $2, password, 'penghuni', $3, now(), now(), now() \
         FROM users WHERE email = 'penghuni@kos.test'",
    )
    .bind(&nama)
    .bind(&email)
    .bind(penghuni)
    .execute(db)
    .await
    .unwrap();
    (email, penghuni, nama)
}

async fn kontrak_aktif(db: &PgPool, penghuni: i64) -> Option<(i64, i64)> {
    let kamar: i64 = sqlx::query_scalar(
        "SELECT k.id FROM kamar k \
         WHERE NOT EXISTS (SELECT 1 FROM kontrak c WHERE c.kamar_id = k.id AND c.status IN ('aktif','dipesan')) \
         ORDER BY k.id LIMIT 1",
    )
    .fetch_one(db)
    .await
    .unwrap();
    let kontrak: i64 = sqlx::query_scalar(
        "INSERT INTO kontrak (kamar_id, penghuni_id, tgl_masuk, tarif_awal, status, created_at, updated_at) \
         VALUES ($1, $2, CURRENT_DATE, 1250000, 'aktif', now(), now()) RETURNING id",
    )
    .bind(kamar)
    .bind(penghuni)
    .fetch_one(db)
    .await
    .unwrap();
    Some((kontrak, kamar))
}

async fn buat_tagihan(db: &PgPool, kontrak: i64, status: &str, maaf: i64) -> (i64, String) {
    let (id, periode): (i64, String) = sqlx::query_as(
        "INSERT INTO tagihan (kontrak_id, periode, pokok, jatuh_tempo, status, tarif_terpakai, \
                terbit_pada, created_at, updated_at, denda_dimaafkan, denda_dimaafkan_oleh, \
                alasan_maaf_denda, denda_dimaafkan_pada, \
                alasan_batal, dibatalkan_pada, dibatalkan_oleh) \
         VALUES ($1, DATE '2100-01-01' + (nextval('tagihan_id_seq') % 20000)::int, \
                1000000, CURRENT_DATE, $2, '{}'::json, now(), now(), now(), $3, \
                CASE WHEN $3 > 0 THEN 1 ELSE NULL END, \
                CASE WHEN $3 > 0 THEN 'uji portal' ELSE NULL END, \
                CASE WHEN $3 > 0 THEN now() ELSE NULL END, \
                CASE WHEN $2 = 'dibatalkan' THEN 'uji portal' ELSE NULL END, \
                CASE WHEN $2 = 'dibatalkan' THEN now() ELSE NULL END, \
                CASE WHEN $2 = 'dibatalkan' THEN 1 ELSE NULL END) \
         RETURNING id, periode::text",
    )
    .bind(kontrak)
    .bind(status)
    .bind(maaf)
    .fetch_one(db)
    .await
    .unwrap();
    (id, periode)
}

#[tokio::test]
async fn portal_penghuni_bentuk_dan_isolasi() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };

    let (email_penghuni, penghuni, nama_penghuni) = pengguna_penghuni(&db).await;
    let t_penghuni = token(&email_penghuni).await.unwrap();
    let t_pemilik = token("pemilik@kos.test").await.unwrap();
    let t_pengelola = token("pengelola@kos.test").await.unwrap();

    // Aturan & rekening aktif/nonaktif lewat endpoint pengurus.
    let judul_aktif = format!("Aturan Portal {}", acak());
    let judul_mati = format!("Aturan Nonaktif {}", acak());
    let (status, aktif) = json_req(
        &mut app,
        &t_pemilik,
        "POST",
        "/api/aturan",
        json!({ "judul": &judul_aktif, "isi": "Tamu harus lapor.", "kategori": "tamu", "urutan": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{aktif}");
    let aturan_aktif = aktif["data"]["id"].as_i64().unwrap();
    let (_, mati) = json_req(
        &mut app,
        &t_pemilik,
        "POST",
        "/api/aturan",
        json!({ "judul": &judul_mati, "isi": "Sudah tidak berlaku.", "aktif": false, "urutan": 2 }),
    )
    .await;
    let aturan_mati = mati["data"]["id"].as_i64().unwrap();

    let nama_rek_aktif = format!("Bank Portal {}", acak());
    let nama_rek_mati = format!("QRIS Mati {}", acak());
    let (status, rek_aktif) = json_req(
        &mut app,
        &t_pemilik,
        "POST",
        "/api/rekening",
        json!({ "jenis": "transfer", "nama": &nama_rek_aktif, "nomor": "123", "atas_nama": "Kos" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{rek_aktif}");
    let rekening_aktif = rek_aktif["data"]["id"].as_i64().unwrap();
    let (_, rek_mati) = json_req(
        &mut app,
        &t_pemilik,
        "POST",
        "/api/rekening",
        json!({ "jenis": "qris", "nama": &nama_rek_mati, "aktif": false }),
    )
    .await;
    let rekening_mati = rek_mati["data"]["id"].as_i64().unwrap();

    // Kontrak + dua tagihan (satu dengan pembayaran/verifikasi, satu batal).
    let Some((kontrak, kamar)) = kontrak_aktif(&db, penghuni).await else {
        eprintln!("skip: tidak ada kamar kosong");
        return;
    };
    let (tagihan_bayar, periode_bayar) = buat_tagihan(&db, kontrak, "belum_bayar", 50_000).await;
    let (tagihan_batal, periode_batal) = buat_tagihan(&db, kontrak, "dibatalkan", 0).await;
    let (pembayaran,): (i64,) = sqlx::query_as(
        "INSERT INTO pembayaran (tagihan_id, jumlah, metode, sumber, dicatat_oleh, diterima_oleh, \
                tanggal_pembayaran, created_at) \
         VALUES ($1, 200000, 'transfer', 'dicatat_pemilik', 1, 1, CURRENT_DATE, now()) RETURNING id",
    )
    .bind(tagihan_bayar)
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO verifikasi_pembayaran (pembayaran_id, diverifikasi_oleh, keputusan, catatan, created_at) \
         VALUES ($1, 1, 'terima', 'uji', now())",
    )
    .bind(pembayaran)
    .execute(&db)
    .await
    .unwrap();

    // Tagihan portal.
    let (status, json) = get(&mut app, Some(&t_penghuni), "/api/penghuni/tagihan").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["meta"]["simulasi"], false);
    assert!(json["meta"]["tanggal_acuan"].as_str().is_some());
    let data = json["data"].as_array().unwrap();

    // Urutan menurun berdasarkan periode.
    let periode: Vec<&str> = data
        .iter()
        .map(|t| t["periode"].as_str().unwrap())
        .collect();
    let mut urut = periode.clone();
    urut.sort_unstable_by(|a, b| b.cmp(a));
    assert_eq!(periode, urut);

    let cari = |id: i64| data.iter().find(|t| t["id"] == id).unwrap().clone();
    let a = cari(tagihan_bayar);
    assert_eq!(a["periode"], periode_bayar);
    assert_eq!(a["pokok"], 1_000_000);
    assert_eq!(a["total"], 1_000_000, "tanpa denda: jatuh tempo hari ini");
    assert_eq!(a["dibayar"], 200_000);
    assert_eq!(a["sisa"], 800_000);
    assert_eq!(a["lunas_pada_total"], Value::Null);
    assert_eq!(a["denda_dimaafkan"], 50_000);
    // Relasi pemaaf/pembatal tidak dimuat di portal.
    assert_eq!(a["denda_dimaafkan_oleh_nama"], Value::Null);
    assert_eq!(a["dibatalkan_oleh_nama"], Value::Null);
    // Kontrak + kamar + penghuni sendiri dimuat.
    assert_eq!(a["kontrak"]["id"], kontrak);
    assert_eq!(a["kontrak"]["kamar"]["id"], kamar);
    assert_eq!(a["kontrak"]["penghuni"]["id"], penghuni);
    assert_eq!(a["kontrak"]["penghuni"]["nama"], nama_penghuni);
    assert!(a["kontrak"]["penghuni"]["no_hp"].as_str().is_some());
    // Pembayaran dimuat, relasinya tidak.
    let p = &a["pembayaran"][0];
    assert_eq!(p["jumlah"], 200_000);
    assert_eq!(p["metode_label"], "Transfer bank");
    assert_eq!(p["diterima_oleh"], 1);
    assert_eq!(p["diterima_oleh_nama"], Value::Null);
    assert_eq!(p["sudah_dibalik"], Value::Null);
    assert_eq!(p["verifikasi_terakhir"], Value::Null);

    let b = cari(tagihan_batal);
    assert_eq!(b["periode"], periode_batal);
    assert_eq!(b["status"], "dibatalkan");
    assert_eq!(b["alasan_batal"], "uji portal");
    assert_eq!(b["dibatalkan_oleh_nama"], Value::Null);
    assert_eq!(b["denda_ringkas"]["alasan_berhenti"], "Tagihan dibatalkan.");

    // Aturan: hanya aktif, 7 field, tanpa meta.
    let (status, json) = get(&mut app, Some(&t_penghuni), "/api/penghuni/aturan").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json.get("meta").is_none());
    let baris = json["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == aturan_aktif)
        .unwrap()
        .clone();
    let obj = baris.as_object().unwrap();
    assert_eq!(obj.len(), 7, "{baris}");
    for kunci in [
        "id", "judul", "isi", "kategori", "sanksi", "aktif", "urutan",
    ] {
        assert!(obj.contains_key(kunci));
    }
    assert_eq!(baris["judul"], judul_aktif);
    assert!(
        !json["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == aturan_mati)
    );

    // Rekening: hanya aktif, 12 field, tanpa meta dan tanpa bytes gambar.
    let (status, json) = get(&mut app, Some(&t_penghuni), "/api/penghuni/rekening").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json.get("meta").is_none());
    let baris = json["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == rekening_aktif)
        .unwrap()
        .clone();
    let obj = baris.as_object().unwrap();
    assert_eq!(obj.len(), 13, "{baris}");
    for kunci in [
        "id",
        "jenis",
        "jenis_label",
        "nama",
        "nomor",
        "atas_nama",
        "catatan",
        "punya_gambar",
        "gambar_mime",
        "gambar_ukuran",
        "gambar_path",
        "aktif",
        "urutan",
    ] {
        assert!(obj.contains_key(kunci), "{kunci}: {baris}");
    }
    assert_eq!(baris["jenis_label"], "Transfer bank");
    assert_eq!(baris["punya_gambar"], false);
    assert_eq!(baris["gambar_path"], Value::Null);
    assert!(
        !json["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == rekening_mati)
    );

    // Kontrak aktif sendiri; `penghuni` null karena hanya kamar yang dimuat.
    let (status, json) = get(&mut app, Some(&t_penghuni), "/api/penghuni/kontrak").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json["data"].is_object(), "{json}");
    assert_eq!(json["data"]["penghuni_id"], penghuni);
    assert_eq!(json["data"]["status"], "aktif");
    assert_eq!(json["data"]["penghuni"], Value::Null);
    assert!(json["data"]["kamar"]["nomor"].as_str().is_some());

    // Akun yatim: tagihan kosong, kontrak null (bukan 404).
    let email = format!("yatim{}@huni.test", acak());
    sqlx::query(
        "INSERT INTO users (name, email, password, peran, email_verified_at, created_at, updated_at) \
         SELECT 'Yatim', $1, password, 'penghuni', now(), now(), now() \
         FROM users WHERE email = 'penghuni@kos.test'",
    )
    .bind(&email)
    .execute(&db)
    .await
    .unwrap();
    let t_yatim = token(&email).await.unwrap();
    let (status, json) = get(&mut app, Some(&t_yatim), "/api/penghuni/tagihan").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["data"], json!([]));
    let (status, json) = get(&mut app, Some(&t_yatim), "/api/penghuni/kontrak").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["data"], Value::Null);

    // Peran lain 403; tanpa token 401 (wording Laravel).
    for jalur in [
        "/api/penghuni/tagihan",
        "/api/penghuni/aturan",
        "/api/penghuni/rekening",
        "/api/penghuni/kontrak",
    ] {
        for t in [&t_pemilik, &t_pengelola] {
            let (status, json) = get(&mut app, Some(t), jalur).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{jalur}");
            assert_eq!(
                json["message"],
                "Peran Anda tidak berhak mengakses sumber daya ini."
            );
        }
        let (status, json) = get(&mut app, None, jalur).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{jalur}");
        assert_eq!(json["message"], "Unauthenticated.");
    }

    // Bersih-bersih: aturan/rekening lewat endpoint, kontrak ditutup.
    for (jalur, id) in [
        ("/api/aturan", aturan_aktif),
        ("/api/aturan", aturan_mati),
        ("/api/rekening", rekening_aktif),
        ("/api/rekening", rekening_mati),
    ] {
        let _ = kirim(
            &mut app,
            Some(&t_pemilik),
            Request::delete(format!("{jalur}/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    }
    let _ = sqlx::query(
        "UPDATE kontrak SET status = 'selesai', tgl_keluar = CURRENT_DATE, updated_at = now() \
         WHERE id = $1",
    )
    .bind(kontrak)
    .execute(&db)
    .await;
    let _ = sqlx::query("DELETE FROM users WHERE email = $1")
        .bind(&email)
        .execute(&db)
        .await;
    let _ = sqlx::query("DELETE FROM users WHERE email = $1")
        .bind(&email_penghuni)
        .execute(&db)
        .await;
}
