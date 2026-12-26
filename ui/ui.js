'use strict';
/* global brisa */
const $ = (id) => document.getElementById(id);
const { pedir } = brisa;
const numero = new Intl.NumberFormat('es-CL');

/** Crea un elemento. Los textos de las páginas entran siempre como texto, nunca como HTML. */
function el(tag, props = {}, ...hijos) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else if (k in e) e[k] = v;
    else e.setAttribute(k, v);
  }
  e.append(...hijos.filter((h) => h != null));
  return e;
}
function icono(nombre) {
  const ns = 'http://www.w3.org/2000/svg';
  const s = document.createElementNS(ns, 'svg');
  const u = document.createElementNS(ns, 'use');
  u.setAttribute('href', '#i-' + nombre);
  s.append(u);
  return s;
}
const cara = (src) => (src ? el('img', { src, alt: '' }) : icono('mundo'));
const corta = (url) => { let u = url; try { u = decodeURI(url); } catch { /* dirección mal formada */ } return u.replace(/^https?:\/\/(www\.)?/, '').replace(/\/$/, ''); };

let S = null; // último estado recibido
let editando = false;
let panel = null;
let sugeridas = [];
let elegida = -1;
let franja = null; // { tipo, id }

const activa = () => S?.pestanas.find((p) => p.id === S.activa);

// ---------- Pintar ----------

brisa.alEstado((s) => {
  S = s;
  const p = activa();
  if (!p) return;
  document.body.classList.toggle('privada', p.privada);
  pintarPestanas();
  $('atras').disabled = !s.atras;
  $('adelante').disabled = !s.adelante;
  $('recargar').disabled = !p.url;
  $('recargar').querySelector('use').setAttribute('href', p.cargando ? '#i-cerrar' : '#i-recargar');
  $('recargar').title = p.cargando ? 'Detener' : 'Recargar (Ctrl+R)';
  if (!editando) $('direccion').value = p.url;
  const n = s.bloqueados.reduce((t, b) => t + b[1], 0);
  $('cuenta').textContent = n ? (n > 999 ? '999+' : n) : '';
  $('escudo').classList.toggle('apagado', !s.protegida);
  $('escudo').title = s.protegida ? `${numero.format(n)} rastreadores y anuncios bloqueados` : 'Protección apagada en este sitio';
  $('inseguro').hidden = !p.url.startsWith('http:');
  $('estrella').classList.toggle('puesta', s.favorita);
  $('estrella').hidden = !p.url;
  $('inicio').hidden = Boolean(p.url);
  $('error').hidden = !s.error;
  if (!p.url) pintarInicio(p);
  if (s.error) pintarError(s.error);
  if (panel === 'escudo' || panel === 'favoritos') PANELES[panel]();
});

const nodos = new Map();
function pintarPestanas() {
  const vivos = new Set();
  S.pestanas.forEach((p, i) => {
    vivos.add(p.id);
    let n = nodos.get(p.id);
    if (!n) nodos.set(p.id, n = crearPestana(p.id));
    const titulo = p.titulo || (p.url ? corta(p.url) : p.privada ? 'Pestaña privada' : 'Nueva pestaña');
    const huella = JSON.stringify([titulo, p.icono, p.sonido, p.silencio, p.cargando, p.privada, p.dormida, p.id === S.activa]);
    if (n.huella !== huella) {
      n.huella = huella;
      n.title = titulo + (p.dormida ? ' (dormida)' : '');
      n.classList.toggle('cargando', p.cargando);
      n.classList.toggle('esPrivada', p.privada);
      n.classList.toggle('dormida', p.dormida);
      n.setAttribute('aria-selected', p.id === S.activa);
      const audio = p.sonido || p.silencio
        ? el('button', { title: p.silencio ? 'Activar sonido' : 'Silenciar', onclick: (e) => { e.stopPropagation(); pedir('silenciar', p.id); } }, icono(p.silencio ? 'mudo' : 'sonido')) : null;
      n.replaceChildren(...[cara(p.icono), el('span', { className: 'nombre', textContent: titulo }), audio,
        el('button', { className: 'x', title: 'Cerrar (Ctrl+W)', 'aria-label': 'Cerrar pestaña', onclick: (e) => { e.stopPropagation(); pedir('cerrar', p.id); } }, icono('cerrar'))].filter(Boolean));
    }
    if ($('lista').children[i] !== n) $('lista').insertBefore(n, $('lista').children[i] || null);
  });
  for (const [id, n] of nodos) if (!vivos.has(id)) { n.remove(); nodos.delete(id); }
}

