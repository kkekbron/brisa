//! Bloqueo de rastreadores: motor de filtros (adblock-rust, el de Brave) y reglas propias.

use std::collections::HashSet;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::resources::{MimeType, PermissionMask, Resource, ResourceType};
use adblock::Engine;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde_json::Value;

/// Motor ya compilado que viaja dentro del programa, para proteger desde la primera página.
static DE_FABRICA: &[u8] = include_bytes!("../recursos/filtros.bin");
/// Funciones de uBlock Origin que usan las reglas `##+js(...)` y los reemplazos inofensivos de rastreadores.
static FUNCIONES_DE_FABRICA: &[u8] = include_bytes!("../recursos/funciones.json");
const FUNCIONES: &str = "ublock-origin/resources.json";
/// Permiso que solo reciben las listas de uBlock Origin, para usar las funciones `trusted-`.
const CONFIABLE: PermissionMask = PermissionMask::from_bits(1);
/// Sitios donde las reglas deben correr antes que la página para quitar los anuncios del video.
const VIDEO: [&str; 8] = [
    "www.youtube.com", "m.youtube.com", "music.youtube.com", "www.youtube-nocookie.com", "tv.youtube.com",
    "www.twitch.tv", "m.twitch.tv", "player.twitch.tv",
];
/// Las listas no tienen reglas para los anuncios de video de Twitch: este código es propio.
const TWITCH: &str = include_str!("../recursos/twitch.js");

const SIN_CONSOLA: u32 = 0x0800_0000;
const ORIGEN: &str = "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets";
/// Reglas propias. Los trozos de video de YouTube no se bloquean nunca: sin ellos no hay reproducción.
/// `get_watch` es lo que YouTube pide al pasar de un video a otro; trae los anuncios del siguiente.
const PROPIAS: &str = "@@||googlevideo.com/videoplayback$domain=youtube.com|youtube-nocookie.com
www.youtube.com,m.youtube.com,music.youtube.com##+js(json-prune-fetch-response, [].playerResponse.adPlacements [].playerResponse.adSlots [].playerResponse.playerAds playerResponse.adPlacements playerResponse.adSlots playerResponse.playerAds, , propsToMatch, /get_watch?)
";
/// Su licencia no permite usos que den dinero: no viaja dentro del programa, cada equipo la descarga al actualizar.
const PETER_LOWE: &str = "peter-lowe/serverlist.txt";
const LISTAS: [&str; 13] = [
    "easylist/easylist.txt",
    "easylist/easyprivacy.txt",
    "ublock-origin/badware.txt",
    "ublock-origin/filters-2020.txt",
    "ublock-origin/filters-2021.txt",
    "ublock-origin/filters-2022.txt",
    "ublock-origin/filters-2023.txt",
    "ublock-origin/filters-2024.txt",
    "ublock-origin/filters.txt",
    "ublock-origin/privacy.txt",
    "ublock-origin/quick-fixes.txt",
    "ublock-origin/resource-abuse.txt",
    "ublock-origin/unbreak.txt",
];

fn descargar(archivo: &str) -> Result<Vec<u8>, String> {
    // curl viene con Windows: evita sumar un cliente HTTPS completo al programa.
    let r = Command::new(r"C:\Windows\System32\curl.exe")
        .args(["-fsSL", "--proto", "=https", "--max-time", "60", "--max-filesize", "40000000"])
        .arg(format!("{ORIGEN}/{archivo}"))
        .creation_flags(SIN_CONSOLA)
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if r.status.success() { Ok(r.stdout) } else { Err(format!("{archivo}: {}", String::from_utf8_lossy(&r.stderr).trim())) }
}

fn escribir(destino: &Path, datos: &[u8]) -> Result<(), String> {
    let temporal = destino.with_extension("tmp");
    std::fs::write(&temporal, datos).and_then(|()| std::fs::rename(&temporal, destino)).map_err(|e| e.to_string())
}

/// `de_fabrica` prepara las que viajan dentro del programa.
/// Descarga las listas y las funciones, y las deja listas para usar. Las funciones van junto a `destino`.
pub fn construir(destino: &Path, de_fabrica: bool) -> Result<(), String> {
    let mut filtros = FilterSet::new(false);
    filtros.add_filter_list(PROPIAS.to_owned(), ParseOptions::default());
    for lista in LISTAS.into_iter().chain((!de_fabrica).then_some(PETER_LOWE)) {
        let texto = String::from_utf8_lossy(&descargar(lista)?).into_owned();
        let permissions = if lista.starts_with("ublock-origin/") { CONFIABLE } else { PermissionMask::default() };
        filtros.add_filter_list(decodificar(&texto), ParseOptions { permissions, ..Default::default() });
    }
    let datos = Engine::new_with_filter_set(filtros).serialize();
    let funciones = descargar(FUNCIONES)?;
    if datos.len() < 500_000 || leer_funciones(&funciones).is_none() {
        return Err("las listas llegaron incompletas".into());
    }
    escribir(&destino.with_file_name("funciones.json"), &funciones)?;
    escribir(destino, &datos)
}

