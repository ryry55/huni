# Functional Spec

What Huni does, for whom, and the rules it follows.
Last updated: 2026-12-01 · How it is built: `technical.md` · Look and feel: `uix.md`
Source of asks: `requirement.md`

## 1. Overview

One way in, one kos:

- **Web app** (SPA): the owner (and optional managers) manage rooms, tenants, contracts,
  rates, policy, billing and payments; tenants use a portal for their own invoices,
  payments, rules, wifi and damage reports.
- Until setup is complete, the app tells the owner what is still missing and which comes
  first (`/penyiapan`): a checklist, not one rejection at a time.
- Page text is Bahasa Indonesia. Code and specs are English.

## 2. Roles

Three roles. `pengelola` has per-capability permissions (eight, closed list:
`kelola_kamar`, `kelola_penghuni`, `ubah_tarif`, `ubah_kebijakan`, `terbitkan_tagihan`,
`catat_pembayaran`, `verifikasi_pembayaran`, `baca_audit`); the owner cannot delegate
granting permissions.

| | pemilik | pengelola | penghuni |
|---|---|---|---|
| Manage rooms, facilities, rules, damage reports | ✓ | kelola_kamar | — |
| Manage tenants, contracts, first rate via a new contract | ✓ | kelola_penghuni (first rate: pemilik only, 422 otherwise) | — |
| View rates, components, policy | ✓ | ✓ | — |
| Change rates, components, policy | ✓ applied directly | propose only (ubah_tarif / ubah_kebijakan) → owner decides | — |
| Publish invoices, cancel | ✓ | terbitkan_tagihan | — |
| Waive a penalty | ✓ only | — | — |
| Record payments | ✓ | catat_pembayaran | — |
| Verify / reverse payments | ✓ | verifikasi_pembayaran | — |
| Bank/QRIS accounts (money arrives here) | ✓ only | — | — |
| View audit log | ✓ | baca_audit | — |
| Own invoices, payments, rules, wifi, pay-into accounts | — | — | ✓ |
| Report room damage | — | — | ✓ |

Pengelola without a capability gets **403** from its write endpoints. Reads of kos data
are open to pemilik+pengelola — seeing is required to work; changing is what needs guarding.
`log_audit` is the read exception (baca_audit only): it contains everyone's every move.

Duty separation on money: `catat_pembayaran` and `verifikasi_pembayaran` are separate
capabilities, and a manager may not verify a payment they recorded themselves (403,
`verifikasi_catatan_sendiri`); the owner is exempt — in a small kos the owner is often
the only pair of hands.

Revoking a manager downgrades the account to `penghuni` and deletes all its tokens —
access is revoked, not just the capabilities; no rows are deleted. Audit payloads for
manager changes carry capabilities only, never the person's name or email (PDP).

## 3. Billing rules (the core value)

