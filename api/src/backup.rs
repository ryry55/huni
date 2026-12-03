//! Backup harian ke object storage (peningkatan sengaja, bukan paritas).
//!
//! Laravel menulis dump ke disk container dan kehilangannya saat restart.
//! Huni menulis ke object storage S3-compatible (Cloudflare R2) dan menolak
//! mengaku berhasil bila berkas kosong/gagal diunggah.

use std::process::Command;
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use chrono::{Duration, NaiveDateTime, Utc};
use futures_util::StreamExt;
use object_store::aws::AmazonS3Builder;
use object_store::local::LocalFileSystem;
use object_store::path::Path;
use object_store::{
    Attribute, AttributeValue, Attributes, ObjectStore, ObjectStoreExt, PutOptions, PutPayload,
};
use serde_json::{Value, json};

use crate::AppState;
use crate::gateway::{bearer, sama_waktu};

/// Kunci advisory terpisah dari cron tagihan (7331000001).
const KUNCI_BACKUP: i64 = 7_331_000_002;

struct Konfig {
    bucket: String,
    endpoint: String,
    access: String,
    secret: String,
    region: String,
    simpan_hari: i64,
}

fn env_wajib(nama: &str) -> Option<String> {
    std::env::var(nama)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn baca_konfig() -> Option<Konfig> {
    Some(Konfig {
        bucket: env_wajib("BACKUP_BUCKET")?,
        endpoint: env_wajib("BACKUP_ENDPOINT")?,
        access: env_wajib("BACKUP_ACCESS_KEY_ID")?,
        secret: env_wajib("BACKUP_SECRET_ACCESS_KEY")?,
        region: env_wajib("BACKUP_REGION").unwrap_or_else(|| "auto".to_string()),
        simpan_hari: std::env::var("BACKUP_SIMPAN_HARI")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(14),
    })
}

fn galat_server_value(sebab: String) -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({
            "message": "Backup gagal.",
            "errors": { "backup": [sebab] }
        })),
    )
}

/// `file://` dipakai tes (object_store LocalFileSystem); selain itu S3/R2.
fn buka_simpanan(konfig: &Konfig) -> Result<Arc<dyn ObjectStore>, String> {
    if konfig.endpoint.starts_with("file:") {
        let url = url::Url::parse(&konfig.endpoint)
            .map_err(|e| format!("BACKUP_ENDPOINT bukan URL: {e}"))?;
        let path = url
            .to_file_path()
            .map_err(|_| "BACKUP_ENDPOINT bukan path file yang sah.".to_string())?;
        std::fs::create_dir_all(&path)
            .map_err(|e| format!("direktori backup tidak bisa dibuat: {e}"))?;
        let store = LocalFileSystem::new_with_prefix(&path)
            .map_err(|e| format!("local object store gagal: {e}"))?;
        return Ok(Arc::new(store));
    }

    let store = AmazonS3Builder::new()
        .with_bucket_name(&konfig.bucket)
        .with_endpoint(&konfig.endpoint)
        .with_access_key_id(&konfig.access)
        .with_secret_access_key(&konfig.secret)
        .with_region(&konfig.region)
        .with_allow_http(konfig.endpoint.starts_with("http://"))
        .build()
        .map_err(|e| format!("object storage gagal disiapkan: {e}"))?;
    Ok(Arc::new(store))
}

fn cap_ke_waktu(nama: &str) -> Option<NaiveDateTime> {
    let inti = nama.strip_prefix("kos-")?.strip_suffix(".sql")?;
    NaiveDateTime::parse_from_str(inti, "%Y%m%dT%H%M%S").ok()
}

async fn jalankan_dump(berkas: &std::path::Path) -> Result<(), String> {
    let database_url = env_wajib("DATABASE_URL").ok_or("DATABASE_URL belum disetel.")?;
    let pg_dump = std::env::var("PG_DUMP_BIN").unwrap_or_else(|_| "pg_dump".to_string());
    let berkas = berkas.to_path_buf();

    let password = url::Url::parse(&database_url)
        .ok()
        .and_then(|u| u.password().map(str::to_string));

    let hasil = tokio::task::spawn_blocking(move || {
        let mut cmd = Command::new(&pg_dump);
        cmd.args([
            "--clean",
            "--if-exists",
            "--no-owner",
            "--no-privileges",
            "--file",
        ])
        .arg(&berkas)
        .arg("--dbname")
        .arg(&database_url)
        .env("PGCONNECT_TIMEOUT", "10");
        if let Some(password) = password {
            cmd.env("PGPASSWORD", password);
        }
        cmd.output()
    })
    .await
    .map_err(|e| format!("pg_dump tidak bisa dijalankan: {e}"))?
    .map_err(|e| {
        format!(
            "pg_dump tidak ditemukan/gagal dijalankan: {e}. Pasang postgresql-client atau setel PG_DUMP_BIN."
        )
    })?;

    if !hasil.status.success() {
        let sebab = String::from_utf8_lossy(&hasil.stderr).trim().to_string();
        return Err(if sebab.is_empty() {
            format!("pg_dump keluar dengan status {}.", hasil.status)
        } else {
            format!("pg_dump gagal: {sebab}")
        });
    }
    Ok(())
}

