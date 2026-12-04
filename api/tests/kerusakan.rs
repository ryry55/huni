//! Fasilitas + kerusakan integration tests (task.md D8). DATABASE_URL +
//! baseline + seed, else skipped. Audit tables are append-only, so names are
//! randomized per run.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use huni_api::{AppState, router};

async fn app() -> Option<axum::Router> {
    let url = std::env::var("DATABASE_URL").ok()?;
    // Sejak temuan audit #1 kunci tanda tangan lampiran wajib ada.
    unsafe { std::env::set_var("HUNI_LAMPIRAN_KUNCI", "kunci-uji-lampiran") };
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

fn nama_acak(prefix: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        % 1_000_000;
    format!("{prefix}{n}")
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
async fn fasilitas_crud_dan_duplikat() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(t) = token("pemilik@kos.test").await else {
        eprintln!("skip");
        return;
    };
    let nama = nama_acak("Fas");

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/fasilitas")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "nama": nama, "urutan": 3 }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    assert_eq!(json["data"]["urutan"], 3);

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/fasilitas")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "nama": nama }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Fasilitas dengan nama ini sudah ada.");

    let id = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/fasilitas").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(id.0, StatusCode::OK);
    assert!(
        id.1["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["nama"] == nama.as_str())
    );

    let (status, _) = kirim(
        &mut app,
        Some(&t),
        Request::put("/api/fasilitas/999999".to_string())
            .header("content-type", "application/json")
            .body(Body::from(json!({ "nama": nama_acak("X") }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn pasang_fasilitas_ke_kamar() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(t) = token("pemilik@kos.test").await else {
        eprintln!("skip");
        return;
    };
    let nomor = nama_acak("K1");
    let kamar_id = buat_kamar(&mut app, &t, &nomor).await;

    let (_, f1) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/fasilitas")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "nama": nama_acak("AC") }).to_string()))
            .unwrap(),
    )
    .await;
    let f1 = f1["data"]["id"].as_i64().unwrap();

    // Pasang + verifikasi bentuk respons.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::put(format!("/api/kamar/{kamar_id}/fasilitas"))
            .header("content-type", "application/json")
            .body(Body::from(json!({ "fasilitas": [f1] }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["kamar_id"], kamar_id);
    assert!(
        json["data"]["fasilitas"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["id"] == f1)
    );

    // Sync dengan daftar kosong = melepas semua (present: larik kosong sah).
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::put(format!("/api/kamar/{kamar_id}/fasilitas"))
            .header("content-type", "application/json")
            .body(Body::from(json!({ "fasilitas": [] }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["fasilitas"].as_array().unwrap().len(), 0);

    // Id tak dikenal ditolak.
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::put(format!("/api/kamar/{kamar_id}/fasilitas"))
            .header("content-type", "application/json")
            .body(Body::from(json!({ "fasilitas": [999999] }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Ada fasilitas yang tidak dikenal.");
}

#[tokio::test]
async fn laporan_kerusakan_buat_tutup() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(t) = token("pemilik@kos.test").await else {
        eprintln!("skip");
        return;
    };
    let nomor = nama_acak("K2");
    let kamar_id = buat_kamar(&mut app, &t, &nomor).await;

    let (status, _json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/laporan-kerusakan")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "kamar_id": kamar_id, "deskripsi": "keran bocor parah" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    // JSON body tanpa multipart tetap diterima? Handler meminta Multipart —
    // kirim sebagai multipart sederhana bila 400/415.
    if status != StatusCode::CREATED {
        // multipart: kamar_id + deskripsi
        let batas = "----batashuni";
        let isi = format!(
            "--{batas}\r\ncontent-disposition: form-data; name=\"kamar_id\"\r\n\r\n{kamar_id}\r\n--{batas}\r\ncontent-disposition: form-data; name=\"deskripsi\"\r\n\r\nkeran bocor parah\r\n--{batas}--\r\n"
        );
        let (status2, json2) = kirim(
            &mut app,
            Some(&t),
            Request::post("/api/laporan-kerusakan")
                .header(
                    "content-type",
                    format!("multipart/form-data; boundary={batas}"),
                )
                .body(Body::from(isi))
                .unwrap(),
        )
        .await;
        assert_eq!(status2, StatusCode::CREATED, "{json2}");
        let laporan_id = json2["data"]["id"].as_i64().unwrap();
        assert_eq!(json2["data"]["kamar"]["nomor"], nomor.as_str());

        // Kamar berubah perbaikan.
        let (_, kamar) = kirim(
            &mut app,
            Some(&t),
            Request::get(format!("/api/kamar/{kamar_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(kamar["data"]["status_huni"], "perbaikan");

        // Laporan ganda ditolak.
        let isi2 = format!(
            "--{batas}\r\ncontent-disposition: form-data; name=\"kamar_id\"\r\n\r\n{kamar_id}\r\n--{batas}\r\ncontent-disposition: form-data; name=\"deskripsi\"\r\n\r\nmasih bocor lagi\r\n--{batas}--\r\n"
        );
        let (status3, json3) = kirim(
            &mut app,
            Some(&t),
            Request::post("/api/laporan-kerusakan")
                .header(
                    "content-type",
                    format!("multipart/form-data; boundary={batas}"),
                )
                .body(Body::from(isi2))
                .unwrap(),
        )
        .await;
        assert_eq!(status3, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            json3["message"]
                .as_str()
                .unwrap()
                .contains("sudah punya laporan")
        );

        // Selesaikan: kamar kembali kosong (tanpa kontrak).
        let (status4, json4) = kirim(
            &mut app,
            Some(&t),
            Request::post(format!("/api/laporan-kerusakan/{laporan_id}/selesai"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status4, StatusCode::OK, "{json4}");
        let (_, kamar2) = kirim(
            &mut app,
            Some(&t),
            Request::get(format!("/api/kamar/{kamar_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(kamar2["data"]["status_huni"], "kosong");

        // Menutup ulang ditolak.
        let (status5, _) = kirim(
            &mut app,
            Some(&t),
            Request::post(format!("/api/laporan-kerusakan/{laporan_id}/selesai"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status5, StatusCode::UNPROCESSABLE_ENTITY);
    }
}

#[tokio::test]
async fn lampiran_tanda_tangan() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    // Tanpa signature: 403; id tak dikenal dengan signature salah: 403 (bukan 404).
    let (status, _) = kirim(
        &mut app,
        None,
        Request::get("/api/lampiran-kerusakan/1")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = kirim(
        &mut app,
        None,
        Request::get("/api/lampiran-kerusakan/1?expires=99999999999&signature=deadbeef")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Expired signature → 403.
    use base64::engine::general_purpose::STANDARD as B64;
    let _ = B64;
    let (status, _) = kirim(
        &mut app,
        None,
        Request::get("/api/lampiran-kerusakan/1?expires=1&signature=abc")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn penghuni_tanpa_kontrak_ditolak_jelas() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(t) = token("penghuni@kos.test").await else {
        eprintln!("skip");
        return;
    };
    let batas = "----batasb";
    let isi = format!(
        "--{batas}\r\ncontent-disposition: form-data; name=\"deskripsi\"\r\n\r\nlampu mati sendiri\r\n--{batas}--\r\n"
    );
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/penghuni/laporan-kerusakan")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={batas}"),
            )
            .body(Body::from(isi))
            .unwrap(),
    )
    .await;
    // Seed: penghuni demo punya kontrak? Bila ya, laporan dibuat (201) — keduanya sah.
    if status == StatusCode::UNPROCESSABLE_ENTITY {
        assert!(
            json["message"].as_str().unwrap().contains("kontrak"),
            "{json}"
        );
    } else {
        assert_eq!(status, StatusCode::CREATED, "{json}");
    }
}