let arrastrada = null;
function crearPestana(id) {
  const n = el('div', {
    className: 'pestana', role: 'tab', tabIndex: 0, draggable: true,
    onmousedown: (e) => { if (e.button === 0 && !e.target.closest('button')) pedir('activar', id); if (e.button === 1) e.preventDefault(); },
    onauxclick: (e) => { if (e.button === 1) pedir('cerrar', id); },
    onkeydown: (e) => { if (e.target === n && (e.key === 'Enter' || e.key === ' ')) pedir('activar', id); },
    ondragstart: (e) => { arrastrada = id; e.dataTransfer.effectAllowed = 'move'; },
    ondragend: () => { arrastrada = null; },
    ondragover: (e) => { if (arrastrada !== null) { e.preventDefault(); n.classList.add('sobre'); } },
    ondragleave: () => n.classList.remove('sobre'),
    ondrop: (e) => {
      e.preventDefault();
      n.classList.remove('sobre');
      if (arrastrada !== null && arrastrada !== id) pedir('mover', arrastrada, S.pestanas.findIndex((p) => p.id === id));
    },
  });
  return n;
}

let huellaInicio = '';
function pintarInicio(p) {
  const buscador = S.buscadores.find((b) => b[0] === S.ajustes.buscador)[1];
  const huella = JSON.stringify([S.favoritos, S.total, buscador, p.privada]);
  if (huella === huellaInicio) return;
  huellaInicio = huella;
  $('tituloInicio').textContent = p.privada ? 'Pestaña privada' : '¿A dónde vamos?';
  $('busqueda').placeholder = `Busca en ${buscador} o escribe una dirección`;
  $('accesos').replaceChildren(...S.favoritos.slice(0, 12).map((f) => el('button', { className: 'acceso', title: f.url, onclick: () => pedir('ir', f.url) },
    el('span', { className: 'cara' }, f.icono ? cara(f.icono) : (f.titulo || corta(f.url))[0].toUpperCase()),
    el('span', { textContent: f.titulo || corta(f.url) }))));
  if (p.privada) $('resumen').textContent = 'No se guarda el historial. Las cookies se borran al cerrar la última pestaña privada.';
  else if (S.total) $('resumen').replaceChildren(el('b', { textContent: numero.format(S.total) }), ' rastreadores y anuncios bloqueados hasta hoy');
  else $('resumen').textContent = 'Los rastreadores y anuncios se bloquean desde la primera página.';
}

function pintarError(e) {
  const c = e.codigo;
  let sitio = e.url;
  try { sitio = new URL(e.url).hostname || e.url; } catch { /* se muestra completa */ }
  let t = ['No se pudo abrir la página', `${sitio} no respondió. Revisa la dirección o inténtalo otra vez.`];
  if (c === 0) t = ['Esta página dejó de funcionar', 'Recárgala para seguir. Las demás pestañas no se ven afectadas.'];
  else if (c === -106) t = ['No hay conexión a internet', 'Revisa el cable o la red Wi-Fi y vuelve a intentar.'];
  else if (c === -105 || c === -137) t = ['No se encontró el sitio', `No existe un sitio en ${sitio}. Revisa que la dirección esté bien escrita.`];
  else if (c === -118 || c === -7) t = ['El sitio tarda demasiado', `${sitio} no respondió a tiempo. Puede estar caído o saturado.`];
  else if (c === -6) t = ['No se encontró el archivo', e.url];
  else if (c <= -200 && c > -220) t = ['La conexión no es segura', `El certificado de ${sitio} no es válido, así que alguien podría estar interceptando la conexión.${e.continuar ? ' En equipos de tu red local es normal.' : ''}`];
  $('errorTitulo').textContent = t[0];
  $('errorTexto').textContent = t[1];
  $('errorCodigo').textContent = c ? `${e.desc} (${c})` : e.desc;
  $('continuar').hidden = !e.continuar;
}