async fn retensi(store: &dyn ObjectStore, simpan_hari: i64) -> Result<(), String> {
    let batas = (Utc::now() + Duration::hours(7)).naive_utc() - Duration::days(simpan_hari.max(0));
    let mut daftar = store.list(Some(&Path::from("")));
    while let Some(item) = daftar.next().await {
        let meta = item.map_err(|e| format!("daftar objek gagal: {e}"))?;
        let Some(nama) = meta.location.filename() else {
            continue;
        };
        if let Some(waktu) = cap_ke_waktu(nama)
            && waktu < batas
        {
            store
                .delete(&meta.location)
                .await
                .map_err(|e| format!("hapus objek lama {nama} gagal: {e}"))?;
        }
    }
    Ok(())
}

async fn jalankan(konfig: &Konfig) -> Result<String, String> {
    let temp = std::env::temp_dir().join(format!("huni-backup-{}.sql", uuid::Uuid::new_v4()));

    let hasil = jalankan_backup(konfig, &temp).await;
    let _ = tokio::fs::remove_file(&temp).await;
    hasil
}

async fn jalankan_backup(konfig: &Konfig, temp: &std::path::Path) -> Result<String, String> {
    jalankan_dump(temp).await?;

    let isi = tokio::fs::read(temp)
        .await
        .map_err(|e| format!("berkas dump tidak bisa dibaca: {e}"))?;
    if isi.is_empty() {
        // Pelajaran Laravel: berkas 0 byte terlihat seperti backup sampai
        // saat benar-benar dibutuhkan. Jangan pernah diunggah.
        return Err("dump 0 byte; tidak diunggah.".to_string());
    }
    if !isi.starts_with(b"--") {
        return Err("dump tidak diawali komentar SQL; curiga berkas rusak.".to_string());
    }

    let store = buka_simpanan(konfig)?;
    let nama = format!(
        "kos-{}.sql",
        (Utc::now() + Duration::hours(7)).format("%Y%m%dT%H%M%S")
    );
    let lokasi = Path::from(nama.as_str());
    let muat = PutPayload::from(isi.clone());
    let unggah: Result<(), object_store::Error> = if konfig.endpoint.starts_with("file:") {
        // LocalFileSystem menolak opts.attributes; content-type tidak berlaku
        // untuk berkas lokal (jalur tes).
        store.put(&lokasi, muat).await.map(|_| ())
    } else {
        let attributes = Attributes::from_iter([(
            Attribute::ContentType,
            AttributeValue::from("application/sql"),
        )]);
        store
            .put_opts(
                &lokasi,
                muat,
                PutOptions {
                    attributes,
                    ..Default::default()
                },
            )
            .await
            .map(|_| ())
    };
    unggah.map_err(|e| format!("unggah {nama} gagal: {e}"))?;

    if let Err(e) = retensi(store.as_ref(), konfig.simpan_hari).await {
        tracing::warn!("retensi backup: {e}");
    }

    Ok(format!("backup {} byte → {nama}", isi.len()))
}

/// GET /api/cron/backup — dipanggil Vercel cron (02:00 WIB).
pub async fn cron_backup(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    let rahasia = std::env::var("CRON_SECRET").unwrap_or_default();
    if rahasia.is_empty() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "message": "Endpoint cron belum dikonfigurasi. Setel CRON_SECRET." })),
        );
    }
    let dikirim = bearer(&headers);
    if dikirim.is_empty() || !sama_waktu(rahasia.as_bytes(), dikirim.as_bytes()) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "message": "Tidak berwenang." })),
        );
    }

    let Some(konfig) = baca_konfig() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "message": "Backup belum dikonfigurasi. Setel BACKUP_BUCKET, BACKUP_ENDPOINT, BACKUP_ACCESS_KEY_ID, dan BACKUP_SECRET_ACCESS_KEY."
            })),
        );
    };

    let mut koneksi = match state.db.acquire().await {
        Ok(k) => k,
        Err(e) => return galat_server_value(format!("koneksi database: {e}")),
    };
    let dapat: bool = match sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(KUNCI_BACKUP)
        .fetch_one(&mut *koneksi)
        .await
    {
        Ok(v) => v,
        Err(e) => return galat_server_value(format!("kunci backup: {e}")),
    };
    if !dapat {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "data": { "dijalankan": false, "keluaran": "Backup lain sedang berjalan." }
            })),
        );
    }

    let hasil = jalankan(&konfig).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(KUNCI_BACKUP)
        .execute(&mut *koneksi)
        .await;
    drop(koneksi);

    match hasil {
        Ok(keluaran) => (
            StatusCode::OK,
            Json(json!({ "data": { "dijalankan": true, "keluaran": keluaran } })),
        ),
        Err(sebab) => galat_server_value(sebab),
    }
}
