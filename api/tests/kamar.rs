//! Kamar integration tests (task.md D8). Same recipe as skeleton.rs:
//! DATABASE_URL + baseline schema + seed, else skipped.
//! Room numbers are randomized per run — the tables are append-only by
//! design (log_audit), so tests must not reuse fixed numbers.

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

fn nomor_acak(prefix: &str) -> String {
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

async fn buat_kamar(app: &mut axum::Router, t: &str, nomor: &str) -> Value {
    let (_, json) = kirim(
        app,
        Some(t),
        Request::post("/api/kamar")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "nomor": nomor }).to_string()))
            .unwrap(),
    )
    .await;
    json
}

#[tokio::test]
async fn index_bentuk_dan_gerbang() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let (status, _) = kirim(
        &mut app,
        None,
        Request::get("/api/kamar").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let Some(t_penghuni) = token("penghuni@kos.test").await else {
        eprintln!("skip");
        return;
    };
    let (status, json) = kirim(
        &mut app,
        Some(&t_penghuni),
        Request::get("/api/kamar").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        json["message"],
        "Peran Anda tidak berhak mengakses sumber daya ini."
    );

    let Some(t) = token("pemilik@kos.test").await else {
        eprintln!("skip");
        return;
    };
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/kamar").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let data = json["data"].as_array().unwrap();
    assert!(!data.is_empty());
    for k in data {
        for kunci in [
            "id",
            "nomor",
            "tipe",
            "status_huni",
            "catatan",
            "penghuni",
            "tarif_terakhir",
            "fasilitas",
            "laporan_terbuka",
        ] {
            assert!(k.get(kunci).is_some(), "kunci {kunci} hilang: {k}");
        }
    }
}

#[tokio::test]
async fn simpan_dan_duplikat() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(t) = token("pemilik@kos.test").await else {
        eprintln!("skip");
        return;
    };
    let nomor = nomor_acak("T1");
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/kamar")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "nomor": nomor, "tipe": "Standar" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    assert_eq!(json["data"]["nomor"], nomor);
    assert_eq!(json["data"]["status_huni"], "kosong");

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/kamar")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "nomor": nomor }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Nomor kamar sudah dipakai.");
    assert_eq!(json["errors"]["nomor"][0], "Nomor kamar sudah dipakai.");

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::post("/api/kamar")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "nomor": "" }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json["message"], "Nomor kamar wajib diisi.");
}

#[tokio::test]
async fn ubah_dan_jejak_audit() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(t) = token("pemilik@kos.test").await else {
        eprintln!("skip");
        return;
    };
    let nomor = nomor_acak("T2");
    let json = buat_kamar(&mut app, &t, &nomor).await;
    let id = json["data"]["id"].as_i64().unwrap();

    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::put(format!("/api/kamar/{id}"))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "nomor": nomor, "catatan": "dekat jendela" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["catatan"], "dekat jendela");

    let (status, _) = kirim(
        &mut app,
        Some(&t),
        Request::put(format!("/api/kamar/{id}"))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "nomor": nomor, "status_huni": "perbaikan" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, _) = kirim(
        &mut app,
        Some(&t),
        Request::put("/api/kamar/999999")
            .header("content-type", "application/json")
            .body(Body::from(json!({ "nomor": nomor }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn tarif_berlaku() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(t) = token("pemilik@kos.test").await else {
        eprintln!("skip");
        return;
    };
    let nomor = nomor_acak("T3");
    let json = buat_kamar(&mut app, &t, &nomor).await;
    let id = json["data"]["id"].as_i64().unwrap();
    let (status, json) = kirim(
        &mut app,
        Some(&t),
        Request::get(format!("/api/kamar/{id}/tarif-berlaku"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json["data"].is_null(), "belum ada tarif: {json}");
}

#[tokio::test]
async fn pengelola_boleh_karena_wewenang() {
    let Some(mut app) = app().await else {
        eprintln!("skip");
        return;
    };
    let Some(t) = token("pengelola@kos.test").await else {
        eprintln!("skip");
        return;
    };
    let (status, _) = kirim(
        &mut app,
        Some(&t),
        Request::get("/api/kamar").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let nomor = nomor_acak("T4");
    let json = buat_kamar(&mut app, &t, &nomor).await;
    assert_eq!(
        json["data"]["nomor"], nomor,
        "pengelola punya kelola_kamar: {json}"
    );
}
