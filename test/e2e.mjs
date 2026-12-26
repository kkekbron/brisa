// Prueba la app compilada desde fuera: servidores locales, perfil temporal y control por CDP.
// Uso: node test/e2e.mjs [argumentos extra del motor]
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';

const exe = process.env.BRISA_EXE || path.resolve(import.meta.dirname, '../programa/brisa.exe');
const perfil = fs.mkdtempSync(path.join(os.tmpdir(), 'brisa-rs-'));
const cdp = 20000 + Math.floor(Math.random() * 20000);
const vistas = [];
let puerto;
const servidor = http.createServer((q, r) => {
  vistas.push({ host: q.headers.host.split(':')[0], url: q.url, h: q.headers });
  r.writeHead(200, { 'content-type': 'text/html; charset=utf-8', 'set-cookie': q.headers.host.startsWith('b.') ? 'id=RASTRO; Path=/; SameSite=None; Secure' : 'c=1; Path=/' });
  if (q.url.startsWith('/pagina')) r.end(`<title>Página A</title><h1>hola</h1><img src="http://b.localhost:${puerto}/img"><iframe src="http://b.localhost:${puerto}/marco"></iframe><script src="http://sb.scorecardresearch.com:${puerto}/beacon.js"></script><a id=l target=_blank href="http://a.test:${puerto}/otra">x</a>`);
  else if (q.url === '/marco') r.end('<script>document.cookie="js=RASTRO; SameSite=None; Secure";fetch("/informe?"+encodeURIComponent(document.cookie))</script>');
  else r.end('<title>Otra</title>ok');
});
const dormir = (ms) => new Promise((x) => setTimeout(x, ms));
const esperar = async (f, que, ms = 5000) => {
  const fin = Date.now() + ms;
  for (;;) {
    const v = await Promise.resolve().then(f).catch(() => null);
    if (v) return v;
    if (Date.now() > fin) throw new Error('No ocurrió: ' + que);
    await dormir(40);
  }
};
const conexiones = new Map();
async function evaluar(filtro, expression, userGesture = true) {
  const t = (await (await fetch(`http://127.0.0.1:${cdp}/json`)).json()).find((x) => x.type === 'page' && filtro(x.url));
  if (!t) throw new Error('no hay página');
  let c = conexiones.get(t.id);
  if (!c) {
    const ws = new WebSocket(t.webSocketDebuggerUrl);
    await new Promise((s, n) => { ws.onopen = s; ws.onerror = n; });
    c = { ws, n: 0, p: new Map() };
    ws.onmessage = (m) => { const d = JSON.parse(m.data); c.p.get(d.id)?.(d); };
    conexiones.set(t.id, c);
  }
  const id = ++c.n;
  const r = await new Promise((s) => { c.p.set(id, s); c.ws.send(JSON.stringify({ id, method: 'Runtime.evaluate', params: { expression, userGesture, awaitPromise: true, returnByValue: true } })); });
  if (r.result?.exceptionDetails) throw new Error(r.result.exceptionDetails.exception?.description);
  return r.result.result.value;
}
const ui = (js) => evaluar((u) => u.startsWith('https://brisa.interfaz/'), js);
const pagina = (js, g) => evaluar((u) => u.startsWith(A), js, g);
const estado = () => ui('S');
const activa = async () => { const s = await estado(); return s.pestanas.find((p) => p.id === s.activa); };
const ir = (u) => ui(`pedir('ir', ${JSON.stringify(u)})`);
let malas = 0;
const prueba = async (n, f) => { try { await f(); console.log('ok   ', n); } catch (e) { malas++; console.log('FALLA', n, '\n     ', e.message.split('\n').slice(0, 6).join('\n      ')); } };
let proceso, sueno = '';
const abrir = () => {
  proceso = spawn(exe, [], { env: { ...process.env, BRISA_SUENO: sueno, BRISA_PERFIL: perfil, BRISA_ARGS: `--remote-debugging-port=${cdp} --host-resolver-rules="MAP *.test 127.0.0.1, MAP b.localhost 127.0.0.1, MAP *.scorecardresearch.com 127.0.0.1" ${process.argv.slice(2).join(' ')}` }, stdio: 'inherit' });
  proceso.on('exit', (c) => { proceso.codigo = c ?? 'señal'; });
};
const cerrar = async () => {
  await ui("void pedir('ventana', 'cerrar')");
  await esperar(() => proceso.codigo !== undefined, 'cierre');
  assert.equal(proceso.codigo, 0);
  conexiones.clear();
};

