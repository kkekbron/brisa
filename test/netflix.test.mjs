// Prueba sin red del selector de calidad de Netflix: node test/netflix.test.mjs
import fs from 'node:fs';
import vm from 'node:vm';
import assert from 'node:assert/strict';

const codigo = fs.readFileSync(new URL('../recursos/netflix.js', import.meta.url), 'utf8');
const medidas = [[480, 360], [960, 400], [1280, 534], [1920, 800], [1920, 800], [3840, 1600]];
const lista = (id) => ({ movieId: id, audio_tracks: [1], video_tracks: [{ streams: medidas.map(([res_w, res_h], i) => ({ res_w, res_h, bitrate: i })) }] });
function pagina(limite, hostname = 'www.netflix.com') {
  const c = vm.createContext({ location: { hostname, pathname: '/watch/7' } });
  vm.runInContext(`globalThis.window = globalThis; (() => { const LIMITE = ${limite};\n${codigo}\n})()`, c);
  return { ver: (e) => vm.runInContext(e, c), leer: (o) => { c.t = JSON.stringify(o); return JSON.parse(vm.runInContext('JSON.stringify(JSON.parse(t))', c)); }, calidades: () => [...vm.runInContext('__brisaCalidades()', c)] };
}
const anchos = (r) => r.video_tracks[0].streams.map((s) => s.res_w);
const prueba = (n, f) => { f(); console.log('ok   ', n); };

prueba('automática: no cambia nada, pero informa las calidades', () => {
  const p = pagina(0);
  assert.deepEqual(p.leer({ result: lista(7) }), { result: lista(7) });
  assert.deepEqual(p.calidades(), [2160, 1080, 720, 540, 360]);
});
prueba('elige la calidad pedida aunque la película sea ancha', () => {
  assert.deepEqual(anchos(pagina(1080).leer({ result: lista(7) }).result), [1920, 1920]);
  assert.deepEqual(anchos(pagina(720).leer({ result: lista(7) }).result), [1280]);
});
prueba('si no existe esa calidad, usa la más cercana hacia abajo o la menor', () => {
  assert.deepEqual(anchos(pagina(600).leer({ result: lista(7) }).result), [960]);
  assert.deepEqual(anchos(pagina(100).leer({ result: lista(7) }).result), [480]);
});
prueba('entiende varias listas juntas e informa la del título abierto', () => {
  const p = pagina(720);
  const otra = { movieId: 8, video_tracks: [{ streams: [{ res_w: 640, res_h: 480 }] }] };
  const r = p.leer({ result: { a: lista(7), b: { result: otra } } }).result;
  assert.deepEqual(anchos(r.a), [1280]);
  assert.deepEqual(anchos(r.b.result), [640]);
  assert.deepEqual(p.calidades(), [2160, 1080, 720, 540, 360]);
});
prueba('entiende también el formato nuevo', () => {
  const nueva = { movieId: 7, videoTracks: [{ streams: medidas.map(([resW, resH]) => ({ resW, resH })) }], auxiliaryManifests: [{ movieId: 9, videoTracks: [{ streams: [{ resW: 1280, resH: 720 }, { resW: 640, resH: 360 }] }] }] };
  const p = pagina(720), r = p.leer({ result: nueva }).result;
  assert.deepEqual(r.videoTracks[0].streams, [{ resW: 1280, resH: 534 }]);
  assert.deepEqual(r.auxiliaryManifests[0].videoTracks[0].streams, [{ resW: 1280, resH: 720 }]);
  assert.deepEqual(p.calidades(), [2160, 1080, 720, 540, 360]);
});
prueba('avisa hasta dónde llegó si no entiende la lista', () => {
  const p = pagina(720), visto = () => p.ver('__brisaVisto()');
  assert.equal(visto(), 0);
  p.leer({ result: { pistas: [{ downloadableId: 1 }] } });
  assert.equal(visto(), 1);
  p.leer({ result: { videoTracks: [{ streams: [{ alto: 1 }] }] } });
  assert.equal(visto(), 2);
  assert.deepEqual(p.calidades(), []);
});
prueba('no toca otros datos ni otros sitios', () => {
  const p = pagina(720);
  for (const o of [null, 5, 'x', { result: null }, { result: [1, null] }, { result: { video_tracks: [{ streams: [] }, null] } }, { result: { video_tracks: [{ streams: [{ bitrate: 1 }] }] } }]) assert.deepEqual(p.leer(o), o);
  assert.throws(() => p.leer.call(null, undefined));
  assert.throws(() => pagina(720, 'www.emol.com').calidades());
});
