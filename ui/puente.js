'use strict';
// Comunicación con la parte en Rust: órdenes con respuesta, estado y eventos.
window.brisa = (() => {
  const canal = window.chrome.webview;
  const esperando = new Map();
  let n = 0;
  let estado = () => {};
  let evento = () => {};
  canal.addEventListener('message', ({ data: d }) => {
    if (d.estado) estado(d.estado);
    else if (d.evento) evento(d.evento);
    else if (esperando.has(d.id)) { esperando.get(d.id)(d.resultado); esperando.delete(d.id); }
  });
  return {
    pedir: (accion, ...args) => new Promise((listo) => { esperando.set(++n, listo); canal.postMessage({ id: n, accion, args }); }),
    alEstado: (f) => { estado = f; },
    alEvento: (f) => { evento = f; },
  };
})();
