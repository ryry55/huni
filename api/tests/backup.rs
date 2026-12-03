//! Cron backup (PR #18): rahasia, kunci, dump, unggah, retensi.
//! `pg_dump` diganti helper kecil supaya tes tidak bergantung pada instalasi
//! postgresql-client di mesin penguji; jalur produksi tetap `pg_dump`.

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header::AUTHORIZATION};
use http_body_util::BodyExt;
use serde_json::Value;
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

async fn get(app: &mut axum::Router, token: Option<&str>, jalur: &str) -> (StatusCode, Value) {
    let mut req = Request::get(jalur).body(Body::empty()).unwrap();
    if let Some(t) = token {
        req.headers_mut()
            .insert(AUTHORIZATION, format!("Bearer {t}").parse().unwrap());
    }
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let _headers: HeaderMap = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn helper_pg_dump(dir: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let sumber = dir.join("dump_uji.rs");
        let exe = dir.join("dump_uji.exe");
        std::fs::write(
            &sumber,
            r#"
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let berkas = &args[6];
    if std::env::var("PG_DUMP_GAGAL").is_ok() {
        eprintln!("dump gagal uji");
        std::process::exit(1);
    }
    let isi = if std::env::var("PG_DUMP_KOSONG").is_ok() {
        String::new()
    } else {
        "-- dump uji\nCREATE TABLE x(id int);\n".to_string()
    };
    std::fs::write(berkas, isi).unwrap();
}
"#,
        )
        .unwrap();
        let status = std::process::Command::new("rustc")
            .args(["--edition", "2021", "-O"])
            .arg(&sumber)
            .arg("-o")
            .arg(&exe)
            .status()
            .expect("rustc untuk helper pg_dump");
        assert!(status.success());
        exe
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let skrip = dir.join("dump_uji.sh");
        std::fs::write(
            &skrip,
            "#!/bin/sh\n\
             if [ -n \"$PG_DUMP_GAGAL\" ]; then echo 'dump gagal uji' >&2; exit 1; fi\n\
             if [ -n \"$PG_DUMP_KOSONG\" ]; then : > \"$6\"; exit 0; fi\n\
             printf -- '-- dump uji\\nCREATE TABLE x(id int);\\n' > \"$6\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&skrip, std::fs::Permissions::from_mode(0o755)).unwrap();
        skrip
    }
}

fn nama_backup(hari_lalu: i64) -> String {
    let waktu =
        (chrono::Utc::now() + chrono::Duration::hours(7)) - chrono::Duration::days(hari_lalu);
    format!("kos-{}.sql", waktu.format("%Y%m%dT%H%M%S"))
}

fn berkas_backup(dir: &Path) -> Vec<String> {
    let mut daftar: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("kos-") && n.ends_with(".sql"))
        .collect();
    daftar.sort();
    daftar
}