// ---------- Desplegables ----------

/** Le dice a Rust qué zonas desplegadas van sobre la página, para recortar la ventana ahí. */
let ultimaZona = '';
function encima() {
  const zonas = [$('panel'), $('sugerencias')].filter((e) => !e.hidden).map((e) => { const q = e.getBoundingClientRect(); return [q.left, q.top, q.right, q.bottom]; });
  const t = JSON.stringify(zonas);
  if (t !== ultimaZona) { ultimaZona = t; pedir('encima', zonas); }
}
new ResizeObserver(encima).observe($('panel'));
new ResizeObserver(encima).observe($('sugerencias'));
function cerrarTodo() {
  panel = null;
  $('panel').hidden = true;
  $('sugerencias').hidden = true;
  elegida = -1;
  encima();
}
$('hueco').addEventListener('mousedown', () => { if (panel) cerrarTodo(); });
$('marco').addEventListener('mousedown', (e) => { if (panel && !e.target.closest('#menu, #escudo')) cerrarTodo(); });

const fila = (x, extra) => el('button', {
  className: 'sitio', title: x.url,
  onclick: (e) => { const url = x.url; const otra = e.ctrlKey; cerrarTodo(); pedir('ir', url, otra); },
}, cara(x.icono), el('div', {}, el('b', { textContent: x.titulo || corta(x.url) }), el('small', { textContent: extra || corta(x.url) })));

