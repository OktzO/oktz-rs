# RPG Tier Variasi — Design

Tanggal: 2026-12-28. Basis: `main` v0.4.128 (`08be70c`). Dipilih user: desain A
(tier berjenjang) + fishing banyak varian ikan beremoji + ngojek banyak
provider/kelas.

## Masalah (hasil analisis)

- Adventure: 6 lokasi kosmetik, menang tetap 60%, koin rata 2–12 ribu.
- Fishing: bug peluang — tabel drop berhenti di 50, roll 51–99 jatuh ke
  default `DROPS[0]` (paus), jadi paus keluar ~51% dengan 2.000 EXP.
- Ngojek: 5 order seragam 20%, selalu berhasil, rata-rata ~20,5 ribu koin.
- Freelance: rata-rata ~45,6 ribu koin, 10x adventure; tanpa variasi project.

## Desain

Semua aktivitas memakai tabel berbobot + tier hasil, reuse helper existing
(`roll_percent`, `roll_incl`, `math_random`, `common::roll/random_index`,
`apply_exp`). Tanpa ubah skema database; stamina/cooldown/energi tetap.
Teks baru masuk `locales/{id,en}/plugins/rpg.json`.

### Adventure — 12 lokasi, tier hasil (roll persen)

| Tier | Peluang | Hasil |
|---|---|---|
| Jackpot peti naga | 5% | koin 30–75 ribu, EXP 2–4 ribu |
| Menang besar | 15% | koin 12–30 ribu, EXP 1–2,5 ribu |
| Menang biasa | 35% | koin 2–12 ribu, EXP 500–2.499 (existing) |
| Temuan/kabur selamat | 15% | koin 500–2 ribu, EXP 200–600, +1 item existing (herb/leather/mysterybox), HP utuh |
| Disergap | 30% | HP −10 s.d. −39 (existing), mati = EXP 50% (existing) |

### Fishing — 18 varian, bobot per-1000, qty menurut rarity

Biasa (qty 3–5): fish 🐟, tropical 🐠, shell 🐚, prawn 🦐.
Menengah (qty 2–4/2–3): crab 🦀, squid 🦑, jellyfish 🪼; trash 🗑️ qty 1–2.
Jarang (qty 1–2): puffer 🐡, octopus 🐙.
Langka (qty 1): lobster 🦞, coral 🪸, seascorpion 🦂, seal 🦭,
dolphin 🐬, shark 🦈, whale 🐳, bluewhale 🐋 (dua terakhir bobot 1/1000).
EXP per ekor × qty. Bonus peti kecil 15%: koin 3–10 ribu. Harga jual item baru
400–30.000 dan EXP per ekor dinaikkan supaya nerf paus terkompensasi
(EV fishing tetap di bawah job koin murni — ini aktivitas item/koleksi,
sekelas mining).
Item baru wajib terdaftar di `inventory.rs` (ITEMS+CATEGORIES),
`shop.rs` (SELLABLE), `sellall.rs` (SELL_PRICES) supaya bisa dijual/dilihat.
Harga jual item lama tidak diubah.

### Ngojek — 16 provider/kelas berbobot

GoRide/GrabBike/Maxim/inDrive (bike), GoFood/GrabFood/ShopeeFood,
GoSend/GrabExpress, GoMart/GrabMart, GoCar/GrabCar biasa,
GoCar Comfort, GrabCar Premium, GoCar Luxury (bobot 2, tarif 120–300 ribu).
Event: cancel 5% (kompensasi maks(2–5 ribu, 10% tarif min)), surge 8% (tarif ×2),
tips bertingkat 45/35/15/5% (0 / 1–6 ribu / 6–15 ribu / sultan 20–50 ribu).
Jarak ditampilkan.

### Freelance — 12 tipe project, tier hasil (roll persen)

Ghosting 12% (turun dari 20%), revisi dibayar 40–70% 15%,
lokal 15–55 ribu 42%, startup 55–120 ribu 14%,
dollar $5–14 12%, project sultan 150–300 ribu 5%.

## Non-goals

Tidak mengubah cooldown/stamina/energi, harga item lama, skema DB,
atau plugin RPG lain.
