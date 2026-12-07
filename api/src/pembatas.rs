//! Pembatas laju lintas-instance (paritas Laravel `CACHE_STORE=database`).
//!
//! Hitungan limiter disimpan di tabel `cache` yang dipakai bersama semua
//! instance API, bukan di memori proses — penyerang yang menyebar
//! permintaannya ke dua instance tidak mendapat dua jatah. Jendelanya
//! fixed-window sejak hit pertama, seperti `RateLimiter` Laravel; baris
//! kedaluwarsa di-reset oleh hit berikutnya.

use sqlx::PgPool;

fn epoch() -> i64 {
    chrono::Utc::now().timestamp()
}

/// `RateLimiter::tooManyAttempts` + `hit` dalam satu panggilan: `false`
/// berarti permintaan ini harus ditolak (hit tetap tercatat, seperti
/// jendela yang penuh).
pub(crate) async fn boleh_dan_hit(
    db: &PgPool,
    kunci: &str,
    batas: i64,
    umur: i64,
) -> sqlx::Result<bool> {
    let jumlah = hit(db, kunci, umur).await?;
    Ok(jumlah <= batas)
}

/// `RateLimiter::hit` — tambah satu; baris kedaluwarsa mulai ulang dari 1.
pub(crate) async fn hit(db: &PgPool, kunci: &str, umur: i64) -> sqlx::Result<i64> {
    let now = epoch();
    let (n,): (i64,) = sqlx::query_as(
        "INSERT INTO cache (key, value, expiration) VALUES ($1, '1', $2) \
         ON CONFLICT (key) DO UPDATE SET \
           value = CASE WHEN cache.expiration <= $3 THEN '1' \
                        ELSE (cache.value::bigint + 1)::text END, \
           expiration = CASE WHEN cache.expiration <= $3 THEN $2 \
                             ELSE cache.expiration END \
         RETURNING value::bigint",
    )
    // expiration integer (skema Laravel); bind i32 supaya tipe param cocok.
    .bind(kunci)
    .bind((now + umur) as i32)
    .bind(now as i32)
    .fetch_one(db)
    .await?;
    Ok(n)
}

/// `RateLimiter::tooManyAttempts` — tanpa menambah hitungan.
pub(crate) async fn terlalu_banyak(db: &PgPool, kunci: &str, batas: i64) -> sqlx::Result<bool> {
    let n: Option<i64> =
        sqlx::query_scalar("SELECT value::bigint FROM cache WHERE key = $1 AND expiration > $2")
            .bind(kunci)
            .bind(epoch() as i32)
            .fetch_optional(db)
            .await?;
    Ok(n.unwrap_or(0) >= batas)
}

/// `RateLimiter::availableIn` — detik sampai jendela terbuka lagi.
pub(crate) async fn tunggu(db: &PgPool, kunci: &str) -> sqlx::Result<i64> {
    let ex: Option<i32> = sqlx::query_scalar("SELECT expiration FROM cache WHERE key = $1")
        .bind(kunci)
        .fetch_optional(db)
        .await?;
    Ok(i64::from(ex.unwrap_or(0)).saturating_sub(epoch()).max(0))
}

/// `RateLimiter::clear` — percobaan berhasil membersihkan hitungan kunci.
pub(crate) async fn bersihkan(db: &PgPool, kunci: &str) -> sqlx::Result<u64> {
    let n = sqlx::query("DELETE FROM cache WHERE key = $1")
        .bind(kunci)
        .execute(db)
        .await?;
    Ok(n.rows_affected())
}