const PANELES = {
  escudo() {
    const n = S.bloqueados.reduce((t, b) => t + b[1], 0);
    const nodo = [el('h2', { textContent: S.sitio || 'Protección' })];
    if (!S.protegida) nodo.push(el('p', { textContent: 'La protección está apagada en este sitio. Puede rastrearte y mostrar anuncios.' }));
    else nodo.push(el('p', { textContent: n ? `${numero.format(n)} ${n === 1 ? 'petición bloqueada' : 'peticiones bloqueadas'} en esta página.` : 'No se ha bloqueado nada en esta página.' }));
    if (S.bloqueados.length) nodo.push(el('div', { className: 'rollo' }, ...S.bloqueados.map(([d, c]) => el('div', { className: 'linea' }, el('span', { textContent: d }), el('span', { textContent: c })))));
    if (S.sitio) nodo.push(el('div', { className: 'pie' }, el('label', { htmlFor: 'proteger', textContent: 'Proteger en este sitio' }), el('input', { id: 'proteger', type: 'checkbox', checked: S.protegida, onchange: () => pedir('proteccion') })));
    $('panel').replaceChildren(...nodo);
  },
  menu() {
    const medidas = el('p', { className: 'video', id: 'video', hidden: true, title: 'Resolución en que se está viendo el video' });
    // YouTube y Twitch traen su propio selector.
    const calidad = el('p', { className: 'video', id: 'calidad', hidden: true, title: 'Se guarda para todos los títulos. Al cambiarla, la página se recarga.' });
    const o = (texto, tecla, f) => el('button', { className: 'orden', onclick: () => { cerrarTodo(); f(); } }, texto, tecla ? el('small', { textContent: tecla }) : null);
    const conPagina = Boolean(activa().url) && !S.error;
    $('panel').replaceChildren(...[
      o('Nueva pestaña', 'Ctrl+T', () => pedir('nueva')),
      o('Nueva pestaña privada', 'Ctrl+Mayús+N', () => pedir('privada')),
      o('Reabrir pestaña cerrada', 'Ctrl+Mayús+T', () => pedir('reabrir')),
      el('hr'),
      o('Favoritos', '', () => abrirPanel('favoritos')),
      o('Historial', 'Ctrl+H', () => abrirPanel('historial')),
      conPagina && o('Descargas', 'Ctrl+J', () => pedir('descargas')),
      conPagina && o('Imprimir', 'Ctrl+P', () => pedir('imprimir')),
      o('Pantalla completa', 'F11', () => pedir('completa')),
      el('hr'),
      conPagina && medidas,
      conPagina && calidad,
      o('Ajustes', '', () => abrirPanel('ajustes')),
      o('Salir', '', () => pedir('ventana', 'cerrar')),
    ].filter(Boolean));
    // La calidad cambia mientras se reproduce: se consulta mientras el menú siga abierto.
    const mirar = async () => {
      const v = await pedir('video');
      if (!medidas.isConnected || panel !== 'menu') return;
      medidas.hidden = !v.medidas;
      if (v.medidas) medidas.replaceChildren('Video', el('small', { textContent: v.medidas.join(' × ') }));
      const hay = v.calidades.join() || `falta ${v.visto}`;
      if (S.sitio === 'netflix.com' && v.medidas && calidad.dataset.hay !== hay) {
        calidad.dataset.hay = hay;
        calidad.hidden = false;
        const puesta = S.ajustes.calidad;
        const ops = [...new Set([...v.calidades, ...(puesta ? [puesta] : [])])].sort((a, b) => b - a);
        const nombre = (c) => `${c}p${c >= 2160 ? ' 4K' : c === 1080 ? ' Full HD' : c === 720 ? ' HD' : ''}`;
        calidad.replaceChildren('Calidad', v.calidades.length
          ? el('select', { ariaLabel: 'Calidad en Netflix', onchange: (e) => { cerrarTodo(); pedir('calidad', Number(e.target.value)); } },
            ...[0, ...ops].map((c) => el('option', { value: c, textContent: c ? nombre(c) : 'Automática', selected: c === puesta })))
          : el('small', { textContent: `No disponible (${v.visto})` }));
      }
      setTimeout(mirar, 1000);
    };
    if (conPagina) mirar();
  },
  favoritos() {
    $('panel').replaceChildren(el('h2', { textContent: 'Favoritos' }), S.favoritos.length
      ? el('div', { className: 'rollo' }, ...S.favoritos.map((f) => fila(f)))
      : el('p', { textContent: 'Guarda la página que estás viendo con la estrella o con Ctrl+D.' }));
  },
  historial() {
    const lista = el('div', { className: 'rollo' });
    const caja = el('input', { type: 'text', placeholder: 'Buscar en el historial', oninput: () => llenar() });
    const llenar = async () => {
      const q = caja.value;
      const r = await pedir('historial', q);
      if (q !== caja.value) return;
      const hijos = [];
      let dia = '';
      for (const h of r) {
        const f = new Date(h.t);
        const d = f.toLocaleDateString('es-CL', { weekday: 'long', day: 'numeric', month: 'long' });
        if (d !== dia) { dia = d; hijos.push(el('div', { className: 'dia', textContent: d[0].toUpperCase() + d.slice(1) })); }
        hijos.push(fila(h, `${f.toLocaleTimeString('es-CL', { hour: '2-digit', minute: '2-digit' })}  ${corta(h.url)}`));
      }
      lista.replaceChildren(...(hijos.length ? hijos : [el('div', { className: 'dia', textContent: q ? 'Nada coincide con esa búsqueda.' : 'El historial está vacío.' })]));
    };
    $('panel').replaceChildren(el('h2', { textContent: 'Historial' }), caja, lista, el('div', { className: 'pie' }, el('span', { textContent: 'Se guarda solo en este equipo' }), el('button', { className: 'boton', textContent: 'Borrar datos…', onclick: borrar })));
    llenar();
    caja.focus();
  },
  ajustes() {
    const a = S.ajustes;
    const lista = (clave, texto, ops) => el('div', { className: 'pie' }, el('label', { htmlFor: 'a-' + clave, textContent: texto }),
      el('select', { id: 'a-' + clave, onchange: (e) => pedir('ajuste', clave, e.target.value) }, ...ops.map(([v, t]) => el('option', { value: v, textContent: t, selected: v === a[clave] }))));
    $('panel').replaceChildren(el('h2', { textContent: 'Ajustes' }),
      lista('buscador', 'Buscador', S.buscadores),
      lista('tema', 'Apariencia', [['system', 'Como Windows'], ['light', 'Clara'], ['dark', 'Oscura']]),
      el('div', { className: 'pie' }, el('span', { textContent: 'Datos de navegación' }), el('button', { className: 'boton', textContent: 'Borrar datos…', onclick: borrar })));
  },
};

