// SwarmPatch: an updater that you embed in your program (Node.js and Electron's main process).
//
// Add this file and swarmpatch.dll (Linux: libswarmpatch.so, macOS: libswarmpatch.dylib) to your
// program. You don't need an npm package or a build step.
//
//     const swarmpatch = require('./swarmpatch');
//     swarmpatch.start('my-app', 'https://updates.example.com', 'PUBLIC_KEY');
//     const text = swarmpatch.notice();     // returned once; show it to the user
//     swarmpatch.setSharing(false);         // the sharing switch in your settings
//     swarmpatch.status();                  // { state: 'downloading', downloaded, total, ... }
//     if (swarmpatch.ready() && swarmpatch.restart()) app.quit();   // is updated and reopened
//
// Electron: the library can't be loaded from inside an .asar archive. With electron-builder, add
// "extraResources": ["swarmpatch.dll"].
'use strict';
const fs = require('fs');
const path = require('path');

const NAME = { win32: 'swarmpatch.dll', darwin: 'libswarmpatch.dylib' }[process.platform] || 'libswarmpatch.so';
let call = null;

function load() {
  for (const dir of [process.resourcesPath, __dirname, path.dirname(process.execPath)]) {
    const file = dir && path.join(dir, NAME);
    if (!file || /\.asar[\\/]/.test(file) || !fs.existsSync(file)) continue;
    const m = { exports: {} };
    process.dlopen(m, file);
    return m.exports;
  }
  return null;
}

/** Call this first. If a version is waiting to be installed, installs it and reopens the program. */
exports.start = (app, server, publicKey, dir) => {
  if (process.defaultApp) return false; // development with "electron ."
  call = call || load();
  if (!call) return false;
  // The folder of an Electron program is where its .exe is; that of a Node program is where its main file is.
  const main = process.versions.electron ? process.execPath : path.resolve(process.argv[1] || '.');
  if (call('start', app, server, publicKey, path.resolve(dir || path.dirname(main))) === undefined) return false;
  process.once('exit', exports.stop);
  return true;
};

exports.status = () => (call ? JSON.parse(call('status')) : { state: 'off', error: NAME + ' not found', downloaded: 0, total: 0 });

/** The sharing notice, which you have to show to the user; returned once per installation, then null. */
exports.notice = () => (call && call('notice')) || null;

/** Turning sharing off stops uploads immediately; updates still arrive. */
exports.setSharing = (on) => { if (call) call('set_sharing', on ? '1' : '0'); };

/** KiB/s; 0 means no limit. */
exports.setUploadLimit = (kib) => { if (call) call('set_upload_limit', String(Math.max(0, Math.floor(kib)))); };

exports.ready = () => !!call && call('ready') !== undefined;

/** If this returns true, close the program; it is updated and reopened. */
exports.restart = () => !!call && call('restart') !== undefined;

/** Called automatically when the program closes. */
exports.stop = () => { if (call) call('stop'); };
