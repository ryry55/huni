//! Pembayaran: index, penerima, tunai-saya, rekap, verifikasi, pembalik
//! (PR #14). DATABASE_URL + baseline + seed, else skipped.
//!
//! `pembayaran` dan `log_audit` append-only, jadi tes memakai rentang tanggal
//! dan id unik per jalan; barisnya tidak dibersihkan.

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

async fn post_json(
    app: &mut axum::Router,
    t: &str,
    jalur: &str,
    bodi: Value,
) -> (StatusCode, Value) {
    kirim(
        app,
        Some(t),
        Request::post(jalur)
            .header("content-type", "application/json")
            .body(Body::from(bodi.to_string()))
            .unwrap(),
    )
    .await
}

fn tanggal_uji() -> String {
    // 2088 + sampai ~274 tahun. Penghitung urut mencegah dua tes paralel
    // memilih tanggal yang sama saat `acak()` jatuh di mikrodetik yang sama.
    use std::sync::atomic::{AtomicU32, Ordering};
    static URUT: AtomicU32 = AtomicU32::new(0);
    let urut = i64::from(URUT.fetch_add(1, Ordering::Relaxed));
    let hari = (i64::from(acak() % 100_000) * 2 + urut) % 100_000;
    (chrono::NaiveDate::from_ymd_opt(2088, 1, 1).unwrap() + chrono::Duration::days(hari))
        .to_string()
}

async fn kontrak(db: &PgPool) -> i64 {
    let (id,): (i64,) = sqlx::query_as("SELECT id FROM kontrak ORDER BY id LIMIT 1")
        .fetch_one(db)
        .await
        .unwrap();
    id
}

/// Tagihan uji + satu pembayaran. `pembalik_id` diisi untuk baris pembalik.
async fn tagihan_dan_bayar(
    db: &PgPool,
    kontrak: i64,
    tanggal: &str,
    jumlah: i64,
    metode: Option<&str>,
    dicatat_oleh: i64,
    diterima_oleh: Option<i64>,
) -> (i64, i64) {
    let (tagihan,): (i64,) = sqlx::query_as(
        "INSERT INTO tagihan (kontrak_id, periode, pokok, jatuh_tempo, status, tarif_terpakai, \
                terbit_pada, created_at, updated_at, kebijakan_terpakai) \
         VALUES ($1, DATE '2100-01-01' + (nextval('tagihan_id_seq') % 100000)::int, \
                1500000, $2::date, 'sebagian', '{}'::json, now(), now(), now(), \
                '{\"denda\":{\"tipe\":\"persen_harian\",\"persen\":\"1.00\",\"plafon_persen\":\"30.00\",\"masa_tenggang\":7}}'::jsonb) \
         RETURNING id",
    )
    .bind(kontrak)
    .bind(tanggal)
    .fetch_one(db)
    .await
    .unwrap();
    let (bayar,): (i64,) = sqlx::query_as(
        "INSERT INTO pembayaran (tagihan_id, jumlah, metode, sumber, referensi, dicatat_oleh, \
                diterima_oleh, tanggal_pembayaran, created_at) \
         VALUES ($1, $2, $3, 'dicatat_pemilik', 'REF-UJI', $4, $5, $6::date, now()) RETURNING id",
    )
    .bind(tagihan)
    .bind(jumlah)
    .bind(metode)
    .bind(dicatat_oleh)
    .bind(diterima_oleh)
    .bind(tanggal)
    .fetch_one(db)
    .await
    .unwrap();
    (tagihan, bayar)
}

