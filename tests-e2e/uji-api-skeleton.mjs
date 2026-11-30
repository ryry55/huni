#!/usr/bin/env node
/**
 * API smoke for the walking skeleton (CI runs this instead of the CDP
 * scripts, which need a browser + SPA serving — wired in the E2E-parity PR).
 *
 * Needs: API running (PORT, default 8080), DB loaded with
 * api/migrations/0001_baseline.sql + tests-e2e/seed.sql.
 * Usage: API_URL=http://localhost:8080 node tests-e2e/uji-api-skeleton.mjs
 */

const API = process.env.API_URL || 'http://localhost:8080'
let gagal = 0

function periksa(nama, kondisi, detail = '') {
  if (kondisi) {
    console.log(`  ok  ${nama}`)
  } else {
    gagal++
    console.error(`GAGAL  ${nama}  ${detail}`)
  }
}

async function minta(metode, path, { token, body } = {}) {
  const res = await fetch(`${API}${path}`, {
    method: metode,
    headers: {
      ...(body ? { 'content-type': 'application/json' } : {}),
      ...(token ? { authorization: `Bearer ${token}` } : {}),
    },
    body: body ? JSON.stringify(body) : undefined,
  })
  let isi = null
  const teks = await res.text()
  if (teks) { try { isi = JSON.parse(teks) } catch { isi = { teks } } }
  return { status: res.status, isi }
}

// 1. Health — shape data.status/zona_waktu.
{
  const { status, isi } = await minta('GET', '/api/health')
  periksa('health 200', status === 200, `status=${status}`)
  periksa('health data.status=ok', isi?.data?.status === 'ok', JSON.stringify(isi))
  periksa('health zona_waktu Jakarta', isi?.data?.zona_waktu === 'Asia/Jakarta')
}

// 2. Identitas kos — public, name from policy.
{
  const { status, isi } = await minta('GET', '/api/identitas-kos')
  periksa('identitas 200', status === 200, `status=${status}`)
  periksa('identitas nama terisi', typeof isi?.data?.nama === 'string' && isi.data.nama.length > 0, JSON.stringify(isi))
}

// 3. Login pemilik — data.token + data.user + wewenang (8).
let tokenPemilik
{
  const { status, isi } = await minta('POST', '/api/login', {
    body: { email: 'pemilik@kos.test', password: 'password' },
  })
  periksa('login pemilik 200', status === 200, `status=${status} isi=${JSON.stringify(isi)}`)
  periksa('login pemilik peran', isi?.data?.user?.peran === 'pemilik')
  periksa('login pemilik wewenang 8', isi?.data?.user?.wewenang?.length === 8)
  tokenPemilik = isi?.data?.token
}

// 4. /me dengan token — data + meta gerbang.
{
  const { status, isi } = await minta('GET', '/api/me', { token: tokenPemilik })
  periksa('me 200', status === 200, `status=${status}`)
  periksa('me email', isi?.data?.email === 'pemilik@kos.test')
  periksa('me meta.versi_pdp', isi?.meta?.versi_pdp === '1.0')
  periksa('me meta.wajib_ganti_sandi boolean', typeof isi?.meta?.wajib_ganti_sandi === 'boolean')
}

// 5. Sandi salah — 401 + pesan Laravel.
{
  const { status, isi } = await minta('POST', '/api/login', {
    body: { email: 'pemilik@kos.test', password: 'salah-total' },
  })
  periksa('sandi salah 401', status === 401, `status=${status}`)
  periksa('sandi salah pesan', isi?.message === 'Email atau kata sandi salah.', JSON.stringify(isi))
}

// 6. Logout — token mati sesudahnya.
{
  const keluar = await minta('POST', '/api/logout', { token: tokenPemilik })
  periksa('logout 200', keluar.status === 200, `status=${keluar.status}`)
  const ulang = await minta('GET', '/api/me', { token: tokenPemilik })
  periksa('me setelah logout 401', ulang.status === 401, `status=${ulang.status}`)
}

if (gagal > 0) {
  console.error(`\n${gagal} pemeriksaan gagal.`)
  process.exit(1)
}
console.log('\nSemua pemeriksaan lolos.')
