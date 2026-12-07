//! Tunggakan + ekspor CSV (PR #15). DATABASE_URL + baseline + seed, else
//! skipped. Tanggal unik per jalan supaya baris append-only tidak bertabrakan.

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Request, StatusCode};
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
) -> (StatusCode, HeaderMap, Bytes) {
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
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, headers, bytes)
}

async fn json_get(app: &mut axum::Router, t: &str, jalur: &str) -> (StatusCode, Value) {
    let (status, _, bytes) = kirim(
        app,
        Some(t),
        Request::get(jalur).body(Body::empty()).unwrap(),
    )
    .await;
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
    let (_, _, bytes) = kirim(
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

fn tanggal_uji() -> String {
    (chrono::NaiveDate::from_ymd_opt(2088, 1, 1).unwrap()
        + chrono::Duration::days(i64::from(acak() % 100_000)))
    .to_string()
}

async fn kontrak(db: &PgPool) -> i64 {
    let (id,): (i64,) = sqlx::query_as("SELECT id FROM kontrak ORDER BY id LIMIT 1")
        .fetch_one(db)
        .await
        .unwrap();
    id
}

/// Jatuh tempo dihitung dari hari WIB yang sama dengan yang dipakai
/// aplikasi, bukan `CURRENT_DATE` DB (UTC): antara 00:00-07:00 WIB keduanya
/// berbeda, offset hari tergeser satu, dan tagihan pindah kelompok.
async fn buat_tagihan(db: &PgPool, kontrak: i64, offset_hari: i32, status: &str) -> i64 {
    // Hari WIB yang sama dengan yang dipakai aplikasi, bukan CURRENT_DATE
    // DB (UTC): antara 00:00-07:00 WIB keduanya berbeda dan offset hari
    // tergeser satu, memindahkan tagihan ke kelompok sebelah.
    let wib = chrono::Utc::now()
        .with_timezone(&chrono::FixedOffset::east_opt(7 * 3600).unwrap())
        .date_naive()
        .to_string();
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO tagihan (kontrak_id, periode, pokok, jatuh_tempo, status, tarif_terpakai, \
                terbit_pada, created_at, updated_at, kebijakan_terpakai) \
         VALUES ($1, DATE '2100-01-01' + (nextval('tagihan_id_seq') % 100000)::int, \
                1500000, $4::date - $2::int, $3, '{}'::json, now(), now(), now(), \
                '{\"denda\":{\"tipe\":\"persen_harian\",\"persen\":\"1.00\",\"plafon_persen\":\"30.00\",\"masa_tenggang\":7}}'::jsonb) \
         RETURNING id",
    )
    .bind(kontrak)
    .bind(offset_hari)
    .bind(status)
    .bind(&wib)
    .fetch_one(db)
    .await
    .unwrap();
    id
}

#[tokio::test]
async fn tunggakan_empat_kelompok_dan_batas_umur() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };
    let t = token("pemilik@kos.test").await.unwrap();
    let k = kontrak(&db).await;

    // Hari terlambat = -offset: -1 belum, 10 / 30 / 31 / 40 / 61.
    let belum = buat_tagihan(&db, k, -1, "belum_bayar").await;
    let d10 = buat_tagihan(&db, k, 10, "belum_bayar").await;
    let d30 = buat_tagihan(&db, k, 30, "belum_bayar").await;
    let d31 = buat_tagihan(&db, k, 31, "sebagian").await;
    let d61 = buat_tagihan(&db, k, 61, "belum_bayar").await;

    let (status, json) = json_get(&mut app, &t, "/api/tunggakan").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let d = &json["data"];
    let groups = d["kelompok"].as_array().unwrap();
    assert_eq!(groups.len(), 4);
    assert_eq!(
        groups
            .iter()
            .map(|g| g["kunci"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["belum_jatuh_tempo", "0_30", "31_60", "lebih_60"]
    );
    assert_eq!(groups[0]["label"], "Belum jatuh tempo");
    assert_eq!(
        groups[3]["keterangan"],
        "Perlu keputusan: tegur atau akhiri kontrak"
    );

    let punya = |kunci: &str, id: i64| {
        groups.iter().find(|g| g["kunci"] == kunci).unwrap()["tagihan"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["id"] == id)
    };
    assert!(punya("belum_jatuh_tempo", belum));
    assert!(punya("0_30", d10));
    assert!(punya("0_30", d30));
    assert!(punya("31_60", d31));
    assert!(punya("lebih_60", d61));

    // Denda tidak berjalan untuk yang belum jatuh tempo.
    let b = groups[0]["tagihan"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == belum)
        .unwrap();
    assert_eq!(b["denda"], 0);
    assert_eq!(b["hari_terlambat"], -1);

    // Ringkasan = jumlah seluruh kelompok.
    let ringkasan = &d["ringkasan"];
    let total_jumlah: i64 = groups.iter().map(|g| g["jumlah"].as_i64().unwrap()).sum();
    assert_eq!(ringkasan["jumlah"], total_jumlah);
    assert!(ringkasan["total"].as_i64().unwrap() >= ringkasan["total_pokok"].as_i64().unwrap());
    assert_eq!(
        ringkasan["total"].as_i64().unwrap(),
        ringkasan["total_pokok"].as_i64().unwrap() + ringkasan["total_denda"].as_i64().unwrap()
    );
    assert_eq!(d["simulasi"], false);

    // Penghuni ditolak.
    let t_penghuni = token("penghuni@kos.test").await.unwrap();
    let (status, json) = json_get(&mut app, &t_penghuni, "/api/tunggakan").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        json["message"],
        "Peran Anda tidak berhak mengakses sumber daya ini."
    );
}

