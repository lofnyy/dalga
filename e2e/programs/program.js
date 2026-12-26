const fs = require('fs');
const path = require('path');
const swarmpatch = require('./swarmpatch');

const read = (name) => fs.readFileSync(path.join(__dirname, name), 'utf8').trim();
const write = (s) => fs.appendFileSync(path.join(__dirname, 'log.txt'), s + '\n');

const [server, key] = read('config.txt').split(' ');
const version = read('version.txt');
const running = swarmpatch.start(process.argv[2], server, key);
write(`version ${version} running ${+running} notice ${+(swarmpatch.notice() !== null)}`);
const end = Date.now() + 40000;
const check = () => {
  if (swarmpatch.ready() && swarmpatch.restart()) return write('restart');
  if (Date.now() < end) setTimeout(check, 100);
};
if (version === '1') check();
