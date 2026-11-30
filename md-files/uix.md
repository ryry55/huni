# UI/UX Guide

Design rules for the Huni web app (moved as-is from the Laravel original's
`DESIGN.md` — the rewrite changes the API, not the product's face).
Last updated: 2026-12-01 · What it does: `functional.md` · How it is built: `technical.md`

## 1. Principles

1. **A ledger, not a catalogue.** The frame is all ink and grey. Colour appears only
   where it carries meaning: green = paid, amber = needs action, red = late, one blue = data.
2. **One primary action per screen** — a single solid ink button; everything else is outlined.
3. **Same shell everywhere:** header, sidebar, content, footer. Sidebar 256px, three fixed rows.
4. **Bahasa Indonesia first**, short and matter-of-fact.
5. **Accessible and mobile-friendly** by default (WCAG AA contrast, 44px touch targets,
   focus rings that stay visible).

## 2. Colors

| Token | Hex | Use |
|---|---|---|
| `--bg` | `#f8f8f8` | Page field |
| `--permukaan` | `#ffffff` | Panels, cards, sidebar, header |
| `--permukaan-turun` | `#f2f2f2` | Secondary-button hover, neutral blocks |
| `--aktif` | `#ececec` | Active nav item, neutral pill |
| `--garis` | `#e6e6e6` | Structural borders, table header underline |
| `--garis-lemah` | `#f0f0f0` | Row separators |
| `--kendali` | `#d4d4d4` | Input and secondary-button frames |
| `--teks` | `#0a0a0a` | All primary text |
| `--teks-lemah` | `#6b6b6b` | Labels, secondary text (5.3:1 on white) |
| `--aksen` | `#141414` | The one primary button per screen; hover `--aksen-tua` `#2a2a2a` |
| `--sukses` / `--sukses-lemah` | `#2e7d32` / `#dcfae5` | Lunas |
| `--peredam` / `--peredam-lemah` | `#92400e` / `#fffbeb` | Belum bayar / sebagian (amber: needs action, not damage) |
| `--bahaya` / `--bahaya-lemah` | `#c4242a` / `#ffedea` | Late / destructive |
| `--grafik` | `#1d5fbf` | The one data colour (progress bars) |

**The Achromatic Chrome Rule:** if a framework element is coloured, the colour must be
carrying state — never brand decoration.
**The Colour Earns Its Place Rule:** no colour without one of the four meanings.
Eleven green pills in one table make colour stop meaning anything.

## 3. Typography

Geist (self-hosted, `/font/geist.woff2`) for text; **Geist Mono** (`/font/geist-mono.woff2`)
for every rupiah amount. `font-variant-numeric: tabular-nums` on `body` — the Tabular
Money Rule: money columns must line up on every row, every day.

Scale moves in measured steps: 12 (label/table header) / 13 (title, money) / 14 (body) /
16 (headline) / 24 (display, one per page). Table headers are sentence case, never
spaced capitals. Status pills show "Belum bayar", not "BELUM BAYAR".

## 4. Layout & density

Content width 1100px (wide pages 1240px), padding `32px 32px 56px`, block gap 16px.
Tables: header 38px, rows 44px, cell padding `10px 12px`. Flat at rest — no
box-shadow on cards or buttons; the one shadow (`0 8px 24px rgba(10,10,10,0.12)`)
belongs to the floating notification panel only. Corners: 8px panels, 6px controls,
999px pills.

Breakpoints: 900px (sidebar becomes a drawer), 620px (4+-column tables fold into
cards via `v-kartu-tabel`), `(pointer: coarse)` 44px targets. Action columns are
`position: sticky; right: 0` with a blurred background — actions stay visible when
tables scroll.

## 5. Components

- **Buttons:** 36px, radius 6px. Primary = ink fill, one per screen. Secondary
  (`.halus`) white + border. Danger (`.bahaya`) only for cancel/delete/reject.
  Compact (`.mungil`) 28px for in-row actions, 44px touch area via `::after`.
- **Status pills:** 22px, sentence case, normal states render as plain text — only
  exceptions get a tint. Keep the `.lencana-status` class name (eight test scripts
  select it; class names are not design).
- **Inputs:** white, 1px `--kendali`, 36px, focus = `--teks` border + 3px ring.
  Errors via `aria-invalid` + a text message — never colour alone.
- **Money:** right-aligned `.kanan` cells, Geist Mono, no animation ever delays
  a number appearing.
- **Screens that refuse an action must say why** and what to do next.

## 6. Do / Don't

**Do:** one ink button per screen; tabular money; sentence-case headers; state as
text first; visible focus; reasons on refusal screens; Geist Mono for every amount.

**Don't:** brand colour on chrome; spaced capitals; green tint on every finished
status; shadows at rest; gradients or halo glows; animated amounts; hiding numbers
behind decoration; replacing tables with cards on wide screens.
