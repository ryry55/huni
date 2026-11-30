# Requirement

What the owner of Huni asks for. Numbered asks, owner's voice, collected over time.
Last updated: 2026-12-01 · What it does: `functional.md` · How it is built: `technical.md` · Look and feel: `uix.md`

Derived from the Laravel original's `SPEC.md` (22 Oct 2026, final) — every ask below was
already shipped there and must reach parity in the Rust rewrite. The owner may edit,
add, or drop points at any time; each change flows into the specs and a `task.md`.

This revision (1 Dec 2026) closes the gaps found in review: manager proposals, payment
verification, online payment, contracts starting by themselves, backups, per-account
notification channels, pay-into accounts in the tenant portal, the setup checklist, and
ending contracts explicitly — all inherited behavior of the Laravel original, now written down.

## 1. Two roles, one kos

1. One owner account: sees and manages everything — rooms, tenants, contracts, rates,
   kos policy, billing, payments, arrears, reports.
2. Tenant accounts (one per tenant, created by the owner, no self-registration):
   see only their own invoices and payment history. Change nothing.
3. A manager role (`pengelola`) may exist with per-capability permissions
   (manage rooms, tenants, tariffs, policy, billing...). The owner cannot delegate
   granting permissions.
4. A manager may propose tariff and policy changes; only the owner applies them, by
   approving or rejecting each proposal.

## 2. Master data

5. Rooms: number (unique), type, occupancy status, notes.
6. Tenants: name, unique email, phone. Email is required — every tenant must be able to log in.
7. Contracts: room ↔ tenant, move-in date, move-out date (nullable), status (active/finished).
   One active contract per room. Ending a contract is owner/manager work, never the tenant's.
   Rate shown on the contract is informational; the source of
   truth for billing is the rate history.
8. Rate history per room (`tarif_sewa`): value + effective-from date. Never edited or deleted —
   a correction is a new row. The rate used for a period is the latest row effective at or before
   the period start.
9. Extra cost components (`komponen_biaya`): name, value, unit, effective-from, optional room
   (NULL = whole kos). Also append-only; stopping a component = a new row valued 0.
10. Kos policy (`kebijakan_kos`): one row per dimension — rent unit (monthly/weekly/daily),
    due date rule (move-in day / fixed day / end of month), penalty shape (daily %, monthly %,
    fixed amount, none) with grace period and cap, billing cycle pattern (`tanggal_1` /
    `anniversary`), publish day (1–28), kos name (free text 1–60). Append-only, one global
    switch per dimension (no per-room policy).
11. Bank/QRIS accounts (`rekening`): transfer or QRIS, name, number, holder, active flag,
    order. Editable (unlike rates) — every change is fully audit-logged.
12. Room facilities and house rules: editable lists shown to tenants.
13. Shared device credentials (`perangkat`): wifi/CCTV/RFID, encrypted password, owner and
    managers see all; tenants see only the kos wifi password, only while their contract runs.

## 3. Billing

14. Publish one invoice for a contract+period manually; the amount = prorated first-month rent
    (move-in day counts, half-up rounding, full month = full rate, no exit proration) plus
    extra cost components, each as its own line.
15. Never two live invoices for the same contract+period (409 on the second attempt, enforced
    by a unique index, not by an app check — double-click must not create two rows).
16. Bulk publish for all active contracts: 201 if any published, 409 if none because duplicates,
    200 if none because not due yet, 422 if no active contracts. One room without a rate must
    not block a whole month for everyone.
17. Billing cycle pattern is one global switch: default `tanggal_1`, or `anniversary` (cycles
    start on move-in day, clamped to end of month). Publish day (1–28) can only delay
    publishing, never move it earlier.
18. Invoices freeze what they were built from: rate, components, penalty parameters — changing
    rates later never changes an old invoice. Cancelled invoices stay as rows (never hard
    deleted); a cancelled period can be billed again.
