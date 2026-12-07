// beforeDevCommand of tauri.conf.json: stops a development run that would use the
// identifier of the released app (and so its data folder, settings and login item).
// tauri.debug.conf.json replaces this command, so `npm run dev:app` is not stopped.
console.error(
  "Refusing to start: this run would use the released app's identifier\n" +
    '(io.github.lorenzotricaricoo.trama) and so its data folder and settings.\n' +
    "Use 'npm run dev:app' (Trama Dev, its own identifier) instead.",
);
process.exit(1);