| Rule | Statement | Test points |
|---|---|---|
| R-01 Prorata | First month = rate × days-staying / days-in-month, half-up, move-in day counts, full month = exactly full rate, no exit proration | 15 Oct → 17/31; 31 Oct → 1/31; 28 Feb → 1/28; day 1 ≠ rate−1 |
| R-02 One invoice per contract+period | Unique **partial** index (cancelled rows free the period); second attempt → 409; double-click proof | parallel requests race test |
| R-03 Penalty | grace 7, then 1%/day of frozen principal, cap 30%; cap hit exactly at late day 37; computed on read; instalments never lower the basis; waivable with reason (owner only) | day 8 → 15.000; day 30 → 345.000; day 37 & 365 → 450.000 (principal 1.500.000) |
| R-04 Arrears aging | not-yet-due / 0–30 / 31–60 / >60, keys `belum_jatuh_tempo` / `0_30` / `31_60` / `lebih_60` (constant keys, labels may change); lunas and dibatalkan never count; sebagian always counts; all four groups always returned | boundary 30/31, 60/61 |
| R-05 Policy completeness | Publishing refused (422 naming the missing dimension) until rent unit, due date and penalty shape are set | publish with empty policy |
| R-06 Rates never retroactive | Rate history append-only + invoice freezes rate, components and penalty parameters as snapshots | bill Oct, change Nov rate, Oct unchanged |
| R-07 Isolation & audit | Tenant queries filtered at the source (other's data → 404, never 403); every status change audit-logged; audit append-only at DB level | cross-access attempt |
| R-08 Billing cycle | One global switch (tanggal_1 / anniversary); publish day 1–28 only delays; cycle dates clamped to end of month; duplicate check per month; switching pattern mid-month never double-bills | 15 Mar anniversary → 15 Mar invoice |

Money is whole rupiah (`numeric(14,0)`), integer arithmetic, never floats.

## 4. Contracts & scheduled work

A contract whose move-in date has arrived becomes active by itself, daily at 00:05
Asia/Jakarta — **before** the 00:10 publishing run, so a tenant who moves in on the 1st
is billed that month, not the next. Daily publishing at 00:10 skips cycles whose publish
day hasn't arrived, recording the reason. Daily backup at 02:00. Ending a contract is
owner/manager work (`kelola_penghuni`), never the tenant's; an ended contract cuts the
tenant off from portal data that depends on an active contract.

Posting a rate on a new contract is allowed **only for the owner** when the room has no
rate yet — otherwise a manager could set a rate without a proposal, approval or trace
(422 `tarif_perlu_pemilik`).

## 5. Payments, verification, online payment

`belum_bayar` → (`sebagian`) → `lunas`; `dibatalkan` by the owner with a reason (row stays,
period re-billable). Status is always derived from `SUM(payments)`; `total_final` frozen
once at `lunas`, unfrozen if a reversal cancels the payoff. Overpayment rejected 422.
`sisa` in responses = max(0, total − paid).

Payments are append-only (DB trigger). A correction is a negative reversing row pointing
at the original, reversible once (pembalik, `verifikasi_pembayaran`, reason required).
Cash payments require received-by; the payment date may never be in the future relative
to system "today" (which honours demo date shift).

**Verification is a note, never a money change:** `{ terima | tolak + reason }` recorded
on the payment, one row per check, the latest wins; `verifikasi_terakhir: null` means not
yet inspected, not rejected.

**Online payment:** a tenant asks for a gateway link against their own invoice (404 for
anyone else's, R-07); one pending transaction per invoice (partial index, repeat presses
return the same link); the amount asked is frozen in the transaction — denda may grow
afterwards without rejecting the payment. Money is recorded only when the gateway's
webhook (SHA512 `hash_equals`-checked) reports `settlement`, or `capture` with
`fraud_status = accept`. Every validly-signed notification is answered 200 (Midtrans
retries forever on non-2xx); a bad signature gets 401 without a word. Webhook payments
are recorded with source `gateway_webhook` and no human recorder.

## 6. Manager proposals (usulan)

Managers with `ubah_tarif` may propose changes to tariffs, cost components or policy —
three types, a closed list. Posting as the owner applies the change immediately (201,
`meta.diajukan = false`) with a normal audit row; posting as a manager creates a
`usulan_perubahan` row (202, `meta.diajukan = true`). Only the owner approves or rejects
(`peran:pemilik`, not a capability — approval cannot be delegated). Rejection requires a
reason. Proposals expire after **7 days**, computed at read time (no cron): "waiting"
means `status = menunggu AND kedaluwarsa_pada >= now()`. A manager sees only their own
proposals; the owner sees all. If approving collides with an existing row for that date
(23505), the answer is 409 and the proposal stays waiting — a failed application is not
a rejection. Each flow writes two audit rows: the proposal, and the applied change.

## 7. Tenant portal

Own invoices (with running penalty), own payment history, the active pay-into accounts
(bank/QRIS, with the QRIS image), house rules, room facilities, active kos wifi
credentials (only while the contract runs; CCTV/RFID never), damage reports with up to
3 photos (≤ 5 MB, JPG/PNG/WEBP, stored as DB bytes served through time-limited signed
routes; the reporter, the owner and managers see them — `GET /laporan-kerusakan` is
open to both roles, resolving it is `kelola_kamar` work). `kamar_id` for a report comes
from the tenant's active contract, never from the request body — a tenant cannot flip
someone else's room to repair. Reporting flips the room to `perbaikan`; repairing rooms
still bill in full.

Consent gate (PDP) before first use of the portal; tenant may view and delete own personal
data (anonymises identity, keeps money records intact and auditable).

## 8. Notifications & accounts

In-app notification rows written in the same transaction; emails sent after the response
is ready — email failure logs a warning, never fails the request. Each account can turn
each channel (in-app, email) off for itself. Activation and password reset use one-time
tokens (SHA-256 stored, never logged); account creation never involves an initial
password — activation links only, resendable. Login rate limits count failures only.
Max 3 sessions per account; password change kills all other tokens.

## 9. What Huni deliberately does not do

No accounting, no attendance, no utility sub-metering (rent is all-in), no gateway admin
console (refunds and reconciliation stay in the gateway's own dashboard — Huni only
creates payment links and records webhook settlements), no native mobile app (PWA), no
WhatsApp notifications, no multi-kos, no deposits — the system does not collect, record
or return deposits; a kos that charges one records it outside the system. A column that
stores a number with no consequence is worse than no column, because it makes people
believe the money is being tracked.