#[tokio::test]
async fn ekspor_csv_header_bom_dan_nama_berkas() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };
    let t = token("pemilik@kos.test").await.unwrap();
    let k = kontrak(&db).await;
    let tanggal = tanggal_uji();

    // Satu tagihan terbuka untuk ekspor tunggakan.
    let _ = buat_tagihan(&db, k, 12, "belum_bayar").await;

    // Tunggakan: header 10 kolom, BOM, nama berkas dari tanggal acuan.
    let (status, headers, bytes) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/ekspor/tunggakan")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
    assert_eq!(headers["content-type"], "text/csv; charset=UTF-8");
    assert_eq!(headers["cache-control"], "no-store, max-age=0");
    assert!(
        headers["content-disposition"]
            .to_str()
            .unwrap()
            .starts_with("attachment; filename=\"tunggakan-")
    );
    let teks = String::from_utf8(bytes[3..].to_vec()).unwrap();
    assert_eq!(
        teks.lines().next().unwrap(),
        "Kelompok;Penghuni;Kamar;Periode;Jatuh tempo;Pokok (Rp);Denda (Rp);Total (Rp);Hari terlambat;Status"
    );

    // Pembayaran: satu baris uji pada tanggal unik, 13 kolom.
    let (tagihan,): (i64,) = sqlx::query_as(
        "INSERT INTO tagihan (kontrak_id, periode, pokok, jatuh_tempo, status, tarif_terpakai, \
                terbit_pada, created_at, updated_at) \
         VALUES ($1, DATE '2100-01-01' + (nextval('tagihan_id_seq') % 100000)::int, \
                1500000, $2::date, 'sebagian', '{}'::json, now(), now(), now()) RETURNING id",
    )
    .bind(k)
    .bind(&tanggal)
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pembayaran (tagihan_id, jumlah, metode, sumber, referensi, dicatat_oleh, \
                tanggal_pembayaran, created_at) \
         VALUES ($1, 500000, 'transfer', 'dicatat_pemilik', 'REF CSV', 1, $2::date, now())",
    )
    .bind(tagihan)
    .bind(&tanggal)
    .execute(&db)
    .await
    .unwrap();

    let (status, headers, bytes) = kirim(
        &mut app,
        Some(&t),
        Request::get(format!(
            "/api/ekspor/pembayaran?dari={tanggal}&sampai={tanggal}"
        ))
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
    assert_eq!(
        headers["content-disposition"],
        format!("attachment; filename=\"pembayaran-{tanggal}-sampai-{tanggal}.csv\"")
    );
    let teks = String::from_utf8(bytes[3..].to_vec()).unwrap();
    let mut lines = teks.lines();
    assert_eq!(
        lines.next().unwrap(),
        "Tanggal;Penghuni;Kamar;Periode;Metode;Sumber;Jumlah (Rp);Diterima oleh;Dicatat oleh;Pemeriksaan;Ditarik kembali;Referensi;Catatan"
    );
    let isi = lines
        .find(|l| l.contains("REF CSV"))
        .unwrap_or_else(|| panic!("baris uji tidak ditemukan: {teks}"));
    assert!(
        isi.contains(";Transfer bank;dicatat_pemilik;500000;"),
        "{isi}"
    );
    assert!(isi.ends_with(";belum diperiksa;tidak;REF CSV;"), "{isi}");

    // Rekap: dua bagian, pemilik saja.
    let (status, headers, bytes) = kirim(
        &mut app,
        Some(&t),
        Request::get(format!("/api/ekspor/rekap?dari={tanggal}&sampai={tanggal}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers["content-disposition"],
        format!("attachment; filename=\"rekap-{tanggal}-sampai-{tanggal}.csv\"")
    );
    let teks = String::from_utf8(bytes[3..].to_vec()).unwrap();
    assert_eq!(teks.lines().next().unwrap(), "Rekap pendapatan");
    assert!(teks.contains("\nDari;"));
    assert!(teks.contains("\nPer metode;Jumlah (Rp);Transaksi\n"));
    assert!(teks.contains("\nDaftar transaksi\n"));

    // Rentang wajib untuk ekspor pembayaran.
    let (status, _, bytes) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/ekspor/pembayaran")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["message"], "dari wajib diisi.");

    // Peran: pengelola tidak boleh ekspor rekap; penghuni tidak boleh apa pun.
    let t_pengelola = token("pengelola@kos.test").await.unwrap();
    let (status, _, bytes) = kirim(
        &mut app,
        Some(&t_pengelola),
        Request::get("/api/ekspor/rekap")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        json["message"],
        "Peran Anda tidak berhak mengakses sumber daya ini."
    );
    let t_penghuni = token("penghuni@kos.test").await.unwrap();
    for jalur in [
        "/api/ekspor/rekap",
        "/api/ekspor/tunggakan",
        "/api/ekspor/pembayaran?dari=2026-01-01&sampai=2026-01-02",
    ] {
        let (status, _, _) = kirim(
            &mut app,
            Some(&t_penghuni),
            Request::get(jalur).body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{jalur}");
    }
}
