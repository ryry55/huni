//! Rekening + gambar QRIS integration tests (PR #9). Needs DATABASE_URL with
//! baseline and seed, else skipped. Audit tables are append-only, so names are
//! randomized for every run.

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

use huni_api::{AppState, router};

async fn app() -> Option<axum::Router> {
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
    let (status, _, bytes) = kirim_mentah(app, token, req).await;
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

async fn kirim_mentah(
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

async fn tambah_json(app: &mut axum::Router, t: &str, bodi: Value) -> (StatusCode, Value) {
    kirim(
        app,
        Some(t),
        Request::post("/api/rekening")
            .header("content-type", "application/json")
            .body(Body::from(bodi.to_string()))
            .unwrap(),
    )
    .await
}

fn multipart(batas: &str, medan: &[(&str, &str)], berkas: Option<(&str, &str, &[u8])>) -> Body {
    let mut isi = Vec::new();
    for (nama, nilai) in medan {
        isi.extend_from_slice(
            format!(
                "--{batas}\r\nContent-Disposition: form-data; name=\"{nama}\"\r\n\r\n{nilai}\r\n"
            )
            .as_bytes(),
        );
    }
    if let Some((nama, nama_berkas, byte)) = berkas {
        isi.extend_from_slice(
            format!(
                "--{batas}\r\nContent-Disposition: form-data; name=\"{nama}\"; \
                 filename=\"{nama_berkas}\"\r\nContent-Type: image/png\r\n\r\n"
            )
            .as_bytes(),
        );
        isi.extend_from_slice(byte);
        isi.extend_from_slice(b"\r\n");
    }
    isi.extend_from_slice(format!("--{batas}--\r\n").as_bytes());
    Body::from(isi)
}

fn png() -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==",
        )
        .unwrap()
}

