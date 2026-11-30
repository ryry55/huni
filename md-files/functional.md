# Functional Spec

What Huni does, for whom, and the rules it follows.
Last updated: 2026-12-01 · How it is built: `technical.md` · Look and feel: `uix.md`
Source of asks: `requirement.md`

## 1. Overview

One way in, one kos:

- **Web app** (SPA): the owner (and optional managers) manage rooms, tenants, contracts,
  rates, policy, billing and payments; tenants use a portal for their own invoices,
  payments, rules, wifi and damage reports.
- Page text is Bahasa Indonesia. Code and specs are English.

## 2. Roles

Three roles. `pengelola` has per-capability permissions; the owner cannot delegate
granting permissions.

| | pemilik | pengelola | penghuni |
|---|---|---|---|
| Manage rooms, facilities, rules | ✓ | kelola_kamar | — |
| Manage tenants, contracts | ✓ | kelola_penghuni | — |
| View rates, components, policy | ✓ | ✓ | — |
| Change rates, components, policy | ✓ | propose (ubah_tarif / ubah_kebijakan) | — |
| Publish invoices, cancel, waive penalty | ✓ | terbitkan_tagihan | — |
| Record / reverse / verify payments | ✓ | kelola_pembayaran | — |
| Rekaning (bank/QRIS accounts) | ✓ | — | — |
| View audit log | ✓ | baca_audit | — |
| Own invoices, payments, rules, wifi | — | — | ✓ |
| Report room damage | — | — | ✓ |
| View damage reports, resolve | ✓ | kelola_kamar | — |

Pengelola without a capability gets **403** from its write endpoints. Reads of kos data
are open to pemilik+pengelola — seeing is required to work; changing is what needs guarding.
`log_audit` is the read exception (baca_audit only): it contains everyone's every move.

## 3. Billing rules (the core value)

| Rule | Statement | Test points |
|---|---|---|
| R-01 Prorata | First month = rate × days-staying / days-in-month, half-up, move-in day counts, full month = exactly full rate, no exit proration | 15 Oct → 17/31; 31 Oct → 1/31; 28 Feb → 1/28; day 1 ≠ rate−1 |
| R-02 One invoice per contract+period | Unique **partial** index (cancelled rows free the period); second attempt → 409; double-click proof | parallel requests race test |
| R-03 Penalty | grace 7, then 1%/day of frozen principal, cap 30%; cap hit exactly at late day 37; computed on read; instalments never lower the basis; waivable with reason | day 8 → 15.000; day 30 → 345.000; day 37 & 365 → 450.000 (principal 1.500.000) |
| R-04 Arrears aging | not-yet-due / 0–30 / 31–60 / >60; lunas and dibatalkan never count; sebagian always counts | boundary 30/31, 60/61 |
| R-05 Policy completeness | Publishing refused (422 naming the missing dimension) until rent unit, due date and penalty shape are set | publish with empty policy |
| R-06 Rates never retroactive | Rate history append-only + invoice freezes rate, components and penalty parameters as snapshots | bill Oct, change Nov rate, Oct unchanged |
| R-07 Isolation & audit | Tenant queries filtered at the source (other's data → 404, never 403); every status change audit-logged; audit append-only at DB level | cross-access attempt |
| R-08 Billing cycle | One global switch (tanggal_1 / anniversary); publish day 1–28 only delays; cycle dates clamped to end of month; duplicate check per month; switching pattern mid-month never double-bills | 15 Mar anniversary → 15 Mar invoice |

Money is whole rupiah (`numeric(14,0)`), integer arithmetic, never floats.

## 4. Invoice lifecycle

`belum_bayar` → (`sebagian`) → `lunas`; `dibatalkan` by the owner with a reason (row stays,
period re-billable). Status is always derived from `SUM(payments)`; `total_final` frozen
once at `lunas`, unfrozen if a reversal cancels the payoff. Overpayment rejected 422.
`sisa` in responses = max(0, total − paid).

Payments are append-only (DB trigger). A correction is a negative reversing row pointing
at the original, reversible once. Cash payments require received-by. Gateway webhooks
(signature-checked, duplicate-safe by unique index) record payments with source
`gateway_webhook` and no human recorder.

## 5. Tenant portal

Own invoices (with running penalty), own payment history, house rules, room facilities,
active kos wifi credentials (only while the contract runs; CCTV/RFID never), damage
reports with up to 3 photos (≤ 5 MB, JPG/PNG/WEBP, stored as DB bytes served through
time-limited signed routes, reporter+owner only). Reporting flips the room to `perbaikan`
(repair) — repairing rooms still bill in full; only `kelola_kamar` resolves a report.

Consent gate (PDP) before first use of the portal; tenant may view and delete own personal
data (anonymises identity, keeps money records intact and auditable).

## 6. Notifications & accounts

In-app notification rows written in the same transaction; emails sent after the response
is ready — email failure logs a warning, never fails the request. Activation and password
reset use one-time tokens (SHA-256 stored, never logged), initial passwords never exist.
Login rate limits count failures only. Max 3 sessions per account; password change kills
all other tokens.

## 7. What Huni deliberately does not do

No accounting, no attendance, no utility sub-metering (rent is all-in), no payment
gateway UI beyond a webhook, no native mobile app (PWA), no WhatsApp notifications,
no multi-kos, no deposits — the system does not collect, record or return deposits;
a kos that charges one records it outside the system. A column that stores a number with
no consequence is worse than no column, because it makes people believe the money is
being tracked.
