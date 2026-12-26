// Prueba sin red del código que quita los anuncios de Twitch: node test/twitch.test.mjs
import fs from 'node:fs';
import vm from 'node:vm';
import assert from 'node:assert/strict';

const codigo = fs.readFileSync(new URL('../recursos/twitch.js', import.meta.url), 'utf8');
const T0 = Date.parse('2026-01-01T00:00:00Z'), hora = s => new Date(T0 + s * 1000).toISOString();
const espera = () => new Promise(r => setTimeout(r, 0));

/** Arma el reproductor falso. `graba`: si el canal tiene grabación. Devuelve cómo pedir una lista y los avisos. */
async function reproductor(graba) {
  const avisos = [];
  // Cada contexto recibe los mensajes del otro, como un BroadcastChannel.
  const puertas = [];
  class Canal { constructor() { puertas.push(this); } postMessage(data) { if (data.estado) avisos.push(data.estado); for (const p of puertas) if (p !== this) setTimeout(() => p.onmessage?.({ data })); } }
  let fuente = '';
  const comun = { URL, Headers, Response, setTimeout, clearTimeout, setInterval: () => 0, clearInterval() {}, console, crypto, BroadcastChannel: Canal };
  const gql = async (u, o) => new Response(JSON.stringify({ data: /archiveVideo/.test(o.body)
    ? { user: { stream: { archiveVideo: graba ? { id: '9' } : null } } } : { videoPlaybackAccessToken: { value: 'v', signature: 's' } } }));
  const pagina = { ...comun, fetch: gql, document: { querySelector: () => null },
    XMLHttpRequest: class { open() {} send() { this.responseText = "importScripts('amazon-ivs')"; } },
    Blob: class { constructor(p) { fuente = p[0]; } }, Worker: class {} };
  pagina.URL = Object.assign(class extends URL {}, { createObjectURL: () => 'blob:n', revokeObjectURL() {} });
  pagina.window = pagina;
  vm.runInNewContext(codigo, pagina);
  await pagina.fetch('https://gql.twitch.tv/gql', { body: 'archiveVideo', headers: { 'Client-ID': 'x' } });
  new pagina.Worker('blob:o');

  const estado = { vivo: '', grabados: 10 };
  const maestra = u => `#EXTM3U\n#EXT-X-STREAM-INF:RESOLUTION=1280x720,CODECS="avc1.4D401F,mp4a.40.2",FRAME-RATE=60.000\n${u}\n`;
  const red = async u => new Response(
    u.includes('/channel/hls/') ? maestra('https://v/lista.m3u8') : u.includes('/vod/') ? maestra('https://g/a/lista.m3u8')
      : u.startsWith('https://g/') ? '#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:0\n' + Array.from({ length: estado.grabados }, (_, i) => `#EXT-X-PROGRAM-DATE-TIME:${hora(i * 10)}\n#EXTINF:10.000,\n${i}.ts\n`).join('')
      : estado.vivo);
  const dentro = { ...comun, fetch: red };
  dentro.self = dentro;
  vm.runInNewContext(fuente, dentro);
  await (await dentro.fetch('https://usher.ttvnw.net/api/channel/hls/canal.m3u8')).text();
  return { avisos, estado, pedir: async t => { estado.vivo = t; const r = await (await dentro.fetch('https://v/lista.m3u8')).text(); await espera(); return r; } };
}

/** Lista en vivo: `forma` usa L (vivo) y a (anuncio), un trozo de 2 s cada uno. */
function lista(numero, desde, forma, marca = forma.includes('a')) {
  let antes = '';
  return `#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:5\n#EXT-X-MEDIA-SEQUENCE:${numero}\n` +
    (marca ? `#EXT-X-DATERANGE:ID="stitched-ad-1",CLASS="twitch-stitched-ad",START-DATE="${hora(0)}",DURATION=30\n` : '') +
    [...forma].map((f, i) => {
      const corte = antes !== f && (f === 'a' || antes === 'a') ? '#EXT-X-DISCONTINUITY\n' : '';
      antes = f;
      return `${corte}#EXT-X-PROGRAM-DATE-TIME:${hora(desde + i * 2)}\n#EXTINF:2.000,${f === 'L' ? 'live' : 'DCM|1'}\nhttps://t/${f}${numero + i}.ts\n`;
    }).join('') + (forma.endsWith('L') ? '#EXT-X-TWITCH-PREFETCH:https://t/pre.ts\n' : '');
}
const trozos = t => t.split('\n').filter(l => l.startsWith('https://')).map(u => u.split('/').pop().replace('.ts', '')).join(' ');
const numero = t => +/MEDIA-SEQUENCE:(\d+)/.exec(t)[1];
const limpio = t => assert.ok(!/stitched-ad|DCM/.test(t), t);

const pruebas = {
  async 'sin anuncio, la lista no cambia'() {
    const r = await reproductor(true), l = lista(5, 60, 'LLLL');
    assert.equal(await r.pedir(l), l);
  },
  async 'al entrar: rellena con la grabación y vuelve al vivo'() {
    const r = await reproductor(true);
    let t = await r.pedir(lista(0, 100, 'aaa'));
    limpio(t); assert.equal(trozos(t), '7 8 9'); assert.equal(numero(t), 0);
    r.estado.grabados = 12;
    t = await r.pedir(lista(0, 100, 'aaaaaaaaaaaaaaaaLL'));
    limpio(t); assert.equal(trozos(t), 'L16 L17'); assert.equal(numero(t), 16);
    assert.ok(t.includes('#EXT-X-DISCONTINUITY') && t.includes('PREFETCH'));
    assert.equal(r.avisos.at(-1), 'fin');
  },
  async 'a mitad: sigue desde donde quedó el vivo'() {
    const r = await reproductor(true);
    let t = await r.pedir(lista(40, 60, 'LLLL', true));
    limpio(t); assert.equal(trozos(t), 'L40 L41 L42 L43');
    t = await r.pedir(lista(41, 62, 'LLLaa')); // el vivo llega hasta el segundo 68: grabación desde el trozo 6
    limpio(t); assert.equal(trozos(t), 'L41 L42 L43 6 7 8 9'); assert.equal(numero(t), 41);
    t = await r.pedir(lista(43, 66, 'Laaaaaa'));
    limpio(t); assert.equal(trozos(t), 'L43 6 7 8 9'); assert.equal(numero(t), 43);
    t = await r.pedir(lista(45, 70, 'aaaaaaaa')); // salió de la lista el último trozo en vivo: la numeración no se mueve
    limpio(t); assert.equal(trozos(t), '6 7 8 9'); assert.equal(numero(t), 44);
    t = await r.pedir(lista(58, 96, 'aaLLL'));
    limpio(t); assert.equal(trozos(t), 'L60 L61 L62'); assert.equal(numero(t), 60);
  },
  async 'canal sin grabación: avisa para tapar'() {
    const r = await reproductor(false), l = lista(0, 100, 'aaa');
    assert.equal(await r.pedir(l), l);
    assert.equal(r.avisos.at(-1), 'tapar');
    limpio(await r.pedir(lista(0, 100, 'aaaL')));
    assert.equal(r.avisos.at(-1), 'fin');
  },
};
let mal = 0;
for (const [nombre, prueba] of Object.entries(pruebas)) {
  try { await prueba(); console.log('ok   ', nombre); } catch (e) { mal++; console.log('FALLA', nombre, '\n', e.message); }
}
process.exit(mal ? 1 : 0);
