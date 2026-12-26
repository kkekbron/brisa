// Prueba el ahorro de memoria: pestañas del mismo sitio en un proceso, ventana minimizada y descargas grandes que no se acumulan.
// Uso: node test/memoria.test.mjs
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
import { spawn, execFileSync } from 'node:child_process';

const exe = process.env.BRISA_EXE || path.resolve(import.meta.dirname, '../programa/brisa.exe');
const perfil = fs.mkdtempSync(path.join(os.tmpdir(), 'brisa-mem-'));
const cdp = 20000 + Math.floor(Math.random() * 20000);
const trozo = Buffer.alloc(4e6, 7);
const servidor = http.createServer((q, r) => {
  const datos = q.url.startsWith('/datos');
  r.writeHead(200, { 'content-type': datos ? 'video/mp4' : 'text/html', 'cache-control': 'no-store' });
  r.end(datos ? trozo : `<title>${q.url}</title><input id=i><script>n=0;setInterval(()=>n++,50)</script>`);
});
await new Promise((s) => servidor.listen(0, '127.0.0.1', s));
const A = `http://a.test:${servidor.address().port}`;
const dormir = (ms) => new Promise((x) => setTimeout(x, ms));
const esperar = async (f, que, ms = 8000) => {
  for (const fin = Date.now() + ms; ;) {
    if (await Promise.resolve().then(f).catch(() => null)) return;
    if (Date.now() > fin) throw new Error('No ocurrió: ' + que);
    await dormir(60);
  }
};
const paginas = async () => (await (await fetch(`http://127.0.0.1:${cdp}/json`)).json()).filter((x) => x.type === 'page');
async function evaluar(inicio, expression) {
  const t = (await paginas()).find((x) => x.url.startsWith(inicio));
  if (!t) throw new Error('no hay página ' + inicio);
  const ws = new WebSocket(t.webSocketDebuggerUrl);
  await new Promise((s, n) => { ws.onopen = s; ws.onerror = n; });
  const r = await new Promise((s) => { ws.onmessage = (m) => s(JSON.parse(m.data)); ws.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate', params: { expression, awaitPromise: true, returnByValue: true, userGesture: true } })); });
  ws.close();
  if (r.result?.exceptionDetails) throw new Error(r.result.exceptionDetails.exception?.description);
  return r.result.result.value;
}
const ui = (js) => evaluar('https://brisa.interfaz/', js);
const abrirPagina = async (r) => { await ui(`void pedir('ir','${A}${r}')`); await esperar(async () => { const e = await ui('S'); const p = e.pestanas.find((x) => x.id === e.activa); return !p.cargando && p.titulo === r && (await evaluar(A + r, 'n')) > 3; }, r); return (await ui('S')).activa; };
const duerme = async (id) => (await ui('S')).pestanas.find((p) => p.id === id).dormida;
const corre = async (r) => { const n = await evaluar(A + r, 'n'); await dormir(600); return (await evaluar(A + r, 'n')) > n + 3; };
/** Procesos de página de esta copia: cuántos son y cuántos MB usan. */
const procesos = () => execFileSync('powershell', ['-NoProfile', '-Command', `$t=Get-CimInstance Win32_Process;$m=@($t|?{$_.ParentProcessId -eq ${app.pid} -and $_.Name -eq 'msedgewebview2.exe'}|% ProcessId);$p=@($t|?{$m -contains $_.ParentProcessId -and $_.CommandLine -like '*--type=renderer*'});"$($p.Count) $([int](($p|Measure PrivatePageCount -Sum).Sum/1MB))"`]).toString().trim().split(' ').map(Number);

let malas = 0;
const prueba = async (n, f) => { try { await f(); console.log('ok   ', n); } catch (e) { malas++; console.log('FALLA', n, '\n     ', e.message); } };
const app = spawn(exe, [], { stdio: 'inherit', env: { ...process.env, BRISA_SUENO: '5', BRISA_PERFIL: perfil, BRISA_ARGS: `--remote-debugging-port=${cdp} --host-resolver-rules="MAP *.test 127.0.0.1"` } });
await esperar(() => ui('Boolean(S)&&typeof pedir==="function"'), 'interfaz', 15000);

await prueba('no retiene lo que descarga una página', async () => {
  await abrirPagina('/uno');
  const [, antes] = procesos();
  await evaluar(A + '/uno', '(async()=>{for(let i=0;i<60;i++)await(await fetch("/datos"+i)).arrayBuffer()})()');
  await esperar(() => procesos()[1] - antes < 80, 'soltar los 240 MB descargados', 15000);
});
let uno, dos;
await prueba('dormir una pestaña no congela a otra del mismo sitio', async () => {
  uno = (await ui('S')).activa;
  await evaluar(A + '/uno', 'document.getElementById("i").value="a medias"');
  await ui('void pedir("nueva")');
  await dormir(300);
  dos = await abrirPagina('/dos');
  assert.equal(procesos()[0], 2, 'la interfaz y un solo proceso para las dos pestañas');
  await esperar(() => duerme(uno), 'dormir', 15000);
  assert.ok(await corre('/dos'), 'la pestaña a la vista sigue corriendo');
  await ui(`void pedir("activar", ${uno})`);
  await esperar(() => corre('/uno'), 'despertar');
  assert.equal(await evaluar(A + '/uno', 'document.getElementById("i").value'), 'a medias');
});
await prueba('minimizada se duerme y al volver sigue igual', async () => {
  await ui('void pedir("ventana","minimizar")');
  await esperar(async () => (await evaluar(A + '/uno', 'document.visibilityState')) === 'hidden', 'ocultar');
  await esperar(() => duerme(uno), 'dormir minimizada', 15000);
  await ui('void pedir("ventana","maximizar")');
  await esperar(async () => (await evaluar(A + '/uno', 'document.visibilityState')) === 'visible' && !(await duerme(uno)), 'volver');
  assert.ok(await corre('/uno'));
  assert.equal(await evaluar(A + '/uno', 'document.getElementById("i").value'), 'a medias');
});
await ui('void pedir("ventana","cerrar")').catch(() => {});
await esperar(() => app.exitCode === 0, 'cierre').catch((e) => { malas++; console.log('FALLA', e.message); app.kill(); });
servidor.closeAllConnections();
for (let i = 0; i < 20; i++) try { fs.rmSync(perfil, { recursive: true, force: true }); break; } catch { await dormir(250); }
console.log(malas ? `${malas} con falla` : 'Todo bien');
process.exit(malas ? 1 : 0);