19. A contract whose move-in date has arrived becomes active by itself, daily, before that
    day's publishing runs — a tenant who moves in on the 1st gets their first invoice that
    month, not the next.
20. Bulk publish runs daily by cron; a cycle whose publish day hasn't arrived is skipped with
    the reason recorded. Manual publishing earlier is the owner's call.

## 4. Payments & penalty

21. Record payments against an invoice: method (cash/transfer/QRIS/gateway) required, received-by
    required for cash, overpayment rejected (422). Payment rows are append-only; a correction is
    a negative reversing row pointing at the original (reversible once).
22. Recorded payments can be inspected: a manager with the verification permission notes
    accept or reject (reason required on reject) — a note on the payment, never a money change.
    A manager may not verify a payment they recorded themselves; the owner may, because in a
    small kos the owner is often the only pair of hands.
23. A tenant can pay online: ask for a gateway payment link against their own invoice (one
    pending transaction per invoice; the amount asked is frozen in it). Money is recorded only
    when the gateway's signed webhook says settlement; a bad signature is rejected without a
    word, and every validly-signed notification is acknowledged.
24. Late penalty: starts day 8 after due date (7-day grace), 1%/day of the frozen principal,
    capped at 30% of principal — cap reached exactly on late day 37. Computed on read, never
    stored stale. Paying in instalments never lowers the cap basis. A penalty can be waived by
    the owner with a required reason.
25. Invoice status derived from `SUM(payments)`: `belum_bayar` → `sebagian` → `lunas`; the final
    total is frozen once when it becomes `lunas`. Overdue invoices keep accruing until fully paid.
26. Arrears (unpaid + past due) grouped by age: not yet due / 0–30 / 31–60 / >60 days.
    `sebagian` counts as arrears. All four groups always returned, fixed order, keys stable.

## 5. Tenant portal & notifications

27. Tenant portal: own invoices with running penalty, own payment history, the active accounts
    to pay into (bank/QRIS, with the QRIS image), house rules, room
    facilities, shared wifi credentials, damage reports with photos (JPG/PNG/WEBP ≤ 5 MB,
    ≤ 3 photos, stored in DB not files, visible only to reporter and owner/managers).
28. Damage reports flip the room to `perbaikan` (repair); repairing rooms still get billed in
    full; finishing a report is owner/manager work.
29. In-app notifications for new invoices and status changes; email (activation, password
    reset, invoice notifications) through SMTP; email failure never fails the request. Each
    account can turn each channel (in-app, email) off for itself.
30. Password flows: owner-created accounts start with no password (activation link, one-time
    token, SHA-256 stored), forced reset possible, login rate-limited (5/min per email+IP,
    20/h per email, failures only).
31. Personal data compliance: consent gate before first use, tenant can view and delete own
    personal data (deletion anonymises but keeps the money records intact).

## 6. Reports & operations

32. Owner dashboards: receivables summary, income recap (filter month/metode), expense-style
    breakdown by component, arrears by age group with export (CSV).
33. Demo mode: an `X-Simulasi-Tanggal` header shifts "today" for penalty/aging demos — active
    only when demo mode is on; the response announces whether it was used.
34. Everything audited: creation, status change, payment, parameter/rate changes — actor,
    action, entity, ids, old/new values. Audit log is append-only at the database level
    (triggers), read-only endpoint, no write endpoint. No secret ever appears in it.
35. The app backs the data up daily by itself (02:00 Asia/Jakarta, the quietest hour,
    inherited from the Laravel original) — and not onto a disk that evaporates on restart,
    which was the old version's flaw.
36. One kos per installation (multi-kos rejected): each screen, permission and test stays single.
37. Public endpoints know nothing: kos name via `/identitas-kos` (name on the door is not a
    secret), health check. Everything else requires a token.
38. Until setup is complete, the app tells the owner what is still missing and which comes
    first — a checklist, not one rejection at a time.
