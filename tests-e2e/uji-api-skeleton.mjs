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

// 7. Kamar (PR #3) — gerbang, bentuk resource, audit, duplikat.
let tokenKamar
{
  const masuk = await minta('POST', '/api/login', {
    body: { email: 'pemilik@kos.test', password: 'password' },
  })
  tokenKamar = masuk.isi?.data?.token

  const tanpa = await minta('GET', '/api/kamar')
  periksa('kamar tanpa token 401', tanpa.status === 401, `status=${tanpa.status}`)

  const daftar = await minta('GET', '/api/kamar', { token: tokenKamar })
  periksa('kamar index 200', daftar.status === 200, `status=${daftar.status}`)
  periksa('kamar index array', Array.isArray(daftar.isi?.data))
  const contoh = daftar.isi?.data?.[0]
  if (contoh) {
    const kunci = ['id', 'nomor', 'tipe', 'status_huni', 'catatan', 'penghuni', 'tarif_terakhir', 'fasilitas', 'laporan_terbuka']
    const hilang = kunci.filter((k) => !(k in contoh))
    periksa('kamar resource kunci lengkap', hilang.length === 0, `hilang: ${hilang.join(',')}`)
  }

  const nomorBaru = 'SMOKE' + Math.floor(Math.random() * 900000)
  const buat = await minta('POST', '/api/kamar', {
    token: tokenKamar,
    body: { nomor: nomorBaru, tipe: 'Standar' },
  })
  periksa('kamar buat 201', buat.status === 201, `status=${buat.status} isi=${JSON.stringify(buat.isi)}`)
  periksa('kamar buat status kosong', buat.isi?.data?.status_huni === 'kosong')

  const dup = await minta('POST', '/api/kamar', {
    token: tokenKamar,
    body: { nomor: nomorBaru },
  })
  periksa('kamar duplikat 422', dup.status === 422, `status=${dup.status}`)
  periksa('kamar duplikat pesan', dup.isi?.message === 'Nomor kamar sudah dipakai.')

  const ubah = await minta('PUT', `/api/kamar/${buat.isi?.data?.id}`, {
    token: tokenKamar,
    body: { nomor: nomorBaru, catatan: 'uji smoke' },
  })
  periksa('kamar ubah 200', ubah.status === 200, `status=${ubah.status} isi=${JSON.stringify(ubah.isi)}`)
  periksa('kamar ubah catatan', ubah.isi?.data?.catatan === 'uji smoke')

  const tarif = await minta('GET', `/api/kamar/${buat.isi?.data?.id}/tarif-berlaku`, { token: tokenKamar })
  periksa('kamar tarif-berlaku 200', tarif.status === 200, `status=${tarif.status}`)
  periksa('kamar tarif-berlaku null tanpa tarif', tarif.isi?.data === null, JSON.stringify(tarif.isi))

  const penghuni = await minta('POST', '/api/login', {
    body: { email: 'penghuni@kos.test', password: 'password' },
  })
  const tolak = await minta('GET', '/api/kamar', { token: penghuni.isi?.data?.token })
  periksa('kamar penghuni 403', tolak.status === 403, `status=${tolak.status}`)
  periksa(
    'kamar penghuni pesan peran',
    tolak.isi?.message === 'Peran Anda tidak berhak mengakses sumber daya ini.',
  )
}