async fn ambil_gambar(app: &mut axum::Router, t: &str, id: i64) -> (StatusCode, HeaderMap, Bytes) {
    kirim_mentah(
        app,
        Some(t),
        Request::get(format!("/api/rekening/{id}/gambar"))
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

#[tokio::test]
async fn rekening_index_meta_validasi_dan_audit() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else {
        eprintln!("skip");
        return;
    };
    let t = token("pemilik@kos.test").await.unwrap();
    let nama = format!("BCA Uji {}", acak());

    let (status, json) = tambah_json(
        &mut app,
        &t,
        json!({
            "jenis": "transfer", "nama": nama, "nomor": "1234567890",
            "atas_nama": "Pemilik Kos", "catatan": "Konfirmasi lewat WhatsApp."
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    assert_eq!(json["data"]["jenis"], "transfer");
    assert_eq!(json["data"]["jenis_label"], "Transfer bank");
    assert_eq!(json["data"]["nama"], nama);
    assert_eq!(json["data"]["nomor"], "1234567890");
    assert_eq!(json["data"]["atas_nama"], "Pemilik Kos");
    assert_eq!(json["data"]["catatan"], "Konfirmasi lewat WhatsApp.");
    assert_eq!(json["data"]["punya_gambar"], false);
    assert_eq!(json["data"]["gambar_mime"], Value::Null);
    assert_eq!(json["data"]["gambar_ukuran"], Value::Null);
    assert_eq!(json["data"]["gambar_path"], Value::Null);
    assert_eq!(json["data"]["aktif"], true);
    assert_eq!(json["data"]["urutan"], 0);
    let id = json["data"]["id"].as_i64().unwrap();

    // Audit tambah: salinan lengkap tanpa bytes; hanya field salinan.
    let (lama, baru): (Option<Value>, Value) = sqlx::query_as(
        "SELECT nilai_lama, nilai_baru FROM log_audit \
         WHERE aksi = 'rekening.tambah' AND entitas = 'rekening' AND entitas_id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(lama.is_none());
    assert_eq!(baru["id"], id);
    assert_eq!(baru["nama"], nama);
    assert_eq!(baru["punya_gambar"], false);
    assert_eq!(baru.get("gambar"), None);
    assert_eq!(baru.get("jenis_label"), None);

    // Validasi — pesan verbatim.
    let (status, json) = tambah_json(&mut app, &t, json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(
        json["message"],
        "Sebutkan nama bank atau penyedia QRIS-nya."
    );
    assert_eq!(
        json["errors"]["nama"][0],
        "Sebutkan nama bank atau penyedia QRIS-nya."
    );

    let (status, json) =
        tambah_json(&mut app, &t, json!({ "jenis": "ewallet", "nama": "X" })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(json["message"], "Jenis rekening harus transfer atau qris.");
    assert_eq!(
        json["errors"]["jenis"][0],
        "Jenis rekening harus transfer atau qris."
    );

    let panjang = "x".repeat(61);
    let (status, json) =
        tambah_json(&mut app, &t, json!({ "nama": panjang, "nomor": panjang })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(
        json["message"],
        "Nama bank atau penyedia maksimal 60 karakter."
    );

    let (status, json) = tambah_json(
        &mut app,
        &t,
        json!({ "nama": "BCA", "nomor": "x".repeat(61) }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(json["message"], "Nomor rekening maksimal 60 karakter.");

    let (status, json) = tambah_json(
        &mut app,
        &t,
        json!({ "nama": "BCA", "atas_nama": "x".repeat(81) }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(
        json["message"],
        "Nama pemilik rekening maksimal 80 karakter."
    );

    let (status, json) = tambah_json(
        &mut app,
        &t,
        json!({ "nama": "BCA", "catatan": "x".repeat(201) }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(json["message"], "Catatan maksimal 200 karakter.");

    // Nonaktif + filter `?aktif=`.
    let (_, nonaktif) = tambah_json(
        &mut app,
        &t,
        json!({ "jenis": "qris", "nama": format!("QRIS Nonaktif {}", acak()), "aktif": false }),
    )
    .await;
    let id_nonaktif = nonaktif["data"]["id"].as_i64().unwrap();

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/rekening?aktif=0")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let baris = json["data"].as_array().unwrap();
    assert!(baris.iter().any(|r| r["id"] == id_nonaktif));
    assert!(!baris.iter().any(|r| r["id"] == id));
    assert!(baris.iter().all(|r| r["aktif"] == false));

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/rekening?aktif=1")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let baris = json["data"].as_array().unwrap();
    assert!(baris.iter().any(|r| r["id"] == id));
    assert!(baris.iter().all(|r| r["aktif"] == true));

    assert_eq!(json["meta"]["jenis"], json!(["transfer", "qris"]));
    assert_eq!(
        json["meta"]["label_jenis"],
        json!({ "transfer": "Transfer bank", "qris": "QRIS" })
    );
    assert_eq!(json["meta"]["batas_gambar"], 2_097_152);
    assert_eq!(
        json["meta"]["mime_gambar"],
        json!(["image/png", "image/jpeg", "image/webp"])
    );
}

#[tokio::test]
async fn rekening_gambar_upload_header_dan_hak_akses() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else {
        eprintln!("skip");
        return;
    };
    let t = token("pemilik@kos.test").await.unwrap();
    let isi = png();
    let nama = format!("QRIS Uji {}", acak());

    // Upload lewat multipart saat tambah.
    let batas = "----batasrekening";
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/rekening")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={batas}"),
            )
            .body(multipart(
                batas,
                &[("jenis", "qris"), ("nama", &nama)],
                Some(("gambar", "qris-uji.png", &isi)),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    assert_eq!(json["data"]["jenis_label"], "QRIS");
    assert_eq!(json["data"]["punya_gambar"], true);
    assert_eq!(json["data"]["gambar_mime"], "image/png");
    assert_eq!(json["data"]["gambar_ukuran"], isi.len() as i64);
    let id = json["data"]["id"].as_i64().unwrap();
    assert_eq!(
        json["data"]["gambar_path"],
        format!("/rekening/{id}/gambar")
    );

    // Bytes utuh + enam header keamanan.
    let (status, hm, bytes) = ambil_gambar(&mut app, &t, id).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hm["content-type"], "image/png");
    assert_eq!(hm["content-length"], isi.len().to_string());
    assert_eq!(hm["cache-control"], "private, max-age=300, no-transform");
    assert_eq!(hm["x-content-type-options"], "nosniff");
    assert_eq!(
        hm["content-security-policy"],
        "default-src 'none'; img-src 'self' data:; sandbox"
    );
    assert_eq!(
        hm["content-disposition"],
        format!("inline; filename=\"qris-{id}.png\"")
    );
    assert_eq!(&bytes[..], &isi[..]);

    // Gambar pada rekening transfer ditolak dan baris tidak tersimpan.
    let nama_tolak = format!("BCA Tolak {}", acak());
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/rekening")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={batas}"),
            )
            .body(multipart(
                batas,
                &[("jenis", "transfer"), ("nama", &nama_tolak)],
                Some(("gambar", "qris.png", &isi)),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(
        json["message"],
        "Gambar hanya berlaku untuk jenis QRIS. Rekening transfer ditampilkan \
         sebagai nomor rekening, bukan gambar."
    );
    assert_eq!(json["errors"]["gambar"][0], json["message"]);
    let tersimpan: i64 = sqlx::query_scalar("SELECT count(*) FROM rekening WHERE nama = $1")
        .bind(&nama_tolak)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(tersimpan, 0);

    // Isi yang bukan gambar (walau bernama .png) → pesan verbatim.
    let nama_palsu = format!("QRIS Palsu {}", acak());
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/rekening")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={batas}"),
            )
            .body(multipart(
                batas,
                &[("jenis", "qris"), ("nama", &nama_palsu)],
                Some(("gambar", "palsu.png", b"%PDF-1.4 bukan gambar")),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(
        json["message"],
        "Berkas ini bukan gambar yang bisa dibaca. Pilih berkas PNG, JPG, atau WEBP \
         - nama berkas yang berakhiran .png tidak menjamin isinya gambar."
    );
    assert_eq!(json["errors"]["gambar"][0], json["message"]);

    // SPA mengirim PUT berberkas lewat POST + `_method=PUT`.
    let nama_baru = format!("QRIS Diubah {}", acak());
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post(format!("/api/rekening/{id}"))
            .header(
                "content-type",
                format!("multipart/form-data; boundary={batas}"),
            )
            .body(multipart(
                batas,
                &[
                    ("_method", "PUT"),
                    ("nama", &nama_baru),
                    ("hapus_gambar", "1"),
                ],
                None,
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["nama"], nama_baru);
    assert_eq!(json["data"]["punya_gambar"], false);
    assert_eq!(json["data"]["gambar_mime"], Value::Null);
    assert_eq!(json["data"]["gambar_ukuran"], Value::Null);
    assert_eq!(json["data"]["gambar_path"], Value::Null);

    let (_, still): (Option<Vec<u8>>, Option<String>) =
        sqlx::query_as("SELECT gambar, gambar_mime FROM rekening WHERE id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(still.is_none());

    // Audit ubah: nilai_lama LENGKAP + punya_gambar, nilai_baru fresh.
    let (lama, baru): (Option<Value>, Value) = sqlx::query_as(
        "SELECT nilai_lama, nilai_baru FROM log_audit \
         WHERE aksi = 'rekening.ubah' AND entitas = 'rekening' AND entitas_id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    let lama = lama.unwrap();
    assert_eq!(lama["id"], id);
    assert_eq!(lama["nama"], nama);
    assert_eq!(lama["punya_gambar"], true);
    assert_eq!(lama["gambar_mime"], "image/png");
    assert_eq!(lama["gambar_ukuran"], isi.len() as i64);
    assert_eq!(baru["punya_gambar"], false);

    // Tanpa gambar: 404 domain.
    let (status, _, _) = ambil_gambar(&mut app, &t, id).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::get(format!("/api/rekening/{id}/gambar"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json["message"], "Rekening ini tidak punya gambar.");

    // Penghuni: gambar aktif boleh, rekening nonaktif 404.
    let nama_aktif = format!("QRIS Aktif {}", acak());
    let (_, aktif) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/rekening")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={batas}"),
            )
            .body(multipart(
                batas,
                &[("jenis", "qris"), ("nama", &nama_aktif)],
                Some(("gambar", "qris.png", &isi)),
            ))
            .unwrap(),
    )
    .await;
    let id_aktif = aktif["data"]["id"].as_i64().unwrap();
    let (_, nonaktif) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/rekening")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={batas}"),
            )
            .body(multipart(
                batas,
                &[
                    ("jenis", "qris"),
                    ("nama", &format!("QRIS Lama {}", acak())),
                    ("aktif", "0"),
                ],
                Some(("gambar", "qris.png", &isi)),
            ))
            .unwrap(),
    )
    .await;
    let id_nonaktif = nonaktif["data"]["id"].as_i64().unwrap();

    let penghuni = token("penghuni@kos.test").await.unwrap();
    let (status, _, bytes) = ambil_gambar(&mut app, &penghuni, id_aktif).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&bytes[..], &isi[..]);
    let (status, _, _) = ambil_gambar(&mut app, &penghuni, id_nonaktif).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "nonaktif tidak boleh bocor");

    // Rekening yang tidak ada → 404 domain, bukan 500.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/rekening/99999999/gambar")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json["message"], "Rekening tidak ditemukan.");
}

#[tokio::test]
async fn rekening_hapus_audit_dan_peran() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(db) = pool().await else {
        eprintln!("skip");
        return;
    };
    let t = token("pemilik@kos.test").await.unwrap();
    let nama = format!("BCA Hapus {}", acak());
    let (_, json) = tambah_json(
        &mut app,
        &t,
        json!({ "nama": nama, "nomor": "9876543210", "urutan": 7 }),
    )
    .await;
    let id = json["data"]["id"].as_i64().unwrap();

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::delete(format!("/api/rekening/{id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["id"], id);

    let sisa: i64 = sqlx::query_scalar("SELECT count(*) FROM rekening WHERE id = $1")
        .bind(id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(sisa, 0);

    let (lama, baru): (Option<Value>, Option<Value>) = sqlx::query_as(
        "SELECT nilai_lama, nilai_baru FROM log_audit \
         WHERE aksi = 'rekening.hapus' AND entitas = 'rekening' AND entitas_id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    let lama = lama.unwrap();
    assert_eq!(lama["id"], id);
    assert_eq!(lama["nama"], nama);
    assert_eq!(lama["nomor"], "9876543210");
    assert_eq!(lama["urutan"], 7);
    assert_eq!(lama["punya_gambar"], false);
    assert_eq!(baru, None, "hapus = nilai_baru null (PHP null)");

    // Hapus/ubah id yang tidak ada → 404 domain.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::delete("/api/rekening/99999999")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    assert_eq!(json["message"], "Rekening tidak ditemukan.");

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::put("/api/rekening/99999999")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "nama": "X" }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    assert_eq!(json["message"], "Rekening tidak ditemukan.");

    // Pengelola: baca boleh, tulis 403.
    let pengelola = token("pengelola@kos.test").await.unwrap();
    let (status, _) = kirim(
        &mut app,
        Some(&pengelola),
        Request::get("/api/rekening").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, json) = tambah_json(
        &mut app,
        &pengelola,
        json!({ "nama": format!("Rekening Pengelola {}", acak()) }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{json}");
    assert_eq!(
        json["message"],
        "Peran Anda tidak berhak mengakses sumber daya ini."
    );

    // Penghuni: daftar lengkap ditolak (memuat rekening nonaktif).
    let penghuni = token("penghuni@kos.test").await.unwrap();
    let (status, _) = kirim(
        &mut app,
        Some(&penghuni),
        Request::get("/api/rekening").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
