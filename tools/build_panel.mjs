import { build } from 'vite';
import react from '@vitejs/plugin-react';
import tailwind from '@tailwindcss/vite';
import { readFile, writeFile } from 'node:fs/promises';
import { gzipSync } from 'node:zlib';

const bundle = await build({
  configFile: false, plugins: [react(), tailwind()], publicDir: false,
  define: { 'process.env.NODE_ENV': '"production"' },
  build: { write: false, lib: { entry: 'src/desktopPanel.tsx', name: 'Dia4Panel', formats: ['iife'] } },
});
const files = (Array.isArray(bundle) ? bundle[0] : bundle).output;
const js = files.find(file => file.type === 'chunk').code;
const css = files.find(file => file.fileName.endsWith('.css')).source;
const html = `<!DOCTYPE html><html lang="ko"><meta charset="utf-8"><meta name="color-scheme" content="dark">
<style>${css}
body{background:#0b1120!important;color-scheme:dark}
aside{width:100%;top:0!important;left:0!important;border-radius:0!important}
aside>div:first-child{justify-content:space-between}
select{max-width:245px}
</style><div id="root"></div><script>${js.replace(/<\/script/gi, '<\\/script')}</script></html>`;
const output = new URL('../src-tauri/resources/settings.html.gz', import.meta.url);
const bytes = gzipSync(html, { level: 9 });
if (!(await readFile(output).catch(() => Buffer.alloc(0))).equals(bytes)) await writeFile(output, bytes);
