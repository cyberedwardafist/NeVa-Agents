// Pintasan mode Standby: petunjuk kecil untuk model, lanjutannya diambil dari ucapan pengguna.
export const DEFAULTS = [
  { say: 'telfon', guide: 'Buka WhatsApp Desktop dan cari kontak yang disebut. Sebutkan nama kontak yang ditemukan, tanyakan “panggil?”, dan tekan tombol panggilan hanya setelah pengguna menjawab ya. Video call hanya bila diminta.' },
  { say: 'kirim wa', guide: 'Buka WhatsApp, cari kontak yang disebut, ketik pesannya. Kirim hanya setelah pengguna bilang kirim.' },
  { say: 'buka youtube', guide: 'Buka youtube.com di peramban. Bila ada lanjutan, cari itu lalu putar hasil pertama yang cocok.' },
  { say: 'chat wa', guide: 'Buka WhatsApp Desktop, buka obrolan kontak yang disebut, baca pesan terakhirnya, lalu bantu balas. Kirim hanya setelah pengguna bilang kirim.' },
  { say: 'balas wa', guide: 'Di obrolan WhatsApp yang terbuka, ketik balasan sesuai ucapan. Kirim hanya setelah pengguna bilang kirim.' },
  { say: 'video call', guide: 'Di WhatsApp Desktop, cari kontak yang disebut, sebutkan namanya, dan mulai video call hanya setelah pengguna menjawab ya.' },
  { say: 'angkat', guide: 'Amati layar, tekan tombol terima pada panggilan masuk.' },
  { say: 'tolak telepon', guide: 'Amati layar, tekan tombol tolak pada panggilan masuk.' },
  { say: 'tutup telepon', guide: 'Amati layar, tekan tombol akhiri panggilan.' },
  { say: 'matikan mik telepon', guide: 'Amati layar, tekan tombol bisukan di jendela panggilan.' },
  { say: 'kirim pesan, kirim chat, chat ke, pesan ke, bilang ke', guide: 'Pesan: pakai aplikasi yang disebut (bila tidak disebut, WhatsApp). Pastikan penerimanya benar, ketik isi pesan, bacakan singkat, dan kirim hanya setelah pengguna bilang kirim.' },
  { say: 'kirim email, email ke', guide: 'Email: buka aplikasi atau situs email, isi penerima, subjek, dan isi. Kirim hanya setelah pengguna bilang kirim.' },
  { say: 'kirim file, kirim foto, kirim dokumen, lampirkan', guide: 'Lampiran: cari berkas yang disebut, sebutkan nama berkasnya, dan kirim hanya setelah pengguna bilang kirim.' },
  { say: 'balas', guide: 'Balasan: baca pesan terakhir di obrolan atau email yang terbuka, susun balasan sesuai ucapan, kirim hanya setelah pengguna bilang kirim.' },
  { say: 'putar', guide: 'Putar lagu yang disebut di aplikasi yang diminta (Spotify bila disebut): buka, cari judulnya, klik putar pada hasil pertama yang cocok.' },
  { say: 'mainkan', guide: 'Putar lagu yang disebut di aplikasi yang diminta (Spotify bila disebut): buka, cari judulnya, klik putar pada hasil pertama yang cocok.' },
  { say: 'jalankan repo', guide: 'Cari repo yang disebut di daftar repo NeVa, jalankan di ruang kerja terisolasi dengan cara yang tertulis di repo itu, lalu laporkan hasilnya.' },
];

// Tambahan: boleh ditempel pada perintah mana pun. `say` berisi satu atau beberapa sebutan, dipisah koma.
export const EXTRAS = [
  { say: 'loudspeaker, loadspeaker, load speaker, pengeras suara', guide: 'Setelah panggilan atau pemutaran berjalan, pastikan suara keluar lewat speaker laptop, bukan headset.' },
  { say: 'video call, pakai video', guide: 'Gunakan panggilan video.' },
  { say: 'bisukan mik, mik mati', guide: 'Setelah panggilan tersambung, bisukan mikrofon panggilan.' },
  { say: 'volume penuh, suara penuh', guide: 'Naikkan volume laptop sampai penuh.' },
  { say: 'layar penuh, fullscreen', guide: 'Tampilkan dalam layar penuh.' },
];

// Ini hanya catatan untuk model, bukan aturan kaku: cocok di mana saja dalam kalimat, dan ucapan pengguna tetap utama.
export function withShortcut(text, list, extras) {
  const clean = text.trim().replace(/^(hai |hey )?neva[, ]*/i, '').replace(/^tolong /i, '').replace(/[.!?]+$/, '');
  const low = ` ${clean.toLowerCase().replace(/[,;.!?]/g, ' ').replace(/\s+/g, ' ')} `;
  const match = (rows) => rows.filter((x) => x.say && x.guide && x.say.toLowerCase().split(',').some((w) => w.trim() && low.includes(` ${w.trim()} `))).map((x) => x.guide);
  const notes = match(list || DEFAULTS), also = match(extras || EXTRAS);
  if (!notes.length && !also.length) return null;
  return `${clean}\n\n[Catatan petunjuk, pakai hanya bila cocok; ucapan di atas yang utama.${notes.length ? ` ${notes.join(' ')}` : ''}${also.length ? ` Kerjakan juga, berurutan: ${also.join(' ')}` : ''}]`;
}
