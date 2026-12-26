# Brisa: un navegador para Windows en 2.000 líneas de Rust, y cómo bajó un 43 % su uso de RAM

Brisa es un navegador para Windows con bloqueo de rastreadores y anuncios incorporado. Está escrito en Rust y muestra las páginas con WebView2, el motor de Edge que Windows ya trae y mantiene actualizado. El ejecutable pesa 13 MB, de los que 8 son las listas de filtros ya compiladas.

Es un prototipo de uso personal. Este texto explica cómo está armado, de dónde salía el gasto de memoria y qué limitaciones tiene.

## Arquitectura

| Parte | Tecnología | Tamaño aproximado |
|---|---|---|
| Ventana, pestañas, eventos, bloqueo y direcciones | Rust, con los crates `windows` y `webview2-com` | 2.000 líneas |
| Interfaz (barra, pestañas, menú) | HTML, CSS y JavaScript, sin frameworks | 660 líneas |
| Código propio para Twitch y Netflix | JavaScript | 270 líneas |
| Motor de filtros | `adblock-rust`, el de Brave | Dependencia |

La interfaz es otra vista de WebView2, con un perfil separado del de las páginas. Sus archivos van dentro del ejecutable y se entregan interceptando las peticiones, así que nunca sale a internet. Habla con Rust por mensajes JSON, un canal que las páginas web tienen desactivado.

WebView2 avisa todo por eventos COM, y algunos llegan mientras se está atendiendo otro. Para no modificar el estado a medias, casi ningún evento lo toca directamente: deja un mensaje en una cola y el hilo principal la procesa en orden. La excepción es lo que hay que responder en el acto, como decidir si se bloquea una petición.

## Privacidad

- **Peticiones.** Cada una pasa por `adblock-rust` con EasyList, EasyPrivacy, la lista de Peter Lowe y las de uBlock Origin. Se bloquea, se deja pasar o se responde con un reemplazo vacío para no romper la página. Las listas se renuevan cada tres días.
- **Cookies de terceros.** No se envían, no se guardan y no se pueden leer.
- **Enlaces.** Se quitan parámetros de seguimiento como `utm_*`, `gclid` y `fbclid`.
- **HTTPS primero.** Las direcciones `http` se intentan por HTTPS y solo vuelven a `http` si falla. La red local queda fuera.
- **Señales.** Se envía Global Privacy Control, como cabecera y como propiedad de JavaScript.

Un escudo en la barra muestra cuántos rastreadores se bloquearon y permite apagar el bloqueo en un sitio.

## Memoria: qué se midió y qué funcionó

Con cinco sitios distintos abiertos, uno de ellos reproduciendo video, Brisa usaba cerca de 1.015 MB. Unos 800 correspondían a los procesos de las páginas. El programa en Rust usaba 15.

### 1. Una fuga causada por el control de cookies

Una de las dos barreras contra las cookies de terceros usa el protocolo de DevTools, que exige encender antes el módulo de red:

```text
Network.enable {}
Network.setCookieControls { "enableThirdPartyCookieRestriction": true }
```

`Network.enable` está pensado para el panel de red de las herramientas de desarrollo. Por eso guarda copia de las respuestas, por si alguien quiere inspeccionarlas. En una prueba en que la página descargó 400 MB, la aplicación quedó en 341 MB. La solución es una línea:

```text
Network.enable { "maxTotalBufferSize": 0, "maxResourceBufferSize": 0 }
```

Con ella, la misma prueba termina en 141 MB. El problema casi no se nota al abrir páginas livianas: aparece al descargar mucho, como al ver video.

### 2. Avisarle al motor qué pestañas no se ven

A los 30 segundos de quedar oculta, una pestaña pasa a `MemoryUsageTargetLevel = LOW`. Sigue corriendo, pero el motor suelta la memoria que no está usando. Las que reproducen sonido quedan fuera.

### 3. Dormir las que no se usan (ya existía antes de esta comparación)

A los 10 minutos, `TrySuspend` congela la pestaña. Al abrirla sigue igual, con lo escrito incluido, porque no se recarga. No se duermen las que suenan, reproducen video o tienen permiso para mostrar avisos.

### 4. Un proceso por sitio

Con `--process-per-site`, las pestañas de un mismo sitio comparten proceso y los sitios distintos siguen separados. A cambio, si una se cuelga, arrastra a las demás de ese sitio.

### Resultados

| Situación | Antes | Después |
|---|---|---|
| 5 sitios distintos, uno con video | ~1.015 MB | ~580 MB |
| 5 pestañas del mismo sitio | 545 MB | 363 MB |
| Una pestaña tras descargar 400 MB | 341 MB | 141 MB |
| Una sola página | ~300 MB | ~290 MB |
| Recién abierto | ~105 MB | ~105 MB |

**Cómo se midió.** Es la memoria física privada, sumando todos los procesos de la aplicación, en un solo equipo con Windows 11 y 80 GB de RAM. La primera fila es el promedio de dos corridas por versión, a los 30 segundos aproximados de abrir la última página y sin pestañas dormidas. Las demás filas comparan una o dos corridas.

**Cómo leerlo.** En la primera fila, la memoria reservada casi no cambió: de 1.557 a 1.527 MB. Buena parte de esa baja es memoria que Windows recupera para otros programas y que vuelve al usar la pestaña. La corrección de la fuga, en cambio, también redujo la reservada, de 454 a 253 MB.

### Lo que no sirvió

- Desactivar el proceso de reserva del motor: sin diferencia (1.108 contra 1.109 MB).
- Desactivar la caché de Atrás y Adelante: sin mejora (658 contra 634 MB).
- `--optimize-for-size` en V8: sin mejora clara (740 contra 733 MB).

## Pruebas

Las pruebas principales abren el ejecutable real con un perfil temporal y lo controlan por el protocolo de DevTools, contra servidores locales. Comprueban, entre otras cosas, que las cookies de terceros no salgan, que la sesión se recupere y que una pestaña despierte con el texto que tenía.

Las de memoria se corrieron también contra la versión anterior, para confirmar que ahí fallan. Una verifica que dormir una pestaña no congele a otra del mismo sitio, un riesgo directo de compartir proceso.

## Limitaciones

- **Solo Windows.** Depende de WebView2 y de la API de Win32.
- **El motor es de Microsoft.** SmartScreen sigue activo y consulta a Microsoft por sitios peligrosos. También queda activo el diagnóstico propio del motor.
- **Las cookies de terceros dependen de una opción interna de Chromium**, que podría cambiar. Hay una prueba automática que lo detecta.
- **El código específico para sitios de video es frágil.** Hay que corregirlo cuando esos sitios cambian.
- **Sin extensiones ni sincronización.**
- **Falta uso prolongado.** Las mediciones de memoria son de minutos, no de días.

## Conclusión

En un navegador basado en un motor ajeno, el lenguaje del programa casi no influye en la memoria: Rust explicaba 15 de los 1.015 MB. Lo que cambió el resultado fue medir por proceso y revisar qué se le estaba pidiendo al motor. La fuga más grande no estaba en las páginas, sino en una función de privacidad configurada con sus valores por defecto.
