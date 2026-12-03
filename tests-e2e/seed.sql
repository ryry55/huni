--
-- PostgreSQL database dump
--


-- Dumped from database version 16.16
-- Dumped by pg_dump version 16.16

-- Gerbang keamanan (temuan audit #5): berkas ini menanam akun bersandi publik
-- dan mematikan trigger audit, jadi HANYA boleh untuk database uji.
DO $$
BEGIN
  IF current_database() !~ '(test|demo|e2e)' THEN
    RAISE EXCEPTION 'seed.sql hanya untuk database uji; database ini: %', current_database();
  END IF;
END
$$;

SET statement_timeout = 0;
SET lock_timeout = 0;
SET idle_in_transaction_session_timeout = 0;
SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;
SELECT pg_catalog.set_config('search_path', '', false);
SET check_function_bodies = false;
SET xmloption = content;
SET client_min_messages = warning;
SET row_security = off;

--
-- Data for Name: kebijakan_kos; Type: TABLE DATA; Schema: public; Owner: -
--

SET SESSION AUTHORIZATION DEFAULT;

ALTER TABLE public.kebijakan_kos DISABLE TRIGGER ALL;

COPY public.kebijakan_kos (id, kamar_id, tipe, nilai, persen, plafon_persen, masa_tenggang, nominal, tanggal, berlaku_dari, dibuat_pada) FROM stdin;
2	\N	satuan_sewa	bulanan	\N	\N	\N	\N	\N	2026-01-01	2026-11-22 23:39:36+07
3	\N	jatuh_tempo	tanggal_masuk	\N	\N	\N	\N	\N	2026-01-01	2026-11-22 23:39:37+07
4	\N	denda	persen_harian	1.00	30.00	7	\N	\N	2026-01-01	2026-11-22 23:39:37+07
\.


ALTER TABLE public.kebijakan_kos ENABLE TRIGGER ALL;

--
-- Data for Name: users; Type: TABLE DATA; Schema: public; Owner: -
--

ALTER TABLE public.users DISABLE TRIGGER ALL;

COPY public.users (id, name, email, email_verified_at, password, remember_token, created_at, updated_at, peran, penghuni_id, pemilik_id, wajib_ganti_sandi) FROM stdin;
4	Siti Rahayu	siti@contoh.test	\N	$2y$12$ZjYRTaJh6hYSrerwXSDQ1u8KOrNFMQxATFLHjZvPbja3adt/nfkbu	\N	2026-11-22 23:39:40	2026-11-22 23:39:40	penghuni	2	\N	f
5	Agus Prasetyo	agus@contoh.test	\N	$2y$12$juP5jqxXvlHZxqIhZxwkD.jUgMHBi3d.UzfqosdqgXp9S3SkFGNF2	\N	2026-11-22 23:39:41	2026-11-22 23:39:41	penghuni	3	\N	f
1	Yukie Wirapratama Agusti	pemilik@kos.test	2026-11-27 03:03:37	$2y$12$PO7xVZtfU1LSCqL/zjzGPuuOr8LflSgOG9hV2/Wx0ElX1ZK8mlvc.	\N	2026-11-22 23:39:27	2026-11-27 03:03:37	pemilik	\N	\N	f
2	Budi Santoso	penghuni@kos.test	2026-11-27 03:03:37	$2y$12$JyZ8mYCH/dhEmAepEhwkXu2LIbotRV0wQAE285S2u0MlfguT3b46W	\N	2026-11-22 23:39:27	2026-11-27 03:03:37	penghuni	1	\N	f
3	Sari Pengelola	pengelola@kos.test	2026-11-27 03:03:37	$2y$12$j9M8LT842wp9NAoDzg3hBOE.wZMgh9Ijy/IdWLsJRRR3rodsBHppO	\N	2026-11-22 23:39:28	2026-11-27 03:03:37	pengelola	\N	1	f
\.


ALTER TABLE public.users ENABLE TRIGGER ALL;

--
-- Data for Name: penghuni; Type: TABLE DATA; Schema: public; Owner: -
--
-- Baris users seed merujuk penghuni_id 1/2/3 — tanpa baris ini, penghuni
-- uji baru mendapat id 1/2/3 dan menabrak akun seed (users_email_unique).
ALTER TABLE public.penghuni DISABLE TRIGGER ALL;

COPY public.penghuni (id, nama, no_hp, created_at, updated_at, email) FROM stdin;
1	Budi Santoso	\N	2026-11-22 23:39:27	2026-11-27 03:03:37	penghuni@kos.test
2	Siti Rahayu	\N	2026-11-22 23:39:40	2026-11-22 23:39:40	siti@contoh.test
3	Agus Prasetyo	\N	2026-11-22 23:39:41	2026-11-22 23:39:41	agus@contoh.test
\.


ALTER TABLE public.penghuni ENABLE TRIGGER ALL;

--
-- Data for Name: pengelola_kewenangan; Type: TABLE DATA; Schema: public; Owner: -
--

ALTER TABLE public.pengelola_kewenangan DISABLE TRIGGER ALL;

COPY public.pengelola_kewenangan (id, user_id, wewenang) FROM stdin;
1	3	catat_pembayaran
2	3	kelola_kamar
3	3	kelola_penghuni
4	3	terbitkan_tagihan
5	3	ubah_tarif
6	3	ubah_kebijakan
\.


ALTER TABLE public.pengelola_kewenangan ENABLE TRIGGER ALL;

--
-- Data for Name: persetujuan_pdp; Type: TABLE DATA; Schema: public; Owner: -
--

ALTER TABLE public.persetujuan_pdp DISABLE TRIGGER ALL;

COPY public.persetujuan_pdp (id, user_id, versi, disetujui_pada, ip) FROM stdin;
1	1	1.0	2026-11-22 23:39:28+07	\N
2	2	1.0	2026-11-22 23:39:28+07	\N
3	3	1.0	2026-11-22 23:39:28+07	\N
\.


ALTER TABLE public.persetujuan_pdp ENABLE TRIGGER ALL;

--
-- Name: kebijakan_kos_id_seq; Type: SEQUENCE SET; Schema: public; Owner: -
--

SELECT pg_catalog.setval('public.kebijakan_kos_id_seq', 4, true);


--
-- Name: pengelola_kewenangan_id_seq; Type: SEQUENCE SET; Schema: public; Owner: -
--

SELECT pg_catalog.setval('public.pengelola_kewenangan_id_seq', 6, true);


--
-- Name: persetujuan_pdp_id_seq; Type: SEQUENCE SET; Schema: public; Owner: -
--

SELECT pg_catalog.setval('public.persetujuan_pdp_id_seq', 3, true);


--
-- Name: users_id_seq; Type: SEQUENCE SET; Schema: public; Owner: -
--

SELECT pg_catalog.setval('public.users_id_seq', 5, true);


--
-- PostgreSQL database dump complete
--



-- Fasilitas & aturan dasar (seeder Laravel; suite E2E mengharapkan 6 fasilitas
-- dan 4 aturan). Tabel ini tidak ikut dump aslinya, jadi ditulis di sini.
INSERT INTO public.fasilitas (id, nama, ikon, urutan, created_at, updated_at) VALUES
  (1, 'WiFi', 'wifi', 1, '2026-01-01 00:00:00', '2026-01-01 00:00:00'),
  (2, 'AC', 'ac', 2, '2026-01-01 00:00:00', '2026-01-01 00:00:00'),
  (3, 'Kamar mandi dalam', 'kamar-mandi', 3, '2026-01-01 00:00:00', '2026-01-01 00:00:00'),
  (4, 'Kasur', 'kasur', 4, '2026-01-01 00:00:00', '2026-01-01 00:00:00'),
  (5, 'Lemari', 'lemari', 5, '2026-01-01 00:00:00', '2026-01-01 00:00:00'),
  (6, 'Listrik', 'listrik', 6, '2026-01-01 00:00:00', '2026-01-01 00:00:00');

INSERT INTO public.aturan_kos (id, judul, isi, kategori, sanksi, aktif, urutan, created_at, updated_at) VALUES
  (1, 'Jam tamu', 'Tamu hanya boleh berkunjung antara pukul 08.00 dan 21.00.', 'umum', 'Tamu di luar jam akan diminta pulang.', true, 1, '2026-01-01 00:00:00', '2026-01-01 00:00:00'),
  (2, 'Dilarang merokok', 'Merokok hanya di area terbuka yang ditentukan pengelola.', 'umum', 'Denda Rp 50.000 per pelanggaran.', true, 2, '2026-01-01 00:00:00', '2026-01-01 00:00:00'),
  (3, 'Kebersihan', 'Penghuni menjaga kebersihan kamar dan area bersama.', 'umum', NULL, true, 3, '2026-01-01 00:00:00', '2026-01-01 00:00:00'),
  (4, 'Pembayaran sewa', 'Sewa dibayar paling lambat pada tanggal jatuh tempo.', 'administrasi', 'Denda keterlambatan sesuai kebijakan kos.', true, 4, '2026-01-01 00:00:00', '2026-01-01 00:00:00');

SELECT setval('public.fasilitas_id_seq', COALESCE((SELECT MAX(id) FROM public.fasilitas), 1));
SELECT setval('public.aturan_kos_id_seq', COALESCE((SELECT MAX(id) FROM public.aturan_kos), 1));

-- Sequences must follow the seeded ids, or the next INSERT collides.
SELECT setval('public.users_id_seq', COALESCE((SELECT MAX(id) FROM public.users), 1));
SELECT setval('public.kebijakan_kos_id_seq', COALESCE((SELECT MAX(id) FROM public.kebijakan_kos), 1));
SELECT setval('public.pengelola_kewenangan_id_seq', COALESCE((SELECT MAX(id) FROM public.pengelola_kewenangan), 1));
SELECT setval('public.persetujuan_pdp_id_seq', COALESCE((SELECT MAX(id) FROM public.persetujuan_pdp), 1));
SELECT setval('public.penghuni_id_seq', COALESCE((SELECT MAX(id) FROM public.penghuni), 1));