// 8. Fasilitas (PR #4) — CRUD + sync + gerbang.
{
  const nama = 'SMKF' + Math.floor(Math.random() * 900000)
  const daftar = await minta('GET', '/api/fasilitas', { token: tokenKamar })
  periksa('fasilitas index 200', daftar.status === 200, `status=${daftar.status}`)
  const buat = await minta('POST', '/api/fasilitas', { token: tokenKamar, body: { nama, urutan: 2 } })
  periksa('fasilitas buat 201', buat.status === 201, `status=${buat.status} isi=${JSON.stringify(buat.isi)}`)
  const dup = await minta('POST', '/api/fasilitas', { token: tokenKamar, body: { nama } })
  periksa('fasilitas duplikat 422', dup.status === 422, `status=${dup.status}`)
  periksa('fasilitas duplikat pesan', dup.isi?.message === 'Fasilitas dengan nama ini sudah ada.')

  const kamarBaru = 'SMKK' + Math.floor(Math.random() * 900000)
  const buatKamar = await minta('POST', '/api/kamar', { token: tokenKamar, body: { nomor: kamarBaru } })
  const kid = buatKamar.isi?.data?.id
  const fid = buat.isi?.data?.id
  const pasang = await minta('PUT', `/api/kamar/${kid}/fasilitas`, {
    token: tokenKamar,
    body: { fasilitas: [fid] },
  })
  periksa('fasilitas pasang 200', pasang.status === 200, `status=${pasang.status} isi=${JSON.stringify(pasang.isi)}`)
  periksa('fasilitas pasang tercatat', pasang.isi?.data?.fasilitas?.some((f) => f.id === fid))
  const lepas = await minta('PUT', `/api/kamar/${kid}/fasilitas`, {
    token: tokenKamar,
    body: { fasilitas: [] },
  })
  periksa('fasilitas lepas semua 200', lepas.status === 200 && lepas.isi?.data?.fasilitas?.length === 0)
  const takDikenal = await minta('PUT', `/api/kamar/${kid}/fasilitas`, {
    token: tokenKamar,
    body: { fasilitas: [999999] },
  })
  periksa('fasilitas id tak dikenal 422', takDikenal.status === 422, `status=${takDikenal.status}`)
  const hapus = await minta('DELETE', `/api/fasilitas/${fid}`, { token: tokenKamar })
  periksa('fasilitas hapus 200', hapus.status === 200, `status=${hapus.status}`)
}

// 9. Laporan kerusakan (PR #4) — lapor → kamar perbaikan → selesai → pulih.
{
  const kamarBaru = 'SMKR' + Math.floor(Math.random() * 900000)
  const buatKamar = await minta('POST', '/api/kamar', { token: tokenKamar, body: { nomor: kamarBaru } })
  const kid = buatKamar.isi?.data?.id

  // multipart sederhana (tanpa foto)
  const batas = '----batassmoke'
  const isi = `--${batas}\r\ncontent-disposition: form-data; name="kamar_id"\r\n\r\n${kid}\r\n--${batas}\r\ncontent-disposition: form-data; name="deskripsi"\r\n\r\nkeran bocor parah\r\n--${batas}--\r\n`
  const lapor = await fetch(`${API}/api/laporan-kerusakan`, {
    method: 'POST',
    headers: { authorization: `Bearer ${tokenKamar}`, 'content-type': `multipart/form-data; boundary=${batas}` },
    body: isi,
  })
  const laporIsi = await lapor.json().catch(() => null)
  periksa('kerusakan lapor 201', lapor.status === 201, `status=${lapor.status} isi=${JSON.stringify(laporIsi)}`)
  const lid = laporIsi?.data?.id

  const kamar = await minta('GET', `/api/kamar/${kid}`, { token: tokenKamar })
  periksa('kamar jadi perbaikan', kamar.isi?.data?.status_huni === 'perbaikan', JSON.stringify(kamar.isi?.data?.status_huni))

  const ganda = await fetch(`${API}/api/laporan-kerusakan`, {
    method: 'POST',
    headers: { authorization: `Bearer ${tokenKamar}`, 'content-type': `multipart/form-data; boundary=${batas}` },
    body: `--${batas}\r\ncontent-disposition: form-data; name="kamar_id"\r\n\r\n${kid}\r\n--${batas}\r\ncontent-disposition: form-data; name="deskripsi"\r\n\r\nmasih bocor\r\n--${batas}--\r\n`,
  })
  const gandaIsi = await ganda.json().catch(() => null)
  periksa('kerusakan ganda 422', ganda.status === 422, `status=${ganda.status}`)
  periksa('kerusakan ganda pesan', (gandaIsi?.message || '').includes('sudah punya laporan'))

  const selesai = await minta('POST', `/api/laporan-kerusakan/${lid}/selesai`, { token: tokenKamar })
  periksa('kerusakan selesai 200', selesai.status === 200, `status=${selesai.status}`)
  const pulih = await minta('GET', `/api/kamar/${kid}`, { token: tokenKamar })
  periksa('kamar pulih kosong', pulih.isi?.data?.status_huni === 'kosong', JSON.stringify(pulih.isi?.data?.status_huni))

  const daftar = await minta('GET', '/api/laporan-kerusakan?status=terbuka', { token: tokenKamar })
  periksa('kerusakan index 200', daftar.status === 200, `status=${daftar.status}`)

  // Lampiran: tanpa signature 403, dengan signature salah 403.
  const tanpaSig = await minta('GET', '/api/lampiran-kerusakan/1')
  periksa('lampiran tanpa sig 403', tanpaSig.status === 403, `status=${tanpaSig.status}`)
  const sigSalah = await minta('GET', '/api/lampiran-kerusakan/1?exp=99999999999&sig=deadbeef')
  periksa('lampiran sig salah 403', sigSalah.status === 403, `status=${sigSalah.status}`)

  // Penghuni tanpa kontrak: 422 jelas (seed tidak punya kontrak).
  const masukPenghuni = await minta('POST', '/api/login', {
    body: { email: 'penghuni@kos.test', password: 'password' },
  })
  const laporPenghuni = await fetch(`${API}/api/penghuni/laporan-kerusakan`, {
    method: 'POST',
    headers: {
      authorization: `Bearer ${masukPenghuni.isi?.data?.token}`,
      'content-type': `multipart/form-data; boundary=${batas}`,
    },
    body: `--${batas}\r\ncontent-disposition: form-data; name="deskripsi"\r\n\r\nlampu mati sendiri\r\n--${batas}--\r\n`,
  })
  const laporPenghuniIsi = await laporPenghuni.json().catch(() => null)
  periksa('penghuni tanpa kontrak 422', laporPenghuni.status === 422, `status=${laporPenghuni.status}`)
  periksa(
    'penghuni tanpa kontrak pesan',
    (laporPenghuniIsi?.message || '').includes('kontrak'),
    JSON.stringify(laporPenghuniIsi?.message),
  )
}

