// Calidad fija en Netflix. Corre antes que la página, con `LIMITE` (alto en líneas, 0 = automática) ya definido.
// Netflix recibe la lista de calidades de cada título y elige sola: aquí se le deja ver solo la elegida.
if (location.hostname === 'www.netflix.com') {
  const leer = JSON.parse;
  const vistas = new Map();
  let ultima = [];
  // Hasta dónde se llegó, para saber qué corregir si falla: 0 nada, 1 datos de video sin lista, 2 lista sin medidas.
  let visto = 0;
  // Netflix usa dos formatos: video_tracks/res_w/res_h y videoTracks/resW/resH.
  // Las películas anchas tienen menos alto: 1920x800 también cuenta como 1080.
  const clase = (s) => Math.max(s.resH ?? s.res_h, Math.round((s.resW ?? s.res_w) * 9 / 16));
  const ajustar = (m, pistas) => {
    const altos = new Set();
    visto = 2;
    for (const pista of pistas) {
      if (!Array.isArray(pista?.streams)) continue;
      const clases = pista.streams.map(clase).filter((c) => c > 0);
      if (!clases.length) continue;
      clases.forEach((c) => altos.add(c));
      if (!LIMITE) continue;
      const caben = clases.filter((c) => c <= LIMITE);
      const elegida = caben.length ? Math.max(...caben) : Math.min(...clases);
      pista.streams = pista.streams.filter((s) => clase(s) === elegida);
    }
    if (!altos.size) return;
    ultima = [...altos].sort((a, b) => b - a);
    vistas.set(String(m.movieId), ultima);
  };
  const buscar = (o, nivel) => {
    if (!o || typeof o !== 'object' || nivel > 6) return;
    for (const pistas of [o.videoTracks, o.video_tracks]) if (Array.isArray(pistas)) ajustar(o, pistas);
    for (const x of Object.values(o)) buscar(x, nivel + 1);
  };
  JSON.parse = function parse(...a) {
    const v = Reflect.apply(leer, this, a);
    try {
      const t = typeof a[0] === 'string' ? a[0] : '';
      if (!t || /"video(_t|T)racks"/.test(t)) buscar(v, 0);
      else if (/"downloadable(_i|I)d"/.test(t)) visto ||= 1;
    } catch {}
    return v;
  };
  // Lo lee el menú de Brisa: las calidades del título que se está viendo.
  Object.defineProperty(window, '__brisaCalidades', { value: () => vistas.get(location.pathname.match(/\/watch\/(\d+)/)?.[1]) ?? ultima });
  Object.defineProperty(window, '__brisaVisto', { value: () => visto });
}
