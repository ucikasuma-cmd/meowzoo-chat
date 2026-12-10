// Helper TikTok untuk Meowzoo Chat. Dijalankan otomatis oleh aplikasi Rust.
// Pemakaian manual: node tiktok-helper.mjs <username> [eulerApiKey]
// Output: satu baris JSON per event di stdout.
import { TikTokLiveConnection, WebcastEvent } from 'tiktok-live-connector';

const username = (process.argv[2] || '').replace('@', '').trim();
const eulerKey = process.argv[3] || '';
const out = obj => process.stdout.write(JSON.stringify(obj) + '\n');
const status = (state, info = '') => out({ t: 'status', state, info });
const nameOf = u => u?.nickname || u?.uniqueId || 'Penonton';

if (!username) { status('error', 'Username kosong'); process.exit(1); }

let conn = null, retry = null;

function connect() {
  clearTimeout(retry);
  try { conn?.disconnect(); } catch {}
  status('connecting', `Menyambung ke @${username}...`);
  conn = new TikTokLiveConnection(username, {
    ...(eulerKey ? { signApiKey: eulerKey } : {}),
    processInitialData: false,
    enableExtendedGiftInfo: true,
  });

  conn.on(WebcastEvent.CHAT, d => out({
    t: 'chat', name: nameOf(d.user), text: d.comment || '',
    mod: !!d.userIdentity?.isModeratorOfAnchor,
    host: !!d.userIdentity?.isAnchor,
    sub: !!d.userIdentity?.isSubscriberOfAnchor,
  }));
  conn.on(WebcastEvent.GIFT, d => {
    // Gift beruntun: kirim saat streak selesai saja
    if (d.giftDetails?.giftType === 1 && !d.repeatEnd) return;
    out({ t: 'gift', name: nameOf(d.user), gift: d.giftDetails?.giftName || d.extendedGiftInfo?.name || 'Gift', count: d.repeatCount || 1 });
  });
  conn.on(WebcastEvent.FOLLOW, d => out({ t: 'follow', name: nameOf(d.user) }));
  conn.on(WebcastEvent.ROOM_USER, d => { if (d.viewerCount != null) out({ t: 'viewers', count: Number(d.viewerCount) }); });
  conn.on(WebcastEvent.STREAM_END, () => { status('off', 'Live TikTok berakhir'); retry = setTimeout(connect, 30000); });
  conn.on('disconnected', () => { status('error', 'Terputus, menyambung ulang 15 detik...'); clearTimeout(retry); retry = setTimeout(connect, 15000); });

  conn.connect()
    .then(state => status('live', `Tersambung ke @${username}`))
    .catch(e => {
      const offline = /offline/i.test(`${e?.constructor?.name} ${e?.message}`);
      status("error", `${offline ? `@${username} belum live` : String(e?.message || e).replace(/\.+$/, "")}. Coba lagi 20 detik...`);
      retry = setTimeout(connect, 20000);
    });
}

// Berhenti kalau aplikasi utama ditutup
process.stdin.on('end', () => process.exit(0));
process.stdin.resume();
connect();
