//! Gateway Midtrans + cron (PR #12). DATABASE_URL wajib; tanpa itu tes dilewati.
//! Satu fungsi uji karena env proses (kunci/servis) diubah berurutan.

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use sqlx::PgPool;
use tower::ServiceExt;

use huni_api::{AppState, router};

const KUNCI: &str = "kunci-uji";

async fn app() -> Option<Router> {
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
    app: &mut Router,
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

async fn json_req(
    app: &mut Router,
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
    let (status, _, bytes) = kirim(app, token, req).await;
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn json_get(app: &mut Router, token: Option<&str>, jalur: &str) -> (StatusCode, Value) {
    let (status, _, bytes) =
        kirim(app, token, Request::get(jalur).body(Body::empty()).unwrap()).await;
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

/// Penghuni + pengguna baru, terpisah dari seed supaya tes paralel tidak
/// saling menghapus kontrak penghuni 1 (perangkat_aturan).
async fn pengguna_penghuni(db: &PgPool) -> (String, i64) {
    let acak = acak();
    let email = format!("gateway{acak}@huni.test");
    let (penghuni,): (i64,) = sqlx::query_as(
        "INSERT INTO penghuni (nama, email, created_at, updated_at) \
         VALUES ($1, $2, now(), now()) RETURNING id",
    )
    .bind(format!("Uji Gateway {acak}"))
    .bind(&email)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO users (name, email, password, peran, penghuni_id, email_verified_at, \
                created_at, updated_at) \
         SELECT 'Uji Gateway', $1, password, 'penghuni', $2, now(), now(), now() \
         FROM users WHERE email = 'penghuni@kos.test'",
    )
    .bind(&email)
    .bind(penghuni)
    .execute(db)
    .await
    .unwrap();
    (email, penghuni)
}

/// Kontrak aktif hari ini untuk penghuni 1 + tarif yang berlaku bulan ini.
async fn kontrak_aktif(db: &PgPool, penghuni: i64) -> Option<i64> {
    let kamar: i64 = match sqlx::query_scalar(
        "SELECT k.id FROM kamar k \
         WHERE NOT EXISTS (SELECT 1 FROM kontrak c WHERE c.kamar_id = k.id AND c.status IN ('aktif','dipesan')) \
         ORDER BY k.id LIMIT 1",
    )
    .fetch_optional(db)
    .await
    .unwrap()
    {
        Some(id) => id,
        None => sqlx::query_scalar(
            "INSERT INTO kamar (nomor, status_huni, created_at, updated_at) \
             VALUES ($1, 'kosong', now(), now()) RETURNING id",
        )
        .bind(format!("GW{}", acak()))
        .fetch_one(db)
        .await
        .unwrap(),
    };
    let _: (i64,) = sqlx::query_as(
        "WITH baru AS ( \
             INSERT INTO tarif_sewa (kamar_id, nilai, berlaku_dari, created_at, updated_at) \
             VALUES ($1, 999000, date_trunc('month', CURRENT_DATE)::date, now(), now()) \
             ON CONFLICT (kamar_id, berlaku_dari) DO NOTHING RETURNING id \
         ) \
         SELECT id FROM baru UNION ALL \
         SELECT id FROM tarif_sewa \
         WHERE kamar_id = $1 AND berlaku_dari = date_trunc('month', CURRENT_DATE)::date \
         LIMIT 1",
    )
    .bind(kamar)
    .fetch_one(db)
    .await
    .unwrap();
    let kontrak: i64 = sqlx::query_scalar(
        "INSERT INTO kontrak (kamar_id, penghuni_id, tgl_masuk, tarif_awal, status, created_at, updated_at) \
         VALUES ($1, $2, CURRENT_DATE, 999000, 'aktif', now(), now()) RETURNING id",
    )
    .bind(kamar)
    .bind(penghuni)
    .fetch_one(db)
    .await
    .unwrap();
    Some(kontrak)
}

async fn buat_tagihan(db: &PgPool, kontrak: i64, pokok: i64, status: &str) -> i64 {
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO tagihan (kontrak_id, periode, pokok, jatuh_tempo, status, tarif_terpakai, \
                terbit_pada, created_at, updated_at, kebijakan_terpakai, total_final, \
                alasan_batal, dibatalkan_pada, dibatalkan_oleh) \
         VALUES ($1, DATE '2100-01-01' + (nextval('tagihan_id_seq') % 100000)::int, \
                $2, CURRENT_DATE, $3, '{}'::json, now(), now(), now(), \
                '{\"denda\":{\"tipe\":\"persen_harian\",\"persen\":\"1.00\",\"plafon_persen\":\"30.00\",\"masa_tenggang\":7}}'::jsonb, \
                CASE WHEN $3 = 'lunas' THEN $2 ELSE NULL END, \
                CASE WHEN $3 = 'dibatalkan' THEN 'uji' ELSE NULL END, \
                CASE WHEN $3 = 'dibatalkan' THEN now() ELSE NULL END, \
                CASE WHEN $3 = 'dibatalkan' THEN 1 ELSE NULL END) RETURNING id",
    )
    .bind(kontrak)
    .bind(pokok)
    .bind(status)
    .fetch_one(db)
    .await
    .unwrap();
    id
}

async fn buat_transaksi(
    db: &PgPool,
    tagihan: i64,
    order_id: &str,
    jumlah: i64,
    redirect: Option<&str>,
) -> i64 {
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO transaksi_gateway (tagihan_id, order_id, jumlah, total_beku, status, \
                redirect_url, kedaluwarsa_pada, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, 'menunggu', $5, now() + interval '1 hour', now(), now()) RETURNING id",
    )
    .bind(tagihan)
    .bind(order_id)
    .bind(jumlah)
    .bind(jumlah)
    .bind(redirect)
    .fetch_one(db)
    .await
    .unwrap();
    id
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn tanda_tangan(order_id: &str, status_code: &str, gross: &str) -> String {
    hex(Sha512::digest(format!("{order_id}{status_code}{gross}{KUNCI}").as_bytes()).as_ref())
}

fn notifikasi(order_id: &str, gross: &str, transaction_status: &str, fraud: Option<&str>) -> Value {
    let mut body = json!({
        "order_id": order_id,
        "status_code": "200",
        "gross_amount": gross,
        "transaction_status": transaction_status,
        "signature_key": tanda_tangan(order_id, "200", gross),
        "transaction_id": "trx-uji",
    });
    if let Some(f) = fraud {
        body["fraud_status"] = json!(f);
    }
    body
}

async fn webhook(app: &mut Router, bodi: Value) -> (StatusCode, Value) {
    json_req(app, None, "POST", "/api/webhook/midtrans", bodi).await
}

async fn kosongkan(state: &PgPool, kontrak: i64) {
    // `pembayaran` append-only dijaga trigger: baris uji tidak boleh dihapus,
    // dan tagihan yang punya pembayaran ikut tertinggal. Kontrak ditutup
    // (status selesai) supaya cron berikutnya tidak ikut menagihnya.
    let _ = sqlx::query(
        "DELETE FROM transaksi_gateway WHERE tagihan_id IN (SELECT id FROM tagihan WHERE kontrak_id = $1)",
    )
    .bind(kontrak)
    .execute(state)
    .await;
    let _ = sqlx::query(
        "UPDATE kontrak SET status = 'selesai', tgl_keluar = CURRENT_DATE, updated_at = now() \
         WHERE id = $1",
    )
    .bind(kontrak)
    .execute(state)
    .await;
}

#[tokio::test]
async fn alur_gateway_dan_cron() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else { return };
    let _ = sqlx::query("DELETE FROM users WHERE email LIKE 'gateway%@huni.test'")
        .execute(&db)
        .await;

    let (email, penghuni) = pengguna_penghuni(&db).await;
    let t_penghuni = token(&email).await.unwrap();
    let t_pemilik = token("pemilik@kos.test").await.unwrap();
    let t_pengelola = token("pengelola@kos.test").await.unwrap();
    let Some(kontrak) = kontrak_aktif(&db, penghuni).await else {
        eprintln!("skip: tidak ada kamar kosong");
        return;
    };

    let tagihan = buat_tagihan(&db, kontrak, 1_000_000, "belum_bayar").await;

    // Peran: hanya penghuni yang boleh memulai.
    for t in [&t_pemilik, &t_pengelola] {
        let (status, json) = json_req(
            &mut app,
            Some(t),
            "POST",
            &format!("/api/tagihan/{tagihan}/bayar-daring"),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{json}");
        assert_eq!(
            json["message"],
            "Peran Anda tidak berhak mengakses sumber daya ini."
        );
    }
    // Tagihan tidak dikenal / milik penghuni lain -> 404.
    let (status, json) = json_req(
        &mut app,
        Some(&t_penghuni),
        "POST",
        "/api/tagihan/999999999/bayar-daring",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json["message"], "Tagihan tidak ditemukan.");
    let (lain,): (i64,) = sqlx::query_as(
        "WITH kontrak_lain AS ( \
             INSERT INTO kontrak (kamar_id, penghuni_id, tgl_masuk, tgl_keluar, tarif_awal, \
                                  status, created_at, updated_at) \
             SELECT k.kamar_id, p.id, CURRENT_DATE - 20, CURRENT_DATE - 1, 1000000, \
                    'selesai', now(), now() \
             FROM kontrak k, (SELECT id FROM penghuni WHERE id <> $1 ORDER BY id LIMIT 1) p \
             WHERE k.id = $2 \
             RETURNING id \
         ) \
         INSERT INTO tagihan (kontrak_id, periode, pokok, jatuh_tempo, status, tarif_terpakai, \
                terbit_pada, created_at, updated_at) \
         SELECT id, DATE '2100-01-01' + (nextval('tagihan_id_seq') % 100000)::int, 1000, \
                CURRENT_DATE, 'belum_bayar', '{}'::json, now(), now(), now() \
         FROM kontrak_lain RETURNING id",
    )
    .bind(penghuni)
    .bind(kontrak)
    .fetch_one(&db)
    .await
    .unwrap();
    let (status, _) = json_req(
        &mut app,
        Some(&t_penghuni),
        "POST",
        &format!("/api/tagihan/{lain}/bayar-daring"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let _ = sqlx::query("DELETE FROM tagihan WHERE id = $1")
        .bind(lain)
        .execute(&db)
        .await;

    // Server key kosong -> 503 dengan penjelasan.
    unsafe {
        std::env::remove_var("MIDTRANS_SERVER_KEY");
        std::env::remove_var("CRON_SECRET");
    }
    let (status, json) = json_req(
        &mut app,
        Some(&t_penghuni),
        "POST",
        &format!("/api/tagihan/{tagihan}/bayar-daring"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{json}");
    assert_eq!(json["kode"], "gateway_belum_siap");
    assert_eq!(
        json["message"],
        "Pembayaran daring belum diaktifkan: MIDTRANS_SERVER_KEY belum diisi. Hubungi pemilik kos, atau bayar melalui transfer/QRIS seperti biasa."
    );

    // Mock Snap: cukup membalas token + redirect_url.
    let mock = Router::new().route(
        "/snap",
        post(|Json(_): Json<Value>| async {
            Json(json!({
                "token": "tok-uji",
                "redirect_url": "https://contoh.test/pay/tok-uji"
            }))
        }),
    );
    let pendengar = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let alamat = pendengar.local_addr().unwrap();
    let _server = tokio::spawn(async move {
        let _ = axum::serve(pendengar, mock).await;
    });
    unsafe {
        std::env::set_var("MIDTRANS_SERVER_KEY", KUNCI);
        std::env::set_var("MIDTRANS_SNAP_URL", format!("http://{alamat}/snap"));
        std::env::remove_var("MIDTRANS_IS_PRODUCTION");
        std::env::set_var("MIDTRANS_KEDALUWARSA_MENIT", "60");
    }

    // Settlement setelah tautan kedaluwarsa tetap tercatat meski refresh
    // sudah membuat transaksi pengganti.
    let tagihan_terlambat = buat_tagihan(&db, kontrak, 2_000, "belum_bayar").await;
    let order_lama = format!("KOS-{tagihan_terlambat}-lama");
    let transaksi_lama = buat_transaksi(
        &db,
        tagihan_terlambat,
        &order_lama,
        2_000,
        Some("https://contoh.test/pay/lama"),
    )
    .await;
    sqlx::query(
        "UPDATE transaksi_gateway SET kedaluwarsa_pada = now() - interval '1 minute' \
         WHERE id = $1",
    )
    .bind(transaksi_lama)
    .execute(&db)
    .await
    .unwrap();
    let (status, json) = json_req(
        &mut app,
        Some(&t_penghuni),
        "POST",
        &format!("/api/tagihan/{tagihan_terlambat}/bayar-daring"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let status_lama: (String,) =
        sqlx::query_as("SELECT status FROM transaksi_gateway WHERE id = $1")
            .bind(transaksi_lama)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(status_lama.0, "kedaluwarsa");
    let (status, json) = webhook(
        &mut app,
        notifikasi(&order_lama, "2000.00", "settlement", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["message"], "Pembayaran tercatat.");
    let status_lama: (String,) =
        sqlx::query_as("SELECT status FROM transaksi_gateway WHERE id = $1")
            .bind(transaksi_lama)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(status_lama.0, "dibayar");
    let pembayaran_lama: (i64,) =
        sqlx::query_as("SELECT jumlah::bigint FROM pembayaran WHERE referensi = $1")
            .bind(&order_lama)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(pembayaran_lama.0, 2_000);

    // Transaksi menunggu tanpa tautan (kegagalan parsial) dibuang, bukan dipakai.
    let sisa = buat_transaksi(
        &db,
        tagihan,
        &format!("KOS-{tagihan}-sisa"),
        1_000_000,
        None,
    )
    .await;
    let (status, json) = json_req(
        &mut app,
        Some(&t_penghuni),
        "POST",
        &format!("/api/tagihan/{tagihan}/bayar-daring"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let order_id = json["data"]["order_id"].as_str().unwrap().to_string();
    assert!(
        order_id.starts_with(&format!("KOS-{tagihan}-")),
        "{order_id}"
    );
    assert_eq!(order_id.len(), format!("KOS-{tagihan}-").len() + 14);
    assert_eq!(json["data"]["jumlah"], 1_000_000);
    assert_eq!(
        json["data"]["redirect_url"],
        "https://contoh.test/pay/tok-uji"
    );
    assert_eq!(json["data"]["baru"], true);
    assert!(
        json["data"]["kedaluwarsa_pada"]
            .as_str()
            .unwrap()
            .ends_with("+07:00"),
        "{json}"
    );
    let masih: Option<i64> = sqlx::query_scalar("SELECT id FROM transaksi_gateway WHERE id = $1")
        .bind(sisa)
        .fetch_optional(&db)
        .await
        .unwrap();
    assert!(masih.is_none(), "transaksi tanpa tautan harus dibuang");

    // Tekan dua kali: tautan yang sama dipakai ulang.
    let (status, json) = json_req(
        &mut app,
        Some(&t_penghuni),
        "POST",
        &format!("/api/tagihan/{tagihan}/bayar-daring"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["baru"], false);
    assert_eq!(json["data"]["order_id"], order_id);

    // Status tagihan yang tidak bisa dibayar.
    for (status_tagihan, pokok, pesan) in [
        (
            "lunas",
            500_000,
            "Tagihan ini sudah lunas (dibayar Rp 0). Tidak ada sisa yang bisa dibayar.",
        ),
        (
            "dibatalkan",
            500_000,
            "Tagihan ini dibatalkan. Pembayaran tidak dapat dicatat untuk tagihan yang dibatalkan.",
        ),
    ] {
        let id = buat_tagihan(&db, kontrak, pokok, status_tagihan).await;
        let (status, json) = json_req(
            &mut app,
            Some(&t_penghuni),
            "POST",
            &format!("/api/tagihan/{id}/bayar-daring"),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
        assert_eq!(json["kode"], "pembayaran_ditolak");
        assert_eq!(json["message"], pesan, "{status_tagihan}");
    }

    // Tanda tangan salah -> 401 tanpa penjelasan.
    let mut palsu = notifikasi(&order_id, "1000000.00", "settlement", None);
    palsu["signature_key"] = json!("deadbeef");
    let (status, json) = webhook(&mut app, palsu).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(json, json!({ "message": "Tidak sah." }));

    // Order tak dikenal (tanda tangan sah) -> diabaikan.
    let asing = notifikasi("KOS-999-20260101000000", "1000.00", "settlement", None);
    let (status, json) = webhook(&mut app, asing).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["message"], "order_id tidak dikenal");
    assert_eq!(json["keadaan"], "diabaikan");

    // Pending: dicatat, tagihan tidak berubah.
    let (status, json) = webhook(
        &mut app,
        notifikasi(&order_id, "1000000.00", "pending", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["message"], "status gateway: pending");

    // Nominal beda satu rupiah pun ditolak (tanpa mengubah tagihan).
    let (status, json) = webhook(
        &mut app,
        notifikasi(&order_id, "999999.00", "settlement", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json["message"],
        "nominal tidak cocok (diminta 1000000, diterima 999999)"
    );

    // Settlement -> pembayaran tercatat, tagihan lunas.
    let (status, json) = webhook(
        &mut app,
        notifikasi(&order_id, "1000000.00", "settlement", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["message"], "Pembayaran tercatat.");
    assert_eq!(json["keadaan"], "dibayar");
    let (status_tagihan, total_final): (String, Option<i64>) =
        sqlx::query_as("SELECT status, total_final::bigint FROM tagihan WHERE id = $1")
            .bind(tagihan)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(status_tagihan, "lunas");
    assert_eq!(total_final, Some(1_000_000));
    let pembayaran: (i64, String, Option<i64>, Option<i64>) = sqlx::query_as(
        "SELECT jumlah::bigint, sumber, diterima_oleh, dicatat_oleh FROM pembayaran WHERE referensi = $1",
    )
    .bind(&order_id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        pembayaran,
        (1_000_000, "gateway_webhook".to_string(), None, None)
    );

    // Notifikasi ganda: idempoten.
    let (status, json) = webhook(
        &mut app,
        notifikasi(&order_id, "1000000.00", "settlement", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["message"], "transaksi sudah dibayar sebelumnya");

    // Expire setelah dibayar tidak menurunkan status.
    let (status, json) = webhook(
        &mut app,
        notifikasi(&order_id, "1000000.00", "expire", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json["message"],
        "transaksi sudah selesai (dibayar), status gagal diabaikan"
    );

    // Status lama yang datang belakangan tidak boleh menurunkan transaksi kedaluwarsa.
    let tagihan_expire = buat_tagihan(&db, kontrak, 1_000, "belum_bayar").await;
    let order_expire = format!("KOS-{tagihan_expire}-expire");
    buat_transaksi(&db, tagihan_expire, &order_expire, 1_000, Some("https://x")).await;
    let (status, _) = webhook(
        &mut app,
        notifikasi(&order_expire, "1000.00", "expire", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = webhook(
        &mut app,
        notifikasi(&order_expire, "1000.00", "pending", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let status_gateway: (String,) =
        sqlx::query_as("SELECT status FROM transaksi_gateway WHERE order_id = $1")
            .bind(&order_expire)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(status_gateway.0, "kedaluwarsa");

    // Capture hanya lunas bila fraud diterima.
    let tagihan_capture = buat_tagihan(&db, kontrak, 1_000, "belum_bayar").await;
    let order_capture = format!("KOS-{tagihan_capture}-capture");
    buat_transaksi(
        &db,
        tagihan_capture,
        &order_capture,
        1_000,
        Some("https://x"),
    )
    .await;
    let (status, json) = webhook(
        &mut app,
        notifikasi(&order_capture, "1000.00", "capture", Some("challenge")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["message"], "status gateway: capture");
    assert_eq!(
        json["keadaan"], "diabaikan",
        "capture+challenge bukan uang masuk"
    );
    let (_status, json) = webhook(
        &mut app,
        notifikasi(&order_capture, "1000.00", "capture", Some("accept")),
    )
    .await;
    assert_eq!(json["message"], "Pembayaran tercatat.", "{json}");

    // Uang masuk untuk tagihan yang sudah dibatalkan -> perlu tindakan (K-19).
    let tagihan_batal = buat_tagihan(&db, kontrak, 2_000, "dibatalkan").await;
    let order_batal = format!("KOS-{tagihan_batal}-batal");
    buat_transaksi(&db, tagihan_batal, &order_batal, 2_000, Some("https://x")).await;
    let (status, json) = webhook(
        &mut app,
        notifikasi(&order_batal, "2000.00", "settlement", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["keadaan"], "perlu_tindakan");
    assert_eq!(
        json["message"],
        "Pembayaran tercatat berlabel perlu tindakan: tagihannya sudah dibatalkan. Uangnya dikembalikan lewat Midtrans, di luar aplikasi."
    );
    let (status_batal,): (String,) = sqlx::query_as("SELECT status FROM tagihan WHERE id = $1")
        .bind(tagihan_batal)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(status_batal, "dibatalkan", "batal tetap batal");
    let catatan: (String,) = sqlx::query_as("SELECT catatan FROM pembayaran WHERE referensi = $1")
        .bind(&order_batal)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        catatan.0,
        "Pembayaran daring (Midtrans) - perlu tindakan: tagihan sudah dibatalkan."
    );

    // Cron: rahasia kosong -> 503; salah -> 401; benar -> 200.
    let (status, json) = json_get(&mut app, None, "/api/cron/tagihan").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        json["message"],
        "Endpoint cron belum dikonfigurasi. Setel CRON_SECRET."
    );
    unsafe { std::env::set_var("CRON_SECRET", "rahasia-uji") };
    let (status, json) = json_get(&mut app, Some("salah"), "/api/cron/tagihan").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(json["message"], "Tidak berwenang.");

    // Kunci advisory dipegang proses lain -> 409.
    let mut koneksi = db.acquire().await.unwrap();
    let _: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(huni_api::gateway::KUNCI_CRON)
        .fetch_one(&mut *koneksi)
        .await
        .unwrap();
    let (status, json) = json_get(&mut app, Some("rahasia-uji"), "/api/cron/tagihan").await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(json["data"]["dijalankan"], false);
    assert_eq!(json["data"]["keluaran"], "Penerbitan lain sedang berjalan.");
    let _: bool = sqlx::query_scalar("SELECT pg_advisory_unlock($1)")
        .bind(huni_api::gateway::KUNCI_CRON)
        .fetch_one(&mut *koneksi)
        .await
        .unwrap();
    drop(koneksi);

    let (status, json) = json_get(&mut app, Some("rahasia-uji"), "/api/cron/tagihan").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["dijalankan"], true);
    let keluaran = json["data"]["keluaran"].as_str().unwrap();
    if keluaran.starts_with("Periode ") {
        assert!(keluaran.contains("\n  terbit   : "), "{keluaran}");
        assert!(keluaran.contains("\n  dilewati : "), "{keluaran}");
        assert!(keluaran.contains("\n  gagal    : "), "{keluaran}");
        let (jumlah,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM tagihan WHERE kontrak_id = $1 AND status <> 'dibatalkan' \
             AND periode >= date_trunc('month', CURRENT_DATE)::date \
             AND periode < (date_trunc('month', CURRENT_DATE) + interval '1 month')::date",
        )
        .bind(kontrak)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(jumlah, 1, "cron menerbitkan tepat sekali");
    } else {
        assert!(keluaran.contains("Belum ada kontrak aktif"), "{keluaran}");
    }

    // Pemanggilan kedua: tetap 200 dan tidak menggandakan tagihan.
    let (status, json) = json_get(&mut app, Some("rahasia-uji"), "/api/cron/tagihan").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["dijalankan"], true);

    kosongkan(&db, kontrak).await;
    let _ = sqlx::query("DELETE FROM users WHERE email = $1")
        .bind(&email)
        .execute(&db)
        .await;
}
