// Dalga: programınızın içine gömülen güncelleyici (Node.js ve Electron'un ana işlemi).
//
// Bu dosyayı ve dalga.dll'i (Linux: libdalga.so, macOS: libdalga.dylib) programınıza ekleyin.
// npm paketi ya da derleme gerekmez.
//
//     const dalga = require('./dalga');
//     dalga.baslat('programim', 'https://guncelle.ornek.com', 'ACIK_ANAHTAR');
//     const metin = dalga.bildirim();     // bir kez dolu döner; kullanıcıya gösterin
//     dalga.paylasim(false);              // ayarlardaki paylaşım düğmesi
//     dalga.durum();                      // { durum: 'iniyor', inen, toplam, ... }
//     if (dalga.hazir() && dalga.yenidenBaslat()) app.quit();   // kapanınca kurulur, yeniden açılır
//
// Electron: kütüphane .asar arşivinin içinden yüklenemez. electron-builder kullanıyorsanız
// "extraResources": ["dalga.dll"] yazın.
'use strict';
const fs = require('fs');
const path = require('path');

const AD = { win32: 'dalga.dll', darwin: 'libdalga.dylib' }[process.platform] || 'libdalga.so';
let cagir = null;

function yukle() {
  for (const klasor of [process.resourcesPath, __dirname, path.dirname(process.execPath)]) {
    const yol = klasor && path.join(klasor, AD);
    if (!yol || /\.asar[\\/]/.test(yol) || !fs.existsSync(yol)) continue;
    const m = { exports: {} };
    process.dlopen(m, yol);
    return m.exports;
  }
  return null;
}

/** Programın en başında çağırın. Kurulmayı bekleyen sürüm varsa kurar ve programı yeniden açar. */
exports.baslat = (uygulama, sunucu, anahtar, klasor) => {
  if (process.defaultApp) return false; // "electron ." ile geliştirme
  cagir = cagir || yukle();
  if (!cagir) return false;
  // Electron programının klasörü .exe'nin olduğu yer, Node programınınki ana dosyanın.
  const ana = process.versions.electron ? process.execPath : path.resolve(process.argv[1] || '.');
  if (cagir('baslat', uygulama, sunucu, anahtar, path.resolve(klasor || path.dirname(ana))) === undefined) return false;
  process.once('exit', exports.kapat);
  return true;
};

exports.durum = () => (cagir ? JSON.parse(cagir('durum')) : { durum: 'kapali', hata: AD + ' bulunamadı', inen: 0, toplam: 0 });

/** Kullanıcıya göstermeniz gereken paylaşım bilgisi; her kurulumda bir kez dolu, sonra null. */
exports.bildirim = () => (cagir && cagir('bildirim')) || null;

/** Kapatınca başkalarına yükleme hemen durur; güncellemeler yine gelir. */
exports.paylasim = (acik) => { if (cagir) cagir('paylasim', acik ? '1' : '0'); };

/** KiB/sn; 0 sınırsız. */
exports.yuklemeSiniri = (kib) => { if (cagir) cagir('yukleme_siniri', String(Math.max(0, Math.floor(kib)))); };

exports.hazir = () => !!cagir && cagir('hazir') !== undefined;

/** true dönerse programı kapatın; güncelleme kurulur ve program yeniden açılır. */
exports.yenidenBaslat = () => !!cagir && cagir('yeniden_baslat') !== undefined;

/** Program kapanırken kendiliğinden çağrılır. */
exports.kapat = () => { if (cagir) cagir('kapat'); };