// 10. Money path (PR #5) — tarif dual-path, kebijakan meta, komponen, usulan.
{
  // Token pemilik dari blok 6 sudah dimatikan logout — login ulang.
  const masukLagi = await minta('POST', '/api/login', {
    body: { email: 'pemilik@kos.test', password: 'password' },
  })
  const tokenBaru = masukLagi.isi?.data?.token
  const masukPengelola = await minta('POST', '/api/login', {
    body: { email: 'pengelola@kos.test', password: 'password' },
  })
  const tokenPengelola = masukPengelola.isi?.data?.token
  const acak = Math.floor(Math.random() * 900000)
  const kamarBaru = 'SMTAR' + acak
  const buatKamar = await minta('POST', '/api/kamar', { token: tokenBaru, body: { nomor: kamarBaru } })
  const kid = buatKamar.isi?.data?.id
  const dari = `2034-01-${String(1 + (acak % 27)).padStart(2, '0')}`

  // Pemilik menetapkan tarif: 201 + meta.diajukan=false.
  const tetap = await minta('POST', '/api/tarif', {
    token: tokenBaru,
    body: { kamar_id: kid, nilai: 750000, berlaku_dari: dari },
  })
  periksa('tarif pemilik 201', tetap.status === 201, `status=${tetap.status} isi=${JSON.stringify(tetap.isi)}`)
  periksa('tarif pemilik diajukan false', tetap.isi?.meta?.diajukan === false)

  // Duplikat tanggal: 422 pesan Laravel.
  const dup = await minta('POST', '/api/tarif', {
    token: tokenBaru,
    body: { kamar_id: kid, nilai: 800000, berlaku_dari: dari },
  })
  periksa('tarif duplikat 422', dup.status === 422, `status=${dup.status}`)
  periksa('tarif duplikat pesan', dup.isi?.message === 'Kamar ini sudah punya tarif yang berlaku dari tanggal tersebut.')

  // Pengelola mengusulkan: 202, tarif belum berubah (riwayat tetap 1).
  const usul = await minta('POST', '/api/tarif', {
    token: tokenPengelola,
    body: { kamar_id: kid, nilai: 900000, berlaku_dari: '2035-02-01' },
  })
  periksa('tarif pengelola 202', usul.status === 202, `status=${usul.status} isi=${JSON.stringify(usul.isi)}`)
  periksa('tarif pengelola diajukan true', usul.isi?.meta?.diajukan === true)
  const usulanId = usul.isi?.data?.id

  const riwayat1 = await minta('GET', `/api/tarif?kamar_id=${kid}`, { token: tokenBaru })
  periksa('tarif riwayat masih 1', riwayat1.isi?.data?.length === 1, JSON.stringify(riwayat1.isi?.data?.length))

  // Pemilik menyetujui → baris tertulis (2) + status disetujui.
  const setujui = await minta('POST', `/api/usulan/${usulanId}/setujui`, { token: tokenBaru })
  periksa('usulan setujui 200', setujui.status === 200, `status=${setujui.status} isi=${JSON.stringify(setujui.isi)}`)
  periksa('usulan setujui status', setujui.isi?.data?.status === 'disetujui')
  const riwayat2 = await minta('GET', `/api/tarif?kamar_id=${kid}`, { token: tokenBaru })
  periksa('tarif riwayat jadi 2', riwayat2.isi?.data?.length === 2)

  // Setujui ulang: 409.
  const ulang = await minta('POST', `/api/usulan/${usulanId}/setujui`, { token: tokenBaru })
  periksa('usulan setujui ulang 409', ulang.status === 409, `status=${ulang.status}`)

  // Kebijakan: meta lengkap + boleh_menetapkan.
  const kebijakan = await minta('GET', '/api/kebijakan', { token: tokenBaru })
  periksa('kebijakan 200', kebijakan.status === 200, `status=${kebijakan.status}`)
  const metaKunci = ['berlaku_pada', 'berlaku', 'kurang', 'lengkap', 'tipe', 'pilihan', 'kolom', 'label_tipe', 'tipe_global', 'tipe_teks', 'maks_teks', 'boleh_menetapkan']
  const kurangMeta = metaKunci.filter((k) => !(k in (kebijakan.isi?.meta || {})))
  periksa('kebijakan meta kunci lengkap', kurangMeta.length === 0, `kurang: ${kurangMeta.join(',')}`)

  // Pratinjau denda: angka dari Kalkulator (kebijakan seed R-03: 1%/hari,
  // tenggang 7, plafon 30%).
  const prat = await minta('GET', '/api/kebijakan/pratinjau-denda?pokok=1000000&hari_terlambat=10', { token: tokenBaru })
  periksa('pratinjau 200', prat.status === 200, `status=${prat.status} isi=${JSON.stringify(prat.isi)}`)
  periksa('pratinjau hari_denda 3', prat.isi?.data?.hari_denda === 3, JSON.stringify(prat.isi?.data))

  // Komponen: pemilik 201; pengelola 202; daftar hanya yang ditetapkan.
  const komponen = await minta('POST', '/api/komponen-biaya', {
    token: tokenBaru,
    body: { nama: `Keamanan ${acak}`, nilai: 25000, berlaku_dari: '2036-01-01' },
  })
  periksa('komponen pemilik 201', komponen.status === 201, `status=${komponen.status} isi=${JSON.stringify(komponen.isi)}`)
  const komponenUsul = await minta('POST', '/api/komponen-biaya', {
    token: tokenPengelola,
    body: { nama: `Internet ${acak}`, nilai: 50000, berlaku_dari: '2036-01-01' },
  })
  periksa('komponen pengelola 202', komponenUsul.status === 202, `status=${komponenUsul.status}`)

  // Antrean usulan: pengelola hanya melihat miliknya.
  const antrean = await minta('GET', '/api/usulan', { token: tokenPengelola })
  periksa('usulan antrean 200', antrean.status === 200, `status=${antrean.status}`)
  periksa('usulan antrean milik sendiri', (antrean.isi?.data || []).every((u) => u?.diajukan_oleh?.nama === 'Sari Pengelola'))
}

