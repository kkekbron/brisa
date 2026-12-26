# Componentes de terceros

El código de Brisa se publica con licencia GPL-3.0 o posterior. Usa estos componentes, cada uno con la suya.

## Incluidos en el repositorio y dentro del programa

| Componente | Dónde está | Licencia |
|---|---|---|
| [EasyList y EasyPrivacy](https://easylist.to/), de The EasyList authors | `recursos/filtros.bin` (compiladas) | GPL-3.0 o posterior, o CC BY-SA 3.0 o posterior |
| [Listas de uBlock Origin](https://github.com/uBlockOrigin/uAssets) | `recursos/filtros.bin` (compiladas) | GPL-3.0 |
| [Funciones y reemplazos de uBlock Origin](https://github.com/gorhill/uBlock) | `recursos/funciones.json` | GPL-3.0 |

Las listas y las funciones se obtienen de la copia que mantiene [Ghostery](https://github.com/ghostery/adblocker) (repositorio con licencia MPL-2.0). `filtros.bin` se genera con `brisa.exe --filtros recursos/filtros.bin`, que las descarga y las compila junto con las reglas propias de `src/privacidad.rs`. `funciones.json` se descarga en el mismo paso.

## Se descarga al usar el programa

| Componente | Licencia |
|---|---|
| [Lista de Peter Lowe](https://pgl.yoyo.org/adservers/) | [McRae General Public License](https://pgl.yoyo.org/license/), que prohíbe usos que den dinero |

No está en el repositorio ni en el programa, porque esa licencia no es compatible con la GPL. Cada equipo la descarga cuando se actualizan las listas.

## Dependencias de Rust

| Componente | Licencia |
|---|---|
| [`adblock`](https://github.com/brave/adblock-rust), de Brave | MPL-2.0 |
| `webview2-com` | MIT |
| `windows`, `serde_json`, `url`, `base64`, `percent-encoding` | MIT o Apache-2.0 |
| `psl` | MIT o Apache-2.0 |
| `flatbuffers` | Apache-2.0 |
| Componentes `icu_*` | Unicode-3.0 |

Es un resumen. La lista completa, con las indirectas, se obtiene con `cargo metadata`.

## Motor

Las páginas se muestran con [Microsoft Edge WebView2](https://developer.microsoft.com/microsoft-edge/webview2/), que forma parte de Windows y tiene sus propias condiciones. `WebView2Loader.dll` viene en el crate `webview2-com-sys` y se copia al compilar.

Los nombres de productos y sitios pertenecen a sus dueños. Brisa no está asociado con ninguno de ellos.