function borrar() {
  $('panel').replaceChildren(el('h2', { textContent: '¿Borrar los datos de navegación?' }),
    el('p', { textContent: 'Se borran el historial, las cookies y la memoria caché. Se cerrarán tus sesiones en los sitios. Los favoritos se conservan.' }),
    el('div', { className: 'pie' }, el('button', { className: 'boton', textContent: 'Cancelar', onclick: cerrarTodo }), el('button', {
      className: 'boton principal', textContent: 'Borrar datos',
      onclick: async () => { cerrarTodo(); avisar(await pedir('borrarDatos') ? 'Datos de navegación borrados' : 'Se borró el historial. Para borrar las cookies, abre antes una página.'); },
    })));
  encima();
}

function abrirPanel(cual) {
  if (panel === cual) { cerrarTodo(); pedir('enfocarPagina'); return; }
  $('sugerencias').hidden = true;
  panel = cual;
  $('panel').hidden = false;
  $('panel').classList.toggle('izquierda', cual === 'escudo');
  $('panel').classList.toggle('menu', cual === 'menu');
  PANELES[cual]();
  encima();
}

// ---------- Barra de direcciones y sugerencias ----------

let pedido = 0;
async function sugerir(caja) {
  const mio = ++pedido;
  const texto = caja.value;
  const r = texto.trim() ? await pedir('sugerir', texto) : [];
  if (mio !== pedido || document.activeElement !== caja) return;
  sugeridas = r;
  elegida = -1;
  const lista = $('sugerencias');
  lista.replaceChildren(...r.map((s, i) => el('li', {
    role: 'option', onmousedown: (e) => { e.preventDefault(); navegar(s.url); }, onmousemove: () => { if (elegida !== i) marcar(i); },
  }, icono('mundo'), s.titulo ? el('b', { textContent: s.titulo }) : null, el('small', { textContent: corta(s.url) }))));
  const antes = lista.hidden;
  lista.hidden = !r.length;
  const c = caja.form.getBoundingClientRect();
  lista.style.left = c.left + 'px';
  lista.style.top = c.bottom + 4 + 'px';
  lista.style.width = c.width + 'px';
  if (panel) { panel = null; $('panel').hidden = true; }
  if (antes !== lista.hidden) encima();
}
function marcar(i) {
  elegida = i;
  [...$('sugerencias').children].forEach((li, j) => li.setAttribute('aria-selected', j === i));
}
function navegar(texto, otra) {
  pedido++;
  editando = false;
  $('busqueda').value = '';
  cerrarTodo();
  document.activeElement?.blur();
  pedir('ir', texto, otra);
}

