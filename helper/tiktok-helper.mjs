// Helper TikTok untuk Meowzoo Chat. Dijalankan otomatis oleh aplikasi Rust.
// Pemakaian manual: node tiktok-helper.mjs <username> [eulerApiKey]
// Output: satu baris JSON per event di stdout.
import { TikTokLiveConnection, WebcastEvent } from 'tiktok-live-connector';
import readline from 'node:readline';

const username = (process.argv[2] || '').replace('@', '').trim();
const eulerKey = process.argv[3] || '';
// Cookie login TikTok (opsional, hanya untuk mengirim komentar)
const sessionId = (process.env.TIKTOK_SESSION_ID || '').trim();
const targetIdc = (process.env.TIKTOK_TARGET_IDC || '').trim();
const canSend = !!(sessionId && targetIdc && eulerKey);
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
    ...(canSend ? {
      authenticateWs: true,
      session: { cookie: { type: 'cookie', value: { sessionId, ttTargetIdc: targetIdc } } },
    } : {}),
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
  if (WebcastEvent.SUB_NOTIFY) conn.on(WebcastEvent.SUB_NOTIFY, d => out({ t: 'sub', name: nameOf(d.user) }));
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