await new Promise((s) => servidor.listen(0, '127.0.0.1', s));
puerto = servidor.address().port;
const A = `http://a.test:${puerto}`;
const t0 = Date.now();
abrir();
await prueba('arranca con la página de inicio', async () => {
  await esperar(() => ui('!document.getElementById("inicio").hidden'), 'inicio', 15000);
  console.log('      interfaz lista en', Date.now() - t0, 'ms');
});
await prueba('navega, quita parámetros de rastreo y muestra el título', async () => {
  await ir(`${A}/pagina?utm_source=x&id=7&fbclid=z`);
  await esperar(async () => { const p = await activa(); return p.titulo === 'Página A' && !p.cargando; }, 'carga');
  assert.equal((await activa()).url, `${A}/pagina?id=7`);
});
await prueba('bloquea el rastreador y lo cuenta', async () => {
  assert.ok(!vistas.some((v) => v.host.includes('scorecard')));
  assert.deepEqual((await estado()).bloqueados, [['scorecardresearch.com', 1]]);
});
await prueba('no guarda ni envía cookies de terceros, sí las propias', async () => {
  vistas.length = 0;
  await ui("pedir('recargar')");
  await esperar(() => vistas.filter((v) => v.host === 'b.localhost').length >= 2, 'recarga de b');
  assert.equal(vistas.find((v) => v.host === 'a.test').h.cookie, 'c=1');
  for (const v of vistas.filter((x) => x.host === 'b.localhost')) assert.equal(v.h.cookie, undefined, v.url);
});
await prueba('ni siquiera después de visitar el otro sitio, ni desde el código de un marco', async () => {
  const B = `http://b.localhost:${puerto}`;
  await ir(`${B}/visita`);
  await esperar(() => vistas.some((v) => v.url === '/visita'), 'visita');
  await dormir(400);
  await ir(`${B}/visita2`);
  // Control: como sitio propio la cookie sí existe, así que la prueba puede fallar de verdad.
  assert.equal((await esperar(() => vistas.find((v) => v.url === '/visita2'), 'visita 2')).h.cookie, 'id=RASTRO');
  await dormir(400);
  vistas.length = 0;
  await ir(`${A}/pagina`);
  const informe = await esperar(() => vistas.find((v) => v.url.startsWith('/informe')), 'informe del marco');
  assert.equal(informe.url, '/informe?');
  for (const v of vistas.filter((x) => ['/img', '/marco'].includes(x.url))) assert.equal(v.h.cookie, undefined, v.url);
});
await prueba('envía GPC y no revela el nombre de la app', async () => {
  const h = vistas.find((v) => v.url === '/pagina').h;
  assert.equal(h['sec-gpc'], '1');
  assert.ok(!/brisa/i.test(JSON.stringify(h)));
  assert.equal(await pagina('navigator.globalPrivacyControl'), true);
  assert.equal(await pagina('typeof brisa'), 'undefined');
});
await prueba('apagar la protección en el sitio deja pasar', async () => {
  await esperar(async () => !(await activa()).cargando, 'fin');
  vistas.length = 0;
  await ui("pedir('proteccion')");
  await esperar(() => vistas.some((v) => v.host.includes('scorecard')), 'petición permitida');
  await ui("pedir('proteccion')");
  await esperar(async () => !(await activa()).cargando && (await estado()).bloqueados.length, 'fin');
});
await prueba('bloquea ventanas emergentes no pedidas y abre las del usuario', async () => {
  // Chromium da por pedida una ventana hasta 5 s después del último gesto.
  await dormir(5200);
  await pagina('void setTimeout(() => window.open("/otra"), 0)', false);
  await dormir(500);
  assert.equal((await estado()).pestanas.length, 1);
  await pagina('document.getElementById("l").click()');
  await esperar(async () => (await estado()).pestanas.length === 2 && (await activa()).titulo === 'Otra', 'pestaña nueva');
});
await prueba('cierra y reabre pestañas', async () => {
  await ui('pedir("cerrar", S.activa)');
  await esperar(async () => (await estado()).pestanas.length === 1 && (await activa()).titulo === 'Página A', 'cierre');
  await ui('pedir("reabrir")');
  await esperar(async () => (await estado()).pestanas.length === 2 && (await activa()).titulo === 'Otra', 'reabrir');
  await ui('pedir("cerrar", S.activa)');
});
await prueba('sugiere desde el historial', async () => {
  assert.match((await ui('pedir("sugerir", "a.te")'))[0].url, /a\.test/);
});
await prueba('paneles sin errores', async () => {
  for (const p of ['escudo', 'favoritos', 'historial', 'menu', 'ajustes']) {
    await ui(`abrirPanel("${p}")`);
    assert.ok(await ui('document.getElementById("panel").children.length > 1'), p);
    await ui('cerrarTodo()');
  }
});
await prueba('muestra un error entendible', async () => {
  await ir('http://localhost:9/');
  await esperar(() => ui('!document.getElementById("error").hidden'), 'error', 9000);
});
await prueba('la pestaña privada no comparte cookies ni deja historial', async () => {
  vistas.length = 0;
  await ui('pedir("privada")');
  await ir(`${A}/secreta`);
  await esperar(async () => (await activa()).titulo === 'Otra', 'carga');
  assert.equal(vistas.find((v) => v.url === '/secreta').h.cookie, undefined);
  assert.equal((await ui('pedir("historial", "secreta")')).length, 0);
  await ui('pedir("cerrar", S.activa)');
});
await prueba('muestra la resolución del video en el menú', async () => {
  await ir(`${A}/pagina?v=1`);
  await esperar(async () => { const p = await activa(); return p.url.endsWith('v=1') && !p.cargando; }, 'carga');
  await ui('abrirPanel("menu")');
  await dormir(300);
  assert.equal(await ui('document.getElementById("video").hidden'), true);
  await pagina(`(async () => { const c = document.createElement("canvas"); c.width = 640; c.height = 360; const x = c.getContext("2d"); setInterval(() => x.fillRect(0, 0, 9, 9), 50);
    const v = document.createElement("video"); v.muted = true; v.srcObject = c.captureStream(); document.body.append(v); await v.play(); })()`);
  await esperar(() => ui('document.getElementById("video").textContent === "Video640 × 360"'), 'resolución');
  await ui('cerrarTodo()');
});
await prueba('cierra bien y recupera la sesión', async () => {
  await ir(`${A}/pagina?id=9`);
  await esperar(async () => { const p = await activa(); return p.url.endsWith('id=9') && !p.cargando; }, 'carga');
  await cerrar();
  await dormir(700);
  abrir();
  await esperar(async () => (await activa()).url.endsWith('id=9'), 'sesión', 10000);
  await cerrar();
});
await prueba('duerme la pestaña sin uso y la despierta tal como estaba', async () => {
  sueno = '6';
  await dormir(700);
  abrir();
  await esperar(async () => (await activa()).url.endsWith('id=9') && !(await activa()).cargando, 'carga', 10000);
  const una = (await estado()).activa;
  await pagina('window.n = 0; setInterval(() => n++, 50); document.body.append(Object.assign(document.createElement("input"), { id: "i", value: "a medias" })); 1');
  const deja = Date.now();
  await ui('pedir("nueva")');
  await ir(`http://video.test:${puerto}/v`);
  await esperar(async () => (await activa()).titulo === 'Otra', 'segunda');
  const dos = (await estado()).activa;
  // Video sin sonido: no debe dormirse.
  const reproduce = await evaluar((u) => u.includes('video.test'), `(async () => { const c = document.createElement("canvas"); const x = c.getContext("2d"); setInterval(() => x.fillRect(0, 0, 9, 9), 50);
    const v = document.createElement("video"); v.muted = true; v.srcObject = c.captureStream(); document.body.append(v); await v.play(); return !v.paused; })()`);
  assert.equal(reproduce, true);
  const duerme = async (id) => (await estado()).pestanas.find((p) => p.id === id).dormida;
  await esperar(() => duerme(una), 'dormir', 15000);
  // Ni antes del plazo ni mucho después (se revisa cada 3 s).
  const tardo = Date.now() - deja;
  assert.ok(tardo > 5900 && tardo < 11000, `se durmió a los ${tardo} ms`);
  assert.ok(await ui('document.querySelector(".pestana.dormida").title.endsWith("(dormida)")'));
  // Con una pestaña dormida, apagar el escudo en otra sigue funcionando.
  await ui('pedir("proteccion")');
  await esperar(async () => !(await estado()).protegida && !(await activa()).cargando, 'escudo');
  assert.equal(await duerme(una), true);
  await ui(`pedir("activar", ${una})`);
  assert.equal(await duerme(una), false);
  const n = await pagina('n');
  await esperar(async () => (await pagina('n')) > n, 'reloj de la página');
  assert.equal(await pagina('document.getElementById("i").value'), 'a medias');
  await evaluar((u) => u.includes('video.test'), `(async () => { const c = document.createElement("canvas"); c.getContext("2d"); const v = document.createElement("video"); v.muted = true; v.srcObject = c.captureStream(); document.body.append(v); v.play(); })()`);
  await dormir(13000);
  assert.equal(await duerme(dos), false);
  await evaluar((u) => u.includes('video.test'), 'document.querySelector("video").pause()');
  await esperar(() => duerme(dos), 'dormir al pausar', 15000);
  await cerrar();
});
console.log(malas ? `${malas} con falla` : 'Todo bien');
if (proceso.codigo === undefined) proceso.kill();
servidor.closeAllConnections();
await dormir(500);
// El motor tarda un poco en soltar los archivos.
for (let i = 0; i < 20; i++) try { fs.rmSync(perfil, { recursive: true, force: true }); break; } catch { await dormir(250); }
process.exit(malas ? 1 : 0);
