// Quita los anuncios de Twitch. Van cosidos dentro de la transmisión: mientras duran, Twitch no manda el vivo,
// y pedirla de nuevo solo trae otro anuncio. Lo que sí sigue al día y limpio es la grabación del canal,
// así que esos segundos se rellenan con ella. Si el canal no graba, el anuncio se tapa y se silencia.
(() => {
  const nombre = 'brisa-' + crypto.randomUUID();
  const canal = new BroadcastChannel(nombre);
  let cabeceras = null;

  // La grabación se pide con la misma identidad que ya usa la página.
  const pedir = window.fetch;
  window.fetch = function (recurso, opciones) {
    try {
      if (opciones?.headers && String(recurso?.url ?? recurso).startsWith('https://gql.twitch.tv/')) {
        const h = new Headers(opciones.headers);
        if (h.has('Client-ID')) cabeceras = Object.fromEntries(['Client-ID', 'Authorization', 'Client-Integrity', 'X-Device-Id'].filter(n => h.has(n)).map(n => [n, h.get(n)]));
      }
    } catch {}
    return pedir.apply(this, arguments);
  };

  async function gql(query, variables) {
    const r = await pedir.call(window, 'https://gql.twitch.tv/gql', { method: 'POST', headers: cabeceras, body: JSON.stringify({ query, variables }) });
    return (await r.json()).data;
  }

  async function grabacion(login) {
    if (!cabeceras) return null;
    const id = (await gql('query($l:String!){user(login:$l){stream{archiveVideo{id}}}}', { l: login }))?.user?.stream?.archiveVideo?.id;
    if (!id) return null;
    const p = (await gql('query($v:ID!){videoPlaybackAccessToken(id:$v,params:{platform:"web",playerBackend:"mediaplayer",playerType:"site"}){value signature}}', { v: id }))?.videoPlaybackAccessToken;
    return p ? { id, token: p.value, sig: p.signature } : null;
  }

  // Aviso y silencio para los canales sin grabación.
  let tapa = null, reloj = 0;
  function destapar() {
    clearInterval(reloj);
    if (!tapa) return;
    if (tapa.callado) tapa.video.muted = false;
    tapa.video.style.visibility = '';
    tapa.aviso.remove();
    tapa = null;
  }
  function tapar() {
    const video = document.querySelector('video');
    if (tapa && tapa.video !== video) destapar();
    if (!video?.parentElement) return;
    if (!tapa) {
      const aviso = document.createElement('div');
      aviso.textContent = 'Anuncio oculto. La transmisión sigue apenas termine.';
      aviso.style.cssText = 'position:absolute;inset:0;display:grid;place-items:center;background:#0e0e10;color:#efeff1;font:600 18px Inter,Segoe UI,sans-serif;pointer-events:none';
      tapa = { video, aviso, callado: !video.muted };
      video.parentElement.append(aviso);
    }
    if (tapa.callado) video.muted = true;
    video.style.visibility = 'hidden';
  }
  function seguirTapando() {
    clearInterval(reloj);
    tapar();
    reloj = setInterval(tapar, 300);
  }
  // Cuando vuelve el vivo, en la memoria del reproductor aún quedan unos segundos de anuncio.
  function terminar() {
    if (!tapa) return destapar();
    clearInterval(reloj);
    const { video } = tapa, tope = Date.now() + 15000;
    const hasta = video.buffered.length ? video.buffered.end(video.buffered.length - 1) : 0;
    reloj = setInterval(() => { if (video.currentTime >= hasta - 0.1 || Date.now() > tope || !video.isConnected) destapar(); }, 100);
  }

  canal.onmessage = async ({ data: m }) => {
    if (m.pide) canal.postMessage({ responde: m.pide, dato: await grabacion(m.login).catch(() => null) });
    else if (m.estado === 'tapar') seguirTapando();
    else if (m.estado === 'fin') terminar();
    else if (m.estado) destapar();
  };

  // Esto corre dentro del Worker del reproductor, que es quien descarga la transmisión.
  function trabajador(nombre) {
    const canal = new BroadcastChannel(nombre);
    const pedir = self.fetch, esperas = new Map(), variantes = new Map(), canales = new Map();
    canal.onmessage = ({ data: m }) => { esperas.get(m.responde)?.(m.dato); esperas.delete(m.responde); };
    const preguntar = login => new Promise(listo => {
      const pide = crypto.randomUUID();
      esperas.set(pide, listo);
      setTimeout(() => { esperas.delete(pide); listo(null); }, 5000);
      canal.postMessage({ pide, login });
    });

    function leerMaestra(texto) {
      const lineas = texto.split('\n');
      return lineas.flatMap((l, i) => l.startsWith('#EXT-X-STREAM-INF') ? [{
        url: lineas[i + 1].trim(),
        alto: +(/RESOLUTION=\d+x(\d+)/.exec(l)?.[1] ?? 0),
        fps: Math.round(/FRAME-RATE=([\d.]+)/.exec(l)?.[1] ?? 30),
        codec: /CODECS="([^".]+)/.exec(l)?.[1] ?? '',
      }] : []);
    }

    // Trozos de una lista, con su número, su hora y las líneas que los describen.
    function leerTrozos(texto, base) {
      let numero = +(/#EXT-X-MEDIA-SEQUENCE:(\d+)/.exec(texto)?.[1] ?? 0), hora = 0, dura = 0, titulo = '';
      const trozos = [];
      for (const l of texto.split('\n')) {
        if (l.startsWith('#EXT-X-PROGRAM-DATE-TIME:')) hora = Date.parse(l.slice(25));
        else if (l.startsWith('#EXTINF:')) [, dura, titulo] = /:([\d.]+),?(.*)/.exec(l);
        else if (l && l[0] !== '#') {
          trozos.push({ numero: numero++, hora, dura: +dura, anuncio: titulo !== '' && !titulo.startsWith('live'), url: new URL(l.trim(), base).href });
          hora += dura * 1000;
        }
      }
      return trozos;
    }

    async function trozosGrabados(c, v) {
      c.maestra ??= (async () => {
        const g = await preguntar(v.login);
        if (!g) return [];
        const u = new URL(`https://usher.ttvnw.net/vod/${g.id}.m3u8?allow_source=true&playlist_include_framerate=true&supported_codecs=avc1`);
        u.searchParams.set('sig', g.sig);
        u.searchParams.set('token', g.token);
        const r = await pedir(u.href);
        return r.ok ? leerMaestra(await r.text()) : [];
      })().catch(() => []);
      // La misma calidad o la más cercana, siempre con el mismo códec: el reproductor no acepta cambiarlo.
      const cerca = (await c.maestra).filter(x => x.alto && x.codec === v.codec)
        .sort((a, b) => Math.abs(a.alto - v.alto) - Math.abs(b.alto - v.alto) || Math.abs(a.fps - v.fps) - Math.abs(b.fps - v.fps))[0];
      if (!cerca) return [];
      if (!(Date.now() - cerca.leida < 4000)) {
        const r = await pedir(cerca.url, { cache: 'no-store' });
        if (r.ok) { cerca.trozos = leerTrozos(await r.text(), cerca.url); cerca.leida = Date.now(); }
      }
      return cerca.trozos ?? [];
    }

    const esMarca = l => /^#EXT-X-DATERANGE:.*CLASS="twitch-(stitched-ad|ad-quartile|trigger)"/.test(l);

    // La misma lista desde el trozo `desde`, sin las marcas que hacen aparecer el rótulo del anuncio.
    function sinAnuncio(texto, desde) {
      const lineas = texto.split('\n').filter(l => !esMarca(l));
      const inicio = +(/#EXT-X-MEDIA-SEQUENCE:(\d+)/.exec(texto)?.[1] ?? 0);
      if (desde <= inicio) return lineas.join('\n');
      const esTrozo = l => l && l[0] !== '#';
      const primero = lineas.findIndex(l => /^#EXT(INF|-X-PROGRAM-DATE-TIME|-X-DISCONTINUITY$)/.test(l));
      let corte = primero;
      for (let n = inicio; n < desde; corte++) if (esTrozo(lineas[corte])) n++;
      const cabeza = lineas.slice(0, primero).map(l => l.startsWith('#EXT-X-MEDIA-SEQUENCE:') ? `#EXT-X-MEDIA-SEQUENCE:${desde}` : l);
      const resto = lineas.slice(corte);
      if (!resto.slice(0, resto.findIndex(esTrozo)).includes('#EXT-X-DISCONTINUITY')) cabeza.push('#EXT-X-DISCONTINUITY');
      return [...cabeza, ...resto].join('\n');
    }

    function escribir(texto, trozos, previos) {
      const lineas = ['#EXTM3U', '#EXT-X-VERSION:3', `#EXT-X-TARGETDURATION:${Math.ceil(Math.max(5, ...trozos.map(t => t.dura)))}`, `#EXT-X-MEDIA-SEQUENCE:${trozos[0].numero}`];
      lineas.push(...texto.split('\n').filter(l => /^#EXT-X-TWITCH-(ELAPSED|TOTAL)|^#EXT-X-DATERANGE:.*CLASS="(timestamp|twitch-session)"/.test(l)));
      trozos.forEach((t, i) => {
        if (i === previos) lineas.push('#EXT-X-DISCONTINUITY');
        lineas.push(`#EXT-X-PROGRAM-DATE-TIME:${new Date(t.hora).toISOString()}`, `#EXTINF:${t.dura.toFixed(3)},live`, t.url);
      });
      return [...lineas, ''].join('\n');
    }

    async function limpiar(url, texto) {
      const v = variantes.get(url);
      if (!v || !texto.includes('stitched-ad')) return texto;
      const c = canales.get(v.sesion);
      const trozos = leerTrozos(texto, url);
      const ultimo = trozos.findLastIndex(t => t.anuncio);
      if (ultimo < trozos.length - 1) {
        // Anunciado pero aún no empieza, o ya volvió el vivo: se sacan solo los trozos y las marcas del anuncio.
        if (c.pausa && ultimo >= 0) { c.pausa = null; canal.postMessage({ estado: 'fin' }); }
        return sinAnuncio(texto, trozos[ultimo + 1].numero);
      }
      const primero = trozos.findIndex(t => t.anuncio), antes = trozos.slice(0, primero);
      const p = c.pausa ??= { numero: trozos[primero].numero, desde: antes.at(-1) ? antes.at(-1).hora + antes.at(-1).dura * 1000 : 0 };
      const grabados = texto.includes('#EXT-X-MAP') ? [] : await trozosGrabados(c, v);
      if (!grabados.length) {
        canal.postMessage({ estado: 'tapar' });
        return texto;
      }
      // Desde donde quedó el vivo; al entrar al canal, los últimos 30 segundos.
      p.hora ??= (() => {
        const i = p.desde ? grabados.findLastIndex(t => t.hora <= p.desde) : -1;
        return grabados[Math.max(0, Math.min(i < 0 ? Infinity : i, grabados.length - 3))].hora;
      })();
      canal.postMessage({ estado: 'relleno' });
      const relleno = grabados.filter(t => t.hora >= p.hora - 500).map((t, i) => ({ ...t, numero: p.numero + i }));
      const seguidos = antes.filter(t => t.numero < p.numero);
      return escribir(texto, [...seguidos, ...relleno], seguidos.length);
    }

    self.fetch = async function (recurso) {
      const url = String(recurso?.url ?? recurso);
      if (!/\.m3u8(\?|$)/.test(url)) return pedir.apply(this, arguments);
      const r = await pedir.apply(this, arguments);
      if (!r.ok) return r;
      const texto = await r.text();
      let nuevo = texto;
      try {
        const login = /\/channel\/hls\/([^/.]+)\.m3u8/.exec(url)?.[1];
        if (login) {
          canales.set(url, {});
          for (const v of leerMaestra(texto)) variantes.set(v.url, { ...v, login, sesion: url });
          canal.postMessage({ estado: 'nuevo' });
        } else nuevo = await limpiar(url, texto);
      } catch (e) { console.warn('Brisa: no se pudo quitar el anuncio', e); }
      return new Response(nuevo, { status: r.status, statusText: r.statusText, headers: r.headers });
    };
  }

  const Original = window.Worker;
  window.Worker = class Worker extends Original {
    constructor(url, opciones) {
      let final = url;
      try {
        if (String(url).startsWith('blob:') && opciones?.type !== 'module') {
          const x = new XMLHttpRequest();
          x.open('GET', url, false);
          x.send();
          if (x.responseText.includes('amazon-ivs')) final = URL.createObjectURL(new Blob([`(${trabajador})(${JSON.stringify(nombre)});\n`, x.responseText], { type: 'text/javascript' }));
        }
      } catch {}
      super(final, opciones);
      if (final !== url) setTimeout(() => URL.revokeObjectURL(final), 10000);
    }
  };
})();
