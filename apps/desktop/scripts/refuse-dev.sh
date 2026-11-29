#!/usr/bin/env bash
# beforeDevCommand of tauri.conf.json: stops a development run that would use the
# identifier of the released app (and so its data folder, settings and login item).
# tauri.debug.conf.json replaces this command, so `npm run dev:app` is not stopped.
echo "Refusing to start: this run would use the released app's identifier" >&2
echo "(io.github.lorenzotricaricoo.trama) and so its data folder and settings." >&2
echo "Use 'npm run dev:app' (Trama Dev, its own identifier) instead." >&2
exit 1