#[tokio::test]
async fn index_pembayaran_filter_halaman_dan_penerima() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };
    let t = token("pemilik@kos.test").await.unwrap();
    let tanggal = tanggal_uji();
    let k = kontrak(&db).await;

    let (_, b1) = tagihan_dan_bayar(&db, k, &tanggal, 500_000, Some("tunai"), 1, Some(2)).await;
    let (_, b2) = tagihan_dan_bayar(&db, k, &tanggal, 300_000, None, 1, None).await;

    let (status, json) = get(
        &mut app,
        &t,
        &format!("/api/pembayaran?dari={tanggal}&sampai={tanggal}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let data = json["data"].as_array().unwrap();
    assert_eq!(data.len(), 2, "{json}");
    // Urut tanggal DESC, id DESC.
    assert_eq!(data[0]["id"], b2);
    assert_eq!(data[1]["id"], b1);
    let b1_json = data.iter().find(|p| p["id"] == b1).unwrap();
    assert_eq!(b1_json["metode"], "tunai");
    assert_eq!(b1_json["metode_label"], "Tunai");
    assert_eq!(b1_json["sumber"], "dicatat_pemilik");
    assert_eq!(b1_json["sumber_label"], "Dicatat manual");
    assert_eq!(b1_json["diterima_oleh_nama"], "Budi Santoso");
    assert_eq!(b1_json["dicatat_oleh_nama"], "Yukie Wirapratama Agusti");
    assert_eq!(b1_json["sudah_dibalik"], false);
    assert_eq!(b1_json["adalah_pembalik"], false);
    assert_eq!(b1_json["jumlah"], 500_000);
    assert_eq!(b1_json["verifikasi_terakhir"], Value::Null);
    let b2_json = data.iter().find(|p| p["id"] == b2).unwrap();
    assert_eq!(b2_json["metode"], Value::Null);
    assert_eq!(b2_json["metode_label"], "Tidak tercatat");
    assert_eq!(
        json["meta"]["metode"],
        json!({ "tunai": "Tunai", "transfer": "Transfer bank", "qris": "QRIS", "gateway": "Payment gateway" })
    );
    assert_eq!(json["meta"]["dari"], tanggal);
    assert_eq!(json["meta"]["sampai"], tanggal);

    // per_page memotong dan mengumumkan total.
    let (status, json) = get(
        &mut app,
        &t,
        &format!("/api/pembayaran?dari={tanggal}&sampai={tanggal}&per_page=1"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"].as_array().unwrap().len(), 1);
    assert_eq!(json["meta"]["per_page"], 1);
    assert_eq!(json["meta"]["halaman"], 1);
    assert_eq!(json["meta"]["total"], 2);

    // Validasi rentang.
    for (jalur, bidang, pesan) in [
        (
            "/api/pembayaran?sampai=2026-01-01".to_string(),
            "dari",
            "dari wajib diisi.",
        ),
        (
            "/api/pembayaran?dari=2026-13-01&sampai=2026-12-01".to_string(),
            "dari",
            "dari harus berformat Y-m-d.",
        ),
        (
            "/api/pembayaran?dari=2026-12-02&sampai=2026-12-01".to_string(),
            "sampai",
            "sampai harus tanggal setelah atau sama dengan 2026-12-02.",
        ),
        (
            "/api/pembayaran?dari=2026-01-01&sampai=2026-01-02&per_page=0".to_string(),
            "per_page",
            "per_page harus setidaknya 1.",
        ),
    ] {
        let (status, json) = get(&mut app, &t, &jalur).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{jalur} → {json}");
        assert_eq!(json["errors"][bidang][0], pesan, "{jalur}");
    }

    // Penerima: pemilik + pengelola, urut nama.
    let (status, json) = get(&mut app, &t, "/api/pembayaran/penerima").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let daftar = json["data"].as_array().unwrap();
    assert!(
        daftar
            .iter()
            .all(|u| u["peran"] == "pemilik" || u["peran"] == "pengelola")
    );
    assert!(
        daftar
            .windows(2)
            .all(|w| w[0]["nama"].as_str() <= w[1]["nama"].as_str())
    );
    assert!(daftar.iter().any(|u| u["nama"] == "Sari Pengelola"));

    // Penghuni tidak boleh membaca daftar pembayaran.
    let t_penghuni = token("penghuni@kos.test").await.unwrap();
    let (status, json) = get(
        &mut app,
        &t_penghuni,
        "/api/pembayaran?dari=2026-01-01&sampai=2026-01-02",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        json["message"],
        "Peran Anda tidak berhak mengakses sumber daya ini."
    );
}

#[tokio::test]
async fn verifikasi_ulang_menang_terakhir_dan_catatan_sendiri() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };
    let t = token("pemilik@kos.test").await.unwrap();
    let tanggal = tanggal_uji();
    let k = kontrak(&db).await;
    let (tagihan, bayar) =
        tagihan_dan_bayar(&db, k, &tanggal, 500_000, Some("transfer"), 3, None).await;
    let _ = tagihan;

    // Pemilik menerima; catatan kosong menjadi null.
    let (status, json) = post_json(
        &mut app,
        &t,
        &format!("/api/pembayaran/{bayar}/verifikasi"),
        json!({ "keputusan": "terima", "catatan": "   " }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    assert_eq!(json["data"]["verifikasi"]["keputusan"], "terima");
    assert_eq!(json["data"]["verifikasi"]["catatan"], Value::Null);
    assert!(
        json["data"]["verifikasi"]["diverifikasi_pada"]
            .as_str()
            .unwrap()
            .ends_with("+07:00")
    );
    assert_eq!(
        json["data"]["pembayaran"]["verifikasi_terakhir"]["keputusan"],
        "terima"
    );
    assert!(json["data"]["pembayaran"].get("sudah_dibalik").is_none());

    // Tolak tanpa alasan (spasi) → 422 VerifikasiDitolak.
    let pesan = "Penolakan pembayaran harus menyebutkan alasannya, supaya yang mencatatnya tahu apa yang perlu diperbaiki dan tidak mencatat ulang baris yang sama.";
    let (status, json) = post_json(
        &mut app,
        &t,
        &format!("/api/pembayaran/{bayar}/verifikasi"),
        json!({ "keputusan": "tolak", "catatan": "   " }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(json["message"], pesan);
    assert_eq!(json["errors"]["catatan"][0], pesan);

    // Pemeriksaan ulang menukar keputusan terakhir.
    let (status, json) = post_json(
        &mut app,
        &t,
        &format!("/api/pembayaran/{bayar}/verifikasi"),
        json!({ "keputusan": "tolak", "catatan": "Nominal tidak cocok mutasi." }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let (_, json) = get(
        &mut app,
        &t,
        &format!("/api/pembayaran?dari={tanggal}&sampai={tanggal}"),
    )
    .await;
    let baris = json["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == bayar)
        .unwrap();
    assert_eq!(baris["verifikasi_terakhir"]["keputusan"], "tolak");
    assert_eq!(
        baris["verifikasi_terakhir"]["catatan"],
        "Nominal tidak cocok mutasi."
    );

    // Audit: nilai_lama berisi keputusan sebelumnya, bukan hanya null.
    let (lama, baru): (Value, Value) = sqlx::query_as(
        "SELECT nilai_lama, nilai_baru FROM log_audit \
         WHERE aksi = 'pembayaran.verifikasi' AND entitas_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(bayar)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(lama["verifikasi"], "terima");
    assert_eq!(baru["verifikasi"], "tolak");
    assert_eq!(baru["jumlah"], 500_000);
    assert_eq!(baru["metode"], "transfer");

    // Pengelola memeriksa catatannya sendiri → 403 berkode.
    sqlx::query(
        "INSERT INTO pengelola_kewenangan (user_id, wewenang) VALUES (3, 'verifikasi_pembayaran') \
         ON CONFLICT DO NOTHING",
    )
    .execute(&db)
    .await
    .unwrap();
    let t_pengelola = token("pengelola@kos.test").await.unwrap();
    let (status, json) = post_json(
        &mut app,
        &t_pengelola,
        &format!("/api/pembayaran/{bayar}/verifikasi"),
        json!({ "keputusan": "terima" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{json}");
    assert_eq!(json["kode"], "verifikasi_catatan_sendiri");
    let jumlah: i64 =
        sqlx::query_scalar("SELECT count(*) FROM verifikasi_pembayaran WHERE pembayaran_id = $1")
            .bind(bayar)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(jumlah, 2, "percobaan yang ditolak tidak menulis baris");
}

#[tokio::test]
async fn pembalik_status_audit_dan_rekap() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };
    let t = token("pemilik@kos.test").await.unwrap();
    let tanggal = tanggal_uji();
    let k = kontrak(&db).await;
    let (tagihan, bayar) =
        tagihan_dan_bayar(&db, k, &tanggal, 500_000, Some("tunai"), 1, Some(1)).await;

    let (status, json) = post_json(
        &mut app,
        &t,
        &format!("/api/pembayaran/{bayar}/pembalik"),
        json!({ "alasan": "Salah catat, uang tidak diterima." }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let pembalik = &json["data"]["pembalik"];
    assert_eq!(pembalik["jumlah"], -500_000);
    assert_eq!(pembalik["adalah_pembalik"], true);
    assert_eq!(pembalik["pembalik_id"], bayar);
    assert_eq!(pembalik["metode"], "tunai");
    assert_eq!(pembalik["diterima_oleh"], 1);
    assert_eq!(pembalik["catatan"], "Salah catat, uang tidak diterima.");
    assert!(
        pembalik.get("sudah_dibalik").is_none(),
        "relasi tidak dimuat"
    );
    assert_eq!(json["data"]["pembayaran"]["sudah_dibalik"], true);
    assert_eq!(json["data"]["status_tagihan"], "belum_bayar");
    let id_pembalik = pembalik["id"].as_i64().unwrap();

    let (status_sekarang, total_final): (String, Option<String>) =
        sqlx::query_as("SELECT status, total_final::text FROM tagihan WHERE id = $1")
            .bind(tagihan)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(status_sekarang, "belum_bayar");
    assert_eq!(total_final, None, "total beku dilepas");

    // Tanggal pembalik = hari ini WIB, bukan tanggal asal (2088).
    let (tgl,): (String,) =
        sqlx::query_as("SELECT tanggal_pembayaran::text FROM pembayaran WHERE id = $1")
            .bind(id_pembalik)
            .fetch_one(&db)
            .await
            .unwrap();
    let hari = chrono::Utc::now()
        .with_timezone(&chrono::FixedOffset::east_opt(7 * 3600).unwrap())
        .date_naive()
        .to_string();
    assert_eq!(tgl, hari);

    // Audit memakai id baris pembalik.
    let (lama, baru): (Value, Value) = sqlx::query_as(
        "SELECT nilai_lama, nilai_baru FROM log_audit \
         WHERE aksi = 'pembayaran.balik' AND entitas_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(id_pembalik)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(lama["pembayaran_id"], bayar);
    assert_eq!(lama["jumlah"], 500_000);
    assert_eq!(lama["status_tagihan"], "sebagian");
    assert_eq!(baru["status_tagihan"], "belum_bayar");
    assert_eq!(baru["dibayar"], 0);
    assert_eq!(baru["pembalik_id"], bayar);
    assert_eq!(baru["jumlah"], -500_000);

    // Pembalik kedua dan pembalik-dari-pembalik ditolak dengan pesan verbatim.
    let (status, json) = post_json(
        &mut app,
        &t,
        &format!("/api/pembayaran/{bayar}/pembalik"),
        json!({ "alasan": "Lagi." }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(
        json["message"],
        "Pembayaran Rp 500.000 sudah dibalik sebelumnya. Satu pembayaran hanya bisa dibalik sekali."
    );
    let (status, json) = post_json(
        &mut app,
        &t,
        &format!("/api/pembayaran/{id_pembalik}/pembalik"),
        json!({ "alasan": "Lagi." }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(
        json["message"],
        "Baris ini adalah pembalik, bukan pembayaran. Pembalik tidak bisa dibalik lagi; catat pembayaran baru bila uangnya memang diterima."
    );

    // 404 dan alasan kosong.
    let (status, json) = post_json(
        &mut app,
        &t,
        "/api/pembayaran/99999999/pembalik",
        json!({ "alasan": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json["message"], "Pembayaran tidak ditemukan.");
    let (status, json) = post_json(
        &mut app,
        &t,
        &format!("/api/pembayaran/{bayar}/pembalik"),
        json!({ "alasan": "   " }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["errors"]["alasan"][0], "alasan wajib diisi.");

    // Rekap pada tanggal tersendiri: dua pemasukan dan satu pembalik terkontrol.
    // Pembalik dari endpoint di atas bertanggal HARI INI (bukan tanggal asal),
    // jadi ia tidak masuk rentang uji ini.
    let tanggal_rekap = tanggal_uji();
    let (_, bayar_tunai) =
        tagihan_dan_bayar(&db, k, &tanggal_rekap, 500_000, Some("tunai"), 1, Some(1)).await;
    let (_, bayar_transfer) =
        tagihan_dan_bayar(&db, k, &tanggal_rekap, 300_000, Some("transfer"), 1, None).await;
    let _ = bayar_tunai;
    sqlx::query(
        "INSERT INTO pembayaran (tagihan_id, jumlah, metode, sumber, referensi, dicatat_oleh, \
                diterima_oleh, tanggal_pembayaran, catatan, pembalik_id, created_at) \
         SELECT tagihan_id, -100000, 'transfer', 'dicatat_pemilik', referensi, dicatat_oleh, \
                diterima_oleh, $2::date, 'Koreksi uji', id, now() \
         FROM pembayaran WHERE id = $1",
    )
    .bind(bayar_transfer)
    .bind(&tanggal_rekap)
    .execute(&db)
    .await
    .unwrap();

    let (status, json) = get(
        &mut app,
        &t,
        &format!("/api/rekap?dari={tanggal_rekap}&sampai={tanggal_rekap}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let d = &json["data"];
    assert_eq!(d["total"], 700_000);
    assert_eq!(d["jumlah_transaksi"], 2);
    assert_eq!(d["pembalik"], json!({ "jumlah": -100_000, "transaksi": 1 }));
    assert_eq!(d["per_metode"].as_array().unwrap().len(), 4);
    let metode = |k: &str| {
        d["per_metode"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["metode"] == k)
            .unwrap()
            .clone()
    };
    assert_eq!(metode("tunai")["jumlah"], 500_000);
    assert_eq!(metode("tunai")["transaksi"], 1);
    assert_eq!(metode("transfer")["jumlah"], 200_000);
    assert_eq!(metode("transfer")["transaksi"], 1);
    assert_eq!(metode("qris")["jumlah"], 0);
    assert_eq!(metode("gateway")["transaksi"], 0);
    assert_eq!(d["per_sumber"].as_array().unwrap().len(), 2);
    assert_eq!(d["tanpa_metode"], json!({ "jumlah": 0, "transaksi": 0 }));
    assert!(d["piutang"]["tagihan_terbuka"].as_i64().unwrap() >= 1);
    assert!(d["piutang"]["denda_belum_dibayar"].as_i64().unwrap() >= 0);
    assert_eq!(d["hunian"]["hari"], 1);
    assert!(d["hunian"]["occupancy_rate"].is_number() || d["hunian"]["occupancy_rate"].is_null());
    assert_eq!(d["simulasi"], false);

    // Rekap hanya pemilik (REV-SEC-06).
    let t_pengelola = token("pengelola@kos.test").await.unwrap();
    let (status, json) = get(
        &mut app,
        &t_pengelola,
        &format!("/api/rekap?dari={tanggal_rekap}&sampai={tanggal_rekap}"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{json}");
    assert_eq!(
        json["message"],
        "Peran Anda tidak berhak mengakses sumber daya ini."
    );
}

#[tokio::test]
async fn tunai_saya_milik_sendiri() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };
    let tanggal = tanggal_uji();
    let k = kontrak(&db).await;
    // Uang tunai milik pengelola (user 3), plus satu bukan miliknya.
    tagihan_dan_bayar(&db, k, &tanggal, 400_000, Some("tunai"), 1, Some(3)).await;
    tagihan_dan_bayar(&db, k, &tanggal, 100_000, Some("tunai"), 1, Some(1)).await;

    sqlx::query(
        "INSERT INTO pengelola_kewenangan (user_id, wewenang) VALUES (3, 'verifikasi_pembayaran') \
         ON CONFLICT DO NOTHING",
    )
    .execute(&db)
    .await
    .unwrap();
    let t = token("pengelola@kos.test").await.unwrap();
    let (status, json) = get(
        &mut app,
        &t,
        &format!("/api/pembayaran/tunai-saya?dari={tanggal}&sampai={tanggal}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["jumlah"], 400_000);
    assert_eq!(json["data"]["transaksi"], 1);
    assert_eq!(
        json["data"]["pembalik"],
        json!({ "jumlah": 0, "transaksi": 0 })
    );
    assert_eq!(json["meta"]["penerima_id"], 3);
    assert_eq!(json["meta"]["penerima_nama"], "Sari Pengelola");
    assert_eq!(json["meta"]["simulasi"], false);
}

/// Regresi #1: saat `batal` menunggu lock, pembayaran lain komit. SUM harus
/// dibaca ulang setelah lock, bukan snapshot sebelum menunggu.
#[tokio::test]
async fn batal_menolak_setelah_pembayaran_komit_di_balik_lock() {
    let Some(app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };
    let t = token("pemilik@kos.test").await.unwrap();
    let k = kontrak(&db).await;
    let tanggal = tanggal_uji();
    let (tagihan,): (i64,) = sqlx::query_as(
        "INSERT INTO tagihan (kontrak_id, periode, pokok, jatuh_tempo, status, tarif_terpakai, \
                terbit_pada, created_at, updated_at, kebijakan_terpakai) \
         VALUES ($1, $2::date, 1500000, $2::date, 'belum_bayar', '{}'::json, now(), now(), now(), '{}'::jsonb) \
         RETURNING id",
    )
    .bind(k)
    .bind(&tanggal)
    .fetch_one(&db)
    .await
    .unwrap();

    // Kunci tagihan lebih dulu, lalu biarkan handler batal menunggu di lock.
    let mut kunci = db.begin().await.unwrap();
    let _: (i64,) = sqlx::query_as("SELECT id FROM tagihan WHERE id = $1 FOR UPDATE")
        .bind(tagihan)
        .fetch_one(&mut *kunci)
        .await
        .unwrap();

    let app_batal = app.clone();
    let token_batal = t.clone();
    let tugas = tokio::spawn(async move {
        let req = Request::post(format!("/api/tagihan/{tagihan}/batal"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token_batal}"))
            .body(Body::from(
                json!({ "alasan": "Uji balapan pembayaran" }).to_string(),
            ))
            .unwrap();
        let res = app_batal.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let json: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, json)
    });

    // Handler sudah memulai SELECT ... FOR UPDATE dan menunggu; snapshot-nya
    // diambil sekarang, sebelum pembayaran ini komit.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    sqlx::query(
        "INSERT INTO pembayaran (tagihan_id, jumlah, metode, sumber, referensi, dicatat_oleh, \
                diterima_oleh, tanggal_pembayaran, created_at) \
         VALUES ($1, 500000, 'tunai', 'dicatat_pemilik', 'UJI-BATAL', 1, 1, $2::date, now())",
    )
    .bind(tagihan)
    .bind(&tanggal)
    .execute(&mut *kunci)
    .await
    .unwrap();
    kunci.commit().await.unwrap();

    let (status, json) = tugas.await.unwrap();
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap_or_default()
            .contains("sudah menerima pembayaran"),
        "{json}"
    );
    let status_db: String = sqlx::query_scalar("SELECT status FROM tagihan WHERE id = $1")
        .bind(tagihan)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_ne!(status_db, "dibatalkan");
}

/// Regresi #9: hari-kamar unik, kontrak `dipesan` tidak dihitung.
#[tokio::test]
async fn rekap_hunian_menghitung_hari_kamar_unik() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };
    let t = token("pemilik@kos.test").await.unwrap();
    let hari = tanggal_uji();
    let d = chrono::NaiveDate::parse_from_str(&hari, "%Y-%m-%d").unwrap();
    let sebelum = (d - chrono::Duration::days(2)).to_string();
    let sesudah = (d + chrono::Duration::days(2)).to_string();
    let penghuni: i64 = sqlx::query_scalar("SELECT id FROM penghuni ORDER BY id LIMIT 1")
        .fetch_one(&db)
        .await
        .unwrap();

    let (k1,): (i64,) = sqlx::query_as(
        "INSERT INTO kamar (nomor, status_huni, created_at, updated_at) \
         VALUES ($1, 'terisi', now(), now()) RETURNING id",
    )
    .bind(format!("RH{}", acak()))
    .fetch_one(&db)
    .await
    .unwrap();
    let (k2,): (i64,) = sqlx::query_as(
        "INSERT INTO kamar (nomor, status_huni, created_at, updated_at) \
         VALUES ($1, 'dipesan', now(), now()) RETURNING id",
    )
    .bind(format!("RI{}", acak()))
    .fetch_one(&db)
    .await
    .unwrap();

    // Dua kontrak tumpang-tindih di kamar yang sama + satu kamar dipesan.
    for (kamar, masuk, keluar, status) in [
        (k1, sebelum.as_str(), hari.as_str(), "selesai"),
        (k1, hari.as_str(), sesudah.as_str(), "aktif"),
        (k2, hari.as_str(), hari.as_str(), "dipesan"),
    ] {
        sqlx::query(
            "INSERT INTO kontrak (kamar_id, penghuni_id, tgl_masuk, tgl_keluar, tarif_awal, \
                    status, created_at, updated_at) \
             VALUES ($1, $2, $3::date, $4::date, 1500000, $5, now(), now())",
        )
        .bind(kamar)
        .bind(penghuni)
        .bind(masuk)
        .bind(keluar)
        .bind(status)
        .execute(&db)
        .await
        .unwrap();
    }

    let (status, json) = get(
        &mut app,
        &t,
        &format!("/api/rekap?dari={hari}&sampai={hari}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["hunian"]["hari_terisi"], 1, "{json}");
    assert!(
        json["data"]["hunian"]["occupancy_rate"]
            .as_f64()
            .unwrap_or(0.0)
            <= 100.0,
        "{json}"
    );
}