#[tokio::test]
async fn cron_backup_aman_dan_retensi() {
    let Some(mut app) = app().await else {
        eprintln!("skip: DATABASE_URL tidak disetel");
        return;
    };
    let db = pool().await.unwrap();
    let dir = std::env::temp_dir().join(format!("huni-backup-uji-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let helper = helper_pg_dump(&dir);
    let endpoint = url::Url::from_file_path(&dir).unwrap().to_string();

    // Rahasia kosong -> 503 pola cron.
    unsafe { std::env::remove_var("CRON_SECRET") };
    let (status, json) = get(&mut app, None, "/api/cron/backup").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        json["message"],
        "Endpoint cron belum dikonfigurasi. Setel CRON_SECRET."
    );

    // Rahasia sah, konfigurasi backup kosong -> 503 (bukan "berhasil" tanpa berkas).
    unsafe { std::env::set_var("CRON_SECRET", "rahasia-backup") };
    let (status, json) = get(&mut app, Some("rahasia-backup"), "/api/cron/backup").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{json}");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .starts_with("Backup belum dikonfigurasi.")
    );

    // Rahasia salah -> 401.
    let (status, json) = get(&mut app, Some("salah"), "/api/cron/backup").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(json["message"], "Tidak berwenang.");

    // Konfigurasi file:// + helper pg_dump.
    unsafe {
        std::env::set_var("BACKUP_BUCKET", "uji");
        std::env::set_var("BACKUP_ENDPOINT", &endpoint);
        std::env::set_var("BACKUP_ACCESS_KEY_ID", "uji");
        std::env::set_var("BACKUP_SECRET_ACCESS_KEY", "uji");
        std::env::set_var("BACKUP_REGION", "auto");
        std::env::set_var("BACKUP_SIMPAN_HARI", "14");
        std::env::set_var("PG_DUMP_BIN", &helper);
        std::env::remove_var("PG_DUMP_GAGAL");
        std::env::remove_var("PG_DUMP_KOSONG");
    }

    // Terkunci -> 409, bukan menumpuk dua dump.
    let mut koneksi = db.acquire().await.unwrap();
    let dapat: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock(7331000002)")
        .fetch_one(&mut *koneksi)
        .await
        .unwrap();
    assert!(dapat);
    let (status, json) = get(&mut app, Some("rahasia-backup"), "/api/cron/backup").await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(json["data"]["dijalankan"], false);
    assert_eq!(json["data"]["keluaran"], "Backup lain sedang berjalan.");
    sqlx::query("SELECT pg_advisory_unlock(7331000002)")
        .execute(&mut *koneksi)
        .await
        .unwrap();
    drop(koneksi);

    // Retensi: objek lama (>14 hari) dihapus, yang masih muda dipertahankan.
    let lama = dir.join(nama_backup(20));
    let muda = dir.join(nama_backup(2));
    std::fs::write(&lama, "-- lama\n").unwrap();
    std::fs::write(&muda, "-- muda\n").unwrap();

    let (status, json) = get(&mut app, Some("rahasia-backup"), "/api/cron/backup").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["data"]["dijalankan"], true);
    let keluaran = json["data"]["keluaran"].as_str().unwrap();
    assert!(keluaran.contains("byte"), "{keluaran}");
    assert!(keluaran.contains("kos-"), "{keluaran}");

    let daftar = berkas_backup(&dir);
    assert_eq!(daftar.len(), 2, "{daftar:?}");
    assert!(!lama.exists(), "objek 20 hari seharusnya dihapus");
    assert!(muda.exists(), "objek 2 hari seharusnya dipertahankan");
    let baru = daftar
        .iter()
        .find(|n| **n != muda.file_name().unwrap().to_str().unwrap())
        .unwrap();
    let isi = std::fs::read_to_string(dir.join(baru)).unwrap();
    assert!(isi.starts_with("-- dump uji"), "{isi}");

    // Dump gagal -> 500 terlihat oleh monitor, bukan sukses diam-diam.
    unsafe { std::env::set_var("PG_DUMP_GAGAL", "1") };
    let (status, json) = get(&mut app, Some("rahasia-backup"), "/api/cron/backup").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert_eq!(json["message"], "Backup gagal.");
    assert!(
        json["errors"]["backup"][0]
            .as_str()
            .unwrap()
            .contains("dump gagal uji")
    );
    unsafe { std::env::remove_var("PG_DUMP_GAGAL") };

    // Dump 0 byte tidak pernah diunggah.
    let sebelum = berkas_backup(&dir);
    unsafe { std::env::set_var("PG_DUMP_KOSONG", "1") };
    let (status, json) = get(&mut app, Some("rahasia-backup"), "/api/cron/backup").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert!(
        json["errors"]["backup"][0]
            .as_str()
            .unwrap()
            .contains("0 byte")
    );
    assert_eq!(berkas_backup(&dir), sebelum);
    unsafe { std::env::remove_var("PG_DUMP_KOSONG") };

    for nama in [
        "CRON_SECRET",
        "BACKUP_BUCKET",
        "BACKUP_ENDPOINT",
        "BACKUP_ACCESS_KEY_ID",
        "BACKUP_SECRET_ACCESS_KEY",
        "BACKUP_REGION",
        "BACKUP_SIMPAN_HARI",
        "PG_DUMP_BIN",
    ] {
        unsafe { std::env::remove_var(nama) };
    }
    let _ = std::fs::remove_dir_all(&dir);
}
