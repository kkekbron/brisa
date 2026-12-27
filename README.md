<img src="docs/icono.png" width="96" alt="Icono de Brisa: un molinillo de viento">

# Brisa

Navegador para Windows con bloqueo de rastreadores y anuncios incorporado. Está escrito en Rust y muestra las páginas con WebView2, el motor de Edge que Windows ya trae.

> **Prototipo.** Funciona para uso diario básico, pero no ha pasado por una revisión de seguridad externa ni por meses de uso.

## Qué hace

- **Bloquea rastreadores y anuncios** con [`adblock-rust`](https://github.com/brave/adblock-rust), el motor de Brave, y las listas de EasyList, EasyPrivacy, Peter Lowe y uBlock Origin. Se actualizan solas cada tres días.
- **No envía, guarda ni deja leer cookies de terceros.**
- **Limpia los enlaces** (`utm_*`, `gclid`, `fbclid` y otros) e intenta HTTPS primero.
- **Cuida la memoria:** las pestañas ocultas sueltan lo que no usan y las que llevan 10 minutos sin uso se duermen, sin recargarse al volver.
- **Trae lo habitual:** pestañas privadas, favoritos, historial, recuperación de la sesión, tema claro y oscuro, y DuckDuckGo, Brave Search o Startpage como buscador.
- **Reproduce video protegido.** También incluye código propio para Twitch y para elegir la calidad en Netflix.

No tiene extensiones ni sincronización.

## Memoria

| Situación | Antes de optimizar | Ahora |
|---|---|---|
| 5 sitios distintos, uno con video | ~1.015 MB | ~580 MB |
| 5 pestañas del mismo sitio | 545 MB | 363 MB |
| Recién abierto | ~105 MB | ~105 MB |

Es memoria física privada medida en un solo equipo. El método, sus límites y la fuga que apareció en el camino están en [Cómo funciona](docs/como-funciona.md).

## Instalar

Necesitas Windows 11 de 64 bits (x64), que ya incluye WebView2. En otras versiones no está probado.

1. Descarga el zip de la [última versión](https://github.com/kkekbron/brisa/releases/latest).
2. Descomprímelo completo en una carpeta tuya, por ejemplo `Documentos\Brisa`.
3. Abre `brisa.exe`. Deja `WebView2Loader.dll` a su lado.

El programa no está firmado, así que Windows puede mostrar un aviso al abrirlo. La página de descarga incluye la huella SHA-256 para comprobar el zip.

El historial, los favoritos y las cookies quedan en la carpeta `perfil`, al lado del programa. **No compartas esa carpeta.** Brisa no se actualiza solo: para cambiar de versión, ciérralo y reemplaza los archivos sin tocar `perfil`. Para desinstalar, borra la carpeta.

## Compilar

Necesitas [Rust](https://rustup.rs), instalado con `rustup`. No hace falta Visual Studio: si el instalador lo ofrece, puedes omitirlo.

Descarga el repositorio, abre PowerShell en su carpeta y ejecuta:

```powershell
powershell -ExecutionPolicy Bypass -File .\compilar.ps1
```

La primera vez, `rustup` descarga la versión de Rust que usa el proyecto. Al terminar, abre `programa\brisa.exe`. Para moverlo a otra carpeta, lleva también `WebView2Loader.dll`.

## Privacidad: lo que conviene saber

- SmartScreen queda activo y consulta a Microsoft para detectar sitios peligrosos. También queda activo el diagnóstico propio del motor.
- Las listas de bloqueo se descargan desde GitHub.
- El bloqueo de cookies de terceros depende de una opción interna de Chromium. Una prueba automática comprueba que siga funcionando.
- El escudo de la barra apaga el bloqueo en un sitio, pero no las cookies de terceros.

## Desarrollo

| Carpeta | Contenido |
|---|---|
| `src/main.rs` | Ventana, pestañas y eventos |
| `src/privacidad.rs` | Bloqueo y actualización de listas |
| `src/urls.rs` | Direcciones y búsquedas |
| `ui/` | Interfaz: HTML, CSS y JavaScript sin frameworks |
| `recursos/` | Icono, listas compiladas y código para sitios de video |

Las pruebas de JavaScript necesitan Node.js 22 o posterior y el programa ya compilado. Abren ventanas de Brisa con un perfil temporal:

```powershell
cargo test --release
node test/e2e.mjs
node test/memoria.test.mjs
node test/twitch.test.mjs
node test/netflix.test.mjs
```

## Licencia

[GPL-3.0 o posterior](LICENSE). Las listas de filtros, las funciones de uBlock Origin y las demás dependencias tienen sus propias licencias, detalladas en [TERCEROS.md](TERCEROS.md).

Brisa no está asociado con Microsoft, Brave, uBlock Origin, Twitch ni Netflix.