/// Las listas de Ghostery traen codificados (%20, %22) los argumentos de `##+js(...)`, y adblock-rust los usa tal cual.
fn decodificar(lista: &str) -> String {
    lista.lines().map(|l| decodificar_regla(l).unwrap_or_else(|| l.to_owned()) + "\n").collect()
}

fn decodificar_regla(linea: &str) -> Option<String> {
    let inicio = linea.find("#+js(")? + 5;
    let dentro = linea[inicio..].strip_suffix(')').filter(|d| d.contains('%'))?;
    let args: Vec<String> = dentro.split(',').map(|a| {
        let a = a.trim();
        let claro = percent_encoding::percent_decode_str(a).decode_utf8_lossy();
        if claro == a {
            return a.to_owned();
        }
        // Entre comillas, las comas y las comillas del argumento no se confunden con las de la regla.
        match ['\'', '"', '`'].into_iter().find(|&c| !claro.contains(c) && !claro.ends_with('\\')) {
            Some(c) => format!("{c}{claro}{c}"),
            None => claro.replace(',', "\\,"),
        }
    }).collect();
    Some(format!("{}{})", &linea[..inicio], args.join(", ")))
}

/// Pasa las funciones del formato de Ghostery al de adblock-rust.
fn leer_funciones(datos: &[u8]) -> Option<Vec<Resource>> {
    let v: Value = serde_json::from_slice(datos).ok()?;
    let textos = |x: &Value| x.as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_owned)).collect::<Vec<_>>();
    let mut todo = Vec::new();
    for f in v["scriptlets"].as_array()? {
        let name = f["name"].as_str()?.to_owned();
        let es_parte = name.ends_with(".fn");
        todo.push(Resource {
            kind: ResourceType::Mime(if es_parte { MimeType::FnJavascript } else { MimeType::ApplicationJavascript }),
            content: BASE64_STANDARD.encode(f["body"].as_str()?),
            aliases: textos(&f["aliases"]),
            dependencies: textos(&f["dependencies"]),
            permission: if name.starts_with("trusted-") { CONFIABLE } else { PermissionMask::default() },
            name,
        });
    }
    for f in v["redirects"].as_array()? {
        let (tipo, en_base64) = f["contentType"].as_str()?.split_once(';').map_or((f["contentType"].as_str()?, false), |(t, c)| (t, c.starts_with("base64")));
        let cuerpo = f["body"].as_str()?;
        todo.push(Resource {
            name: f["name"].as_str()?.to_owned(),
            aliases: textos(&f["aliases"]),
            kind: ResourceType::Mime(MimeType::from(std::borrow::Cow::Owned(tipo.to_owned()))),
            content: if en_base64 { cuerpo.to_owned() } else { BASE64_STANDARD.encode(cuerpo) },
            dependencies: Vec::new(),
            permission: PermissionMask::default(),
        });
    }
    (todo.len() > 50).then_some(todo)
}

/// Qué hacer con una petición.
#[derive(Debug, PartialEq)]
pub enum Fallo {
    Pasa,
    Bloquea,
    /// Se responde con una versión vacía, para que la página no falle. (tipo, contenido)
    Reemplaza(String, Vec<u8>),
}

pub fn host_de(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_lowercase)).unwrap_or_default()
}

/// Dominio registrable (bbc.co.uk), o el host si es una IP o un equipo de la red local.
pub fn sitio_de(url: &str) -> String {
    let host = host_de(url);
    if host.starts_with('[') || host.parse::<std::net::Ipv4Addr>().is_ok() {
        return host;
    }
    psl::domain_str(&host).map(str::to_owned).unwrap_or(host)
}

pub struct Privacidad {
    motor: Engine,
    /// Sitios donde el usuario apagó la protección.
    pub excepciones: HashSet<String>,
    /// Sitios que no funcionaron con HTTPS en esta sesión.
    pub sin_https: HashSet<String>,
}

impl Privacidad {
    pub fn nueva(guardado: &Path, excepciones: HashSet<String>) -> Self {
        let mut p = Self { motor: Engine::default(), excepciones, sin_https: HashSet::new() };
        p.cargar(guardado);
        p
    }

    pub fn cargar(&mut self, guardado: &Path) {
        let mut motor = Engine::default();
        let listo = std::fs::read(guardado).is_ok_and(|d| motor.deserialize(&d).is_ok());
        if !listo && motor.deserialize(DE_FABRICA).is_err() {
            eprintln!("No hay filtros válidos: se navega sin bloqueo");
        }
        let funciones = std::fs::read(guardado.with_file_name("funciones.json")).ok().filter(|_| listo).and_then(|d| leer_funciones(&d));
        motor.use_resources(funciones.or_else(|| leer_funciones(FUNCIONES_DE_FABRICA)).unwrap_or_default());
        self.motor = motor;
    }

