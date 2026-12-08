//! Mode demo: tanggal sistem dapat digeser lewat header `X-Simulasi-Tanggal`.
//!
//! Hanya aktif bila `DEMO_MODE=1`. Nilainya disimpan di task-local — dua
//! permintaan paralel dengan tanggal berbeda tidak boleh saling mengganggu,
//! jadi global statis tidak dipakai.

use axum::extract::Request;
use axum::http::header::HeaderValue;
use axum::middleware::Next;
use axum::response::Response;
use chrono::NaiveDate;

tokio::task_local! {
    static TANGGAL: Option<NaiveDate>;
}

pub(crate) async fn middleware(req: Request, next: Next) -> Response {
    let tgl = if crate::tagihan::demo_mode() {
        req.headers()
            .get("x-simulasi-tanggal")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
    } else {
        None
    };
    let mut res = TANGGAL.scope(tgl, next.run(req)).await;
    // Paritas Laravel: `SimulasiTanggal` SELALU mengirim `X-Simulasi-Dipakai`
    // dengan nilai true|false — bukan hanya saat simulasi aktif — supaya
    // klien bisa membedakan "tidak dipakai" dari "tidak tahu".
    res.headers_mut().insert(
        "x-simulasi-dipakai",
        HeaderValue::from_static(if tgl.is_some() { "true" } else { "false" }),
    );
    if let (Some(_), Ok(v)) = (
        tgl,
        HeaderValue::from_str(&crate::tagihan::hari_ini_sistem().to_string()),
    ) {
        res.headers_mut().insert("x-tanggal-sistem", v);
    }
    res
}

/// Tanggal simulasi request ini, bila mode demo menyala dan headernya sah.
pub(crate) fn tanggal() -> Option<NaiveDate> {
    TANGGAL.try_with(|v| *v).ok().flatten()
}

pub(crate) fn aktif() -> bool {
    tanggal().is_some()
}