// 11. Penghuni & kontrak (PR #6) — akun lahir bareng penghuni, tarif dari riwayat.
{
  // Login baru — token blok 10 tidak berbagi scope dengan blok ini.
  const masuk = await minta('POST', '/api/login', {
    body: { email: 'pemilik@kos.test', password: 'password' },
  })
  const token = masuk.isi?.data?.token
  const acak = Math.floor(Math.random() * 900000)
  const email = `uji${acak}@huni.test`
  const kamarBaru = 'SMPK' + acak
  const buatKamar = await minta('POST', '/api/kamar', { token, body: { nomor: kamarBaru } })
  const kid = buatKamar.isi?.data?.id

  // Buat penghuni: 201 + meta.tautan_aktivasi_terkirim false (email D9 deferred).
  const buat = await minta('POST', '/api/penghuni', {
    token,
    body: { nama: `Uji Penghuni ${acak}`, email, no_hp: '0812' },
  })
  periksa('penghuni buat 201', buat.status === 201, `status=${buat.status} isi=${JSON.stringify(buat.isi)}`)
  periksa('penghuni buat meta terkirim false', buat.isi?.meta?.tautan_aktivasi_terkirim === false)
  const pid = buat.isi?.data?.id

  // Email dipakai: 422 pesan Laravel.
  const dup = await minta('POST', '/api/penghuni', {
    token: token,
    body: { nama: 'Dupe', email: 'pemilik@kos.test' },
  })
  periksa('penghuni email dipakai 422', dup.status === 422, `status=${dup.status}`)
  periksa('penghuni email dipakai pesan', dup.isi?.message === 'Email sudah dipakai akun lain.')

  // Ubah nama: 200 + sudah_aktif false.
  const ubah = await minta('PUT', `/api/penghuni/${pid}`, {
    token: token,
    body: { nama: `Uji Penghuni Baru ${acak}`, email, no_hp: '0813' },
  })
  periksa('penghuni ubah 200', ubah.status === 200, `status=${ubah.status} isi=${JSON.stringify(ubah.isi)}`)
  periksa('penghuni ubah sudah_aktif false', ubah.isi?.data?.sudah_aktif === false)

  // Kontrak tanpa tarif: 422.
  const tanpa = await minta('POST', '/api/kontrak', {
    token: token,
    body: { kamar_id: kid, penghuni_id: pid, tgl_masuk: '2027-03-01' },
  })
  periksa('kontrak tanpa tarif 422', tanpa.status === 422, `status=${tanpa.status}`)
  periksa('kontrak tanpa tarif pesan', tanpa.isi?.message === 'Tarif kamar belum ditetapkan. Isi tarif pada formulir, atau atur tarif kamar lebih dulu.')

  // Kontrak + tarif (pemilik): 201, tarif_awal dari angka itu.
  const kontrak = await minta('POST', '/api/kontrak', {
    token: token,
    body: { kamar_id: kid, penghuni_id: pid, tgl_masuk: '2027-03-01', tarif: 1500000 },
  })
  periksa('kontrak buat 201', kontrak.status === 201, `status=${kontrak.status} isi=${JSON.stringify(kontrak.isi)}`)
  periksa('kontrak tarif_awal', kontrak.isi?.data?.tarif_awal === 1500000)
  const kidKontrak = kontrak.isi?.data?.id

  // Kontrak kedua kamar sama: 422.
  const lagi = await minta('POST', '/api/kontrak', {
    token: token,
    body: { kamar_id: kid, penghuni_id: pid, tgl_masuk: '2027-04-01', tarif: 1500000 },
  })
  periksa('kontrak dobel 422', lagi.status === 422, `status=${lagi.status}`)
  periksa('kontrak dobel pesan', lagi.isi?.message === 'Kamar ini sudah punya kontrak aktif atau sudah dipesan. Pilih kamar lain, atau akhiri kontrak yang ada.')

  // Daftar kontrak memuat baris baru.
  const daftar = await minta('GET', '/api/kontrak', { token: token })
  periksa('kontrak daftar 200', daftar.status === 200)
  periksa('kontrak daftar memuat', (daftar.isi?.data || []).some((k) => k?.id === kidKontrak))

  // Akhiri: 200 + kamar kembali kosong.
  const akhiri = await minta('POST', `/api/kontrak/${kidKontrak}/akhiri`, { token: token })
  periksa('kontrak akhiri 200', akhiri.status === 200, `status=${akhiri.status} isi=${JSON.stringify(akhiri.isi)}`)
  periksa('kontrak akhiri status', akhiri.isi?.data?.status === 'selesai')

  const kamarSetelah = await minta('GET', `/api/kamar/${kid}`, { token: token })
  periksa('kamar pulih kosong', kamarSetelah.isi?.data?.status_huni === 'kosong', JSON.stringify(kamarSetelah.isi?.data?.status_huni))

  // Akhiri ulang: 422.
  const ulang = await minta('POST', `/api/kontrak/${kidKontrak}/akhiri`, { token: token })
  periksa('kontrak akhiri ulang 422', ulang.status === 422, `status=${ulang.status}`)

  // Detail penghuni: 200 + bentuk lengkap.
  const detail = await minta('GET', `/api/penghuni/${pid}`, { token: token })
  periksa('penghuni detail 200', detail.status === 200, `status=${detail.status}`)
  periksa('penghuni detail nama', detail.isi?.data?.nama === `Uji Penghuni Baru ${acak}`)
}

if (gagal > 0) {
  console.error(`\n${gagal} pemeriksaan gagal.`)
  process.exit(1)
}
console.log('\nSemua pemeriksaan lolos.')
