// Helper TikTok untuk Meowzoo Chat. Dijalankan otomatis oleh aplikasi Rust.
// Pemakaian manual: node tiktok-helper.mjs <username> [eulerApiKey]
// Output: satu baris JSON per event di stdout.
import { TikTokLiveConnection, WebcastEvent } from 'tiktok-live-connector';
import readline from 'node:readline';
import fs from 'node:fs';

// Catatan diagnosa ringan di helper/tiktok-log.txt (dibersihkan kalau > 200 KB)
const LOG = new URL('./tiktok-log.txt', import.meta.url);
function log(...a) {
  try {
    if (fs.existsSync(LOG) && fs.statSync(LOG).size > 200_000) fs.writeFileSync(LOG, '');
    fs.appendFileSync(LOG, `[${new Date().toLocaleString('id-ID')}] ${a.join(' ')}\n`);
  } catch {}
}
// Ringkas objek event: buang gambar/url, BigInt jadi teks
function dump(obj) {
  try {
    return JSON.stringify(obj, (k, v) => {
      if (typeof v === 'bigint') return v.toString();
      if (/image|url|avatar|picture|badge|background/i.test(k)) return undefined;
      if (v instanceof Uint8Array) return `<${v.length} byte>`;
      return v;
    }).slice(0, 3000);
  } catch (e) { return 'gagal dump: ' + e; }
}
// Semua jenis event mentah yang masuk (nama + jumlah), untuk melihat komentar lewat jalur lain
const rawTypes = {};
const counts = { chat: 0, emptyChat: 0, gift: 0, follow: 0, viewers: 0 };
setInterval(() => log('hitungan event:', JSON.stringify(counts), 'jenis mentah:', JSON.stringify(rawTypes)), 60_000).unref();

const username = (process.argv[2] || '').replace('@', '').trim();
const eulerKey = process.argv[3] || '';
// Cookie login TikTok (opsional, hanya untuk mengirim komentar)
const sessionId = (process.env.TIKTOK_SESSION_ID || '').trim();
const targetIdc = (process.env.TIKTOK_TARGET_IDC || '').trim();
const canSend = !!(sessionId && targetIdc && eulerKey);
const out = obj => process.stdout.write(JSON.stringify(obj) + '\n');
const status = (state, info = '') => { log('status', state, info); out({ t: 'status', state, info }); };
const nameOf = u => u?.nickname || u?.uniqueId || u?.displayId || 'Penonton';

if (!username) { status('error', 'Username kosong'); process.exit(1); }

let conn = null, retry = null;

function connect() {
  clearTimeout(retry);
  try { conn?.disconnect(); } catch {}
  status('connecting', `Menyambung ke @${username}...`);
  conn = new TikTokLiveConnection(username, {
    ...(eulerKey ? { signApiKey: eulerKey } : {}),
    ...(canSend ? {
      authenticateWs: true,
      session: { cookie: { type: 'cookie', value: { sessionId, ttTargetIdc: targetIdc } } },
    } : {}),
    processInitialData: false,
    enableExtendedGiftInfo: true,
  });

  conn.on(WebcastEvent.CHAT, d => {
    counts.chat++;
    // tiktok-live-connector 2.6+ memakai "content", versi lama "comment"
    let text = d.content || d.comment || '';
    // Simpan contoh data mentah untuk diagnosa (10 komentar pertama + yang kosong)
    if (counts.chat <= 10 || !text.trim()) log('chat-mentah', dump(d));
    // Komentar yang isinya hanya stiker/emote: comment kosong
    if (!text.trim()) {
      counts.emptyChat++;
      text = (d.emotes && d.emotes.length) ? '[stiker]' : '';
    }
    if (!text) return;
    out({
    t: 'chat', name: nameOf(d.user), text,
    mod: !!d.userIdentity?.isModeratorOfAnchor,
    host: !!d.userIdentity?.isAnchor,
    sub: !!d.userIdentity?.isSubscriberOfAnchor,
  });
  });
  conn.on(WebcastEvent.GIFT, d => {
    // Gift beruntun: kirim saat streak selesai saja
    const giftType = d.gift?.type ?? d.giftDetails?.giftType;
    if (giftType === 1 && !d.repeatEnd) return;
    counts.gift++;
    out({ t: 'gift', name: nameOf(d.user), gift: d.gift?.name || d.giftDetails?.giftName || d.extendedGiftInfo?.name || 'Gift', count: d.repeatCount || 1 });
  });
  conn.on(WebcastEvent.FOLLOW, d => { counts.follow++; out({ t: 'follow', name: nameOf(d.user) }); });
  if (WebcastEvent.SUB_NOTIFY) conn.on(WebcastEvent.SUB_NOTIFY, d => out({ t: 'sub', name: nameOf(d.user) }));
  conn.on(WebcastEvent.ROOM_USER, d => { counts.viewers++; const n = Number(d.total ?? d.viewerCount); if (Number.isFinite(n) && n >= 0) out({ t: 'viewers', count: n }); });
  conn.on('error', e => log('error:', String(e?.message || e)));
  conn.on('rawData', (type) => { rawTypes[type] = (rawTypes[type] || 0) + 1; });
  conn.on(WebcastEvent.STREAM_END, () => { status('off', 'Live TikTok berakhir'); retry = setTimeout(connect, 30000); });
  conn.on('disconnected', () => { status('error', 'Terputus, menyambung ulang 15 detik...'); clearTimeout(retry); retry = setTimeout(connect, 15000); });

  conn.connect()
    .then(state => {
      log('tersambung, roomId', state?.roomId, 'websocket:', String(conn?.isConnected), 'upgrade:', String(state?.upgradedToWebsocket ?? '?'));
      status('live', `Tersambung ke @${username}`);
    })
    .catch(e => {
      const offline = /offline/i.test(`${e?.constructor?.name} ${e?.message}`);
      status("error", `${offline ? `@${username} belum live` : String(e?.message || e).replace(/\.+$/, "")}. Coba lagi 20 detik...`);
      retry = setTimeout(connect, 20000);
    });
}

// Perintah dari aplikasi utama (satu baris JSON per perintah)
const rl = readline.createInterface({ input: process.stdin });
rl.on('line', async line => {
  let m; try { m = JSON.parse(line); } catch { return; }
  if (m.cmd !== 'send') return;
  if (!canSend) {
    out({ t: 'send_error', info: 'Untuk kirim ke TikTok, isi sessionid, tt-target-idc, dan Euler API key di Pengaturan' });
    return;
  }
  try {
    await conn.sendMessage(String(m.text || ''));
    out({ t: 'sent' });
  } catch (e) {
    out({ t: 'send_error', info: String(e?.message || e) });
  }
});
// Berhenti kalau aplikasi utama ditutup
rl.on('close', () => process.exit(0));
connect();