for (const caja of [$('direccion'), $('busqueda')]) {
  caja.addEventListener('input', () => { editando = caja === $('direccion'); sugerir(caja); });
  caja.addEventListener('keydown', (e) => {
    const n = sugeridas.length;
    if (!$('sugerencias').hidden && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) {
      e.preventDefault();
      marcar(e.key === 'ArrowDown' ? (elegida + 1) % n : (elegida <= 0 ? n : elegida) - 1);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      const s = !$('sugerencias').hidden && sugeridas[elegida];
      if (s || caja.value.trim()) navegar(s ? s.url : caja.value, e.altKey);
    } else if (e.key === 'Escape') {
      if (!$('sugerencias').hidden) { cerrarTodo(); return; }
      editando = false;
      $('direccion').value = activa().url;
      caja.blur();
      pedir('enfocarPagina');
    }
  });
  caja.addEventListener('blur', () => {
    pedido++;
    if (!$('sugerencias').hidden) { $('sugerencias').hidden = true; encima(); }
    if (caja === $('direccion')) { editando = false; if (S) caja.value = activa()?.url || ''; }
  });
  caja.form.addEventListener('submit', (e) => e.preventDefault());
}
// El primer clic selecciona toda la dirección.
$('direccion').addEventListener('mousedown', (e) => {
  if (document.activeElement !== e.target) { e.preventDefault(); e.target.focus(); e.target.select(); }
});

// ---------- Franja: buscar, permisos y avisos ----------

function ponerFranja(datos, ...hijos) {
  franja = datos;
  $('franja').replaceChildren(...hijos);
  $('franja').hidden = !datos;
  pedir('franja', Boolean(datos));
}
function quitarFranja() {
  clearTimeout(franja?.reloj);
  ponerFranja(null);
}
const botonCerrar = () => el('button', { className: 'icono', title: 'Cerrar', 'aria-label': 'Cerrar', onclick: quitarFranja }, icono('cerrar'));

function avisar(texto, boton) {
  clearTimeout(franja?.reloj);
  ponerFranja({ tipo: 'aviso', reloj: setTimeout(quitarFranja, boton ? 8000 : 2500) }, el('p', { textContent: texto }), ...(boton ? [boton] : []), botonCerrar());
}

/** Pone el cursor en el buscador central o en la barra, después de pintar la pestaña actual. */
function enfocar() {
  setTimeout(() => {
    if (!S) return enfocar();
    const d = activa()?.url ? $('direccion') : $('busqueda');
    d.focus();
    d.select();
  }, 30);
}

brisa.alEvento((e) => {
  if (e.tipo === 'enfocar') enfocar();
  if (e.tipo === 'cambio') { editando = false; if (panel || !$('sugerencias').hidden) cerrarTodo(); }
  if (e.tipo === 'foco' && (panel || !$('sugerencias').hidden)) cerrarTodo();
  if (e.tipo === 'panel') { if (panel !== e.panel) abrirPanel(e.panel); }
  if (e.tipo === 'aviso') avisar(e.texto);
  if (e.tipo === 'emergente') avisar('Se bloqueó una ventana emergente', el('button', { className: 'boton', textContent: 'Abrirla', onclick: () => { quitarFranja(); pedir('ir', e.url, true); } }));
});

// ---------- Botones ----------

$('nueva').onclick = () => pedir('nueva');
$('atras').onclick = () => pedir('atras');
$('adelante').onclick = () => pedir('adelante');
$('recargar').onclick = () => pedir(activa().cargando ? 'detener' : 'recargar');
$('estrella').onclick = () => pedir('favorito');
$('escudo').onclick = () => abrirPanel('escudo');
$('menu').onclick = () => abrirPanel('menu');
for (const b of document.querySelectorAll('[data-v]')) b.onclick = () => pedir('ventana', b.dataset.v);
$('pestanas').addEventListener('mousedown', (e) => { if (e.button === 0 && e.detail === 1 && !e.target.closest('button, .pestana')) pedir('ventana', 'arrastrar'); });
$('pestanas').addEventListener('dblclick', (e) => { if (!e.target.closest('button, .pestana')) pedir('ventana', 'maximizar'); });
$('reintentar').onclick = () => pedir('recargar');
$('continuar').onclick = () => pedir('continuar');
document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && panel) { cerrarTodo(); pedir('enfocarPagina'); } });

pedir('listo');
