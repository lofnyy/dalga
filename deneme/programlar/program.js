const fs = require('fs');
const path = require('path');
const dalga = require('./dalga');

const oku = (ad) => fs.readFileSync(path.join(__dirname, ad), 'utf8').trim();
const yaz = (s) => fs.appendFileSync(path.join(__dirname, 'log.txt'), s + '\n');

const [adres, anahtar] = oku('ayar.txt').split(' ');
const surum = oku('surum.txt');
const acik = dalga.baslat(process.argv[2], adres, anahtar);
yaz(`surum ${surum} calisiyor ${+acik} bildirim ${+(dalga.bildirim() !== null)}`);
const son = Date.now() + 40000;
const bak = () => {
  if (dalga.hazir() && dalga.yenidenBaslat()) return yaz('yeniden baslat');
  if (Date.now() < son) setTimeout(bak, 100);
};
if (surum === '1') bak();