    pub fn protegido(&self, url: &str) -> bool {
        !self.excepciones.contains(&sitio_de(url))
    }

    /// `pagina` es la que se ve en la pestaña; `origen`, el marco que hace la petición.
    pub fn revisar(&self, url: &str, pagina: &str, origen: &str, tipo: &str) -> Fallo {
        if !self.protegido(pagina) {
            return Fallo::Pasa;
        }
        let origen = if origen.starts_with("http") { origen } else { pagina };
        let Ok(peticion) = Request::new(url, origen, tipo, "GET") else { return Fallo::Pasa };
        let r = self.motor.check_network_request(&peticion);
        if !r.should_block() {
            return Fallo::Pasa;
        }
        r.redirect
            .and_then(|d| {
                let (tipo, datos) = d.strip_prefix("data:")?.split_once(";base64,")?;
                Some(Fallo::Reemplaza(tipo.to_owned(), BASE64_STANDARD.decode(datos).ok()?))
            })
            .unwrap_or(Fallo::Bloquea)
    }

    /// Código que corre antes que la página en los sitios de `VIDEO`, también si están incrustados en otra.
    pub fn guion_video(&self) -> String {
        let mut js = String::from("(()=>{const sitios={");
        for host in VIDEO {
            let url = format!("https://{host}/watch");
            if self.protegido(&url) {
                let codigo = self.motor.url_cosmetic_resources(&url).injected_script;
                let propio = if host.ends_with("twitch.tv") { TWITCH } else { "" };
                js.push_str(&format!("{}(){{{codigo}\n{propio}\n}},", Value::from(host)));
            }
        }
        js.push_str("};if(Object.hasOwn(sitios,location.hostname))sitios[location.hostname]();})();");
        js
    }

    /// Estilos para ocultar los huecos de los anuncios.
    pub fn cosmetica(&self, url: &str) -> Option<String> {
        if !url.starts_with("http") || !self.protegido(url) {
            return None;
        }
        let r = self.motor.url_cosmetic_resources(url);
        if r.hide_selectors.is_empty() {
            return None;
        }
        // Una regla por selector: uno mal formado no anula a los demás.
        Some(r.hide_selectors.iter().map(|s| format!("{s}{{display:none!important}}\n")).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Privacidad {
        fn bloquear(&self, url: &str, pagina: &str, origen: &str, tipo: &str) -> bool {
            self.revisar(url, pagina, origen, tipo) != Fallo::Pasa
        }
    }

    #[test]
    fn sitios() {
        for (url, esperado) in [
            ("https://www.bbc.co.uk/x", "bbc.co.uk"),
            ("http://192.168.1.50:80/", "192.168.1.50"),
            ("http://servidor/", "servidor"),
            ("http://b.test:99/", "b.test"),
            ("", ""),
        ] {
            assert_eq!(sitio_de(url), esperado, "{url}");
        }
    }

    #[test]
    fn bloquea_y_respeta_excepciones() {
        let mut p = Privacidad::nueva(Path::new("no-existe"), HashSet::new());
        let rastreador = "https://sb.scorecardresearch.com/beacon.js";
        assert!(p.bloquear(rastreador, "https://www.emol.com/", "", "script"));
        assert!(!p.bloquear("https://rr1---sn-x.googlevideo.com/videoplayback?expire=171&ei=x", "https://www.youtube.com/watch", "", "xmlhttprequest"));
        assert!(!p.bloquear("https://es.wikipedia.org/a.js", "https://es.wikipedia.org/", "", "script"));
        p.excepciones.insert("emol.com".into());
        assert!(!p.bloquear(rastreador, "https://www.emol.com/", "", "script"));
    }

    #[test]
    fn decodifica_argumentos() {
        for (regla, esperado) in [
            ("a.com##+js(set, x, 1)", "a.com##+js(set, x, 1)"),
            ("a.com##+js(p, a%20b, , c)", "a.com##+js(p, 'a b', , c)"),
            ("a.com##+js(p, %22a%22%2C%27)", "a.com##+js(p, `\"a\",'`)"),
            ("a.com##.x%20", "a.com##.x%20"),
        ] {
            assert_eq!(decodificar(regla).trim_end(), esperado);
        }
    }

    #[test]
    fn reglas_de_youtube() {
        let mut p = Privacidad::nueva(Path::new("no-existe"), HashSet::new());
        let js = p.guion_video();
        for f in ["adPlacements", "ytInitialPlayerResponse.adSlots", "no_ads"] {
            assert!(js.contains(f), "falta {f}");
        }
        assert!(js.contains("playerResponse.adPlacements playerResponse.playerAds") && js.contains("get_watch"));
        assert!(!js.contains("%20") && !js.contains("%22adPlacements"));
        assert!(js.contains("archiveVideo"));
        p.excepciones.insert("youtube.com".into());
        assert!(!p.guion_video().contains("\"www.youtube.com\"()"));
    }
}
