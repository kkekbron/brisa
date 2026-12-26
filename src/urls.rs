use url::Url;

/// Buscadores disponibles (id, nombre, url)
pub const BUSCADORES: [(&str, &str, &str); 3] = [
    ("duckduckgo", "DuckDuckGo", "https://duckduckgo.com/?q="),
    ("brave", "Brave Search", "https://search.brave.com/search?q="),
    ("startpage", "Startpage", "https://www.startpage.com/sp/search?query="),
];

/// Devuelve la url del buscador, o la de duckduckgo si el id no existe.
pub fn url_buscador(id: &str) -> &'static str {
    BUSCADORES
        .iter()
        .find(|&&(bid, _, _)| bid == id)
        .map(|&(_, _, url)| url)
        .unwrap_or("https://duckduckgo.com/?q=")
}

/// Equipos de la red local: no se fuerzan a HTTPS.
pub fn es_local(host: &str) -> bool {
    let h = host.to_lowercase();
    let h = h.trim_matches(['[', ']']);
    if h.is_empty() {
        return false;
    }
    if h.contains(':') {
        return h == "::1" || h.starts_with("fc") || h.starts_with("fd") 
            || h.starts_with("fe8") || h.starts_with("fe9") 
            || h.starts_with("fea") || h.starts_with("feb");
    }
    if !h.contains('.') {
        return true;
    }
    // Comprobación de sufijos locales
    let locales = ["local", "localhost", "lan", "home", "internal", "test", "home.arpa"];
    for sufijo in locales {
        if h.ends_with(sufijo) {
            // Verificar que sea un sufijo de dominio completo (ej: .local)
            if h.len() > sufijo.len() && h.chars().nth(h.len() - sufijo.len() - 1) == Some('.') {
                return true;
            }
        }
    }

    // Comprobación de IP privada
    let partes: Vec<&str> = h.split('.').collect();
    if partes.len() == 4 {
        let octetos: Vec<u8> = partes
            .iter()
            .filter_map(|p| p.parse::<u8>().ok())
            .collect();
        
        if octetos.len() == 4 {
            let a = octetos[0];
            let b = octetos[1];
            return a == 10 
                || a == 127 
                || (a == 192 && b == 168) 
                || (a == 172 && b >= 16 && b <= 31) 
                || (a == 169 && b == 254);
        }
    }
    false
}

const RASTREO: [&str; 23] = [
    "gclid", "gclsrc", "dclid", "gbraid", "wbraid", "fbclid", "msclkid", "yclid", "ysclid", "twclid", "ttclid", "igshid",
    "mc_eid", "mkt_tok", "_hsenc", "_hsmi", "vero_id", "oly_anon_id", "oly_enc_id", "s_cid", "li_fat_id", "epik", "srsltid",
];

/// Quita los parámetros de seguimiento. Devuelve el mismo texto si no había ninguno.
pub fn limpiar_url(url_str: &str) -> String {
    if !url_str.contains('?') {
        return url_str.to_string();
    }
    let u = match Url::parse(url_str) {
        Ok(parsed) => parsed,
        Err(_) => return url_str.to_string(),
    };

    let Some(consulta) = u.query() else { return url_str.to_string() };

    // Se filtra el texto tal cual, sin decodificar, para no alterar los demás parámetros.
    let partes: Vec<&str> = consulta.split('&').collect();
    let quedan: Vec<&str> = partes
        .iter()
        .copied()
        .filter(|p| {
            let clave = p.split('=').next().unwrap_or("").to_lowercase();
            !clave.starts_with("utm_") && !RASTREO.contains(&clave.as_str())
        })
        .collect();
    if quedan.len() == partes.len() {
        return url_str.to_string();
    }
    let mut limpia = u.clone();
    limpia.set_query((!quedan.is_empty()).then(|| quedan.join("&")).as_deref());
    limpia.into()
}

/// Codifica texto igual a encodeURIComponent de JS.
pub fn codificar(texto: &str) -> String {
    let mut resultado = String::new();
    for b in texto.as_bytes() {
        let c = *b as char;
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' || c == '!' || c == '~' || c == '*' || c == '\'' || c == '(' || c == ')' {
            resultado.push(c);
        } else {
            resultado.push_str(&format!("%{:02X}", b));
        }
    }
    resultado
}

/// Convierte lo escrito en la barra en una dirección o en una búsqueda.
pub fn interpretar(texto: &str, buscador: &str) -> Option<String> {
    let t = texto.trim();
    if t.is_empty() {
        return None;
    }

    let buscar = || -> String {
        format!("{}{}", url_buscador(buscador), codificar(t))
    };

    // Ruta de Windows: C:\carpeta\archivo
    let b = t.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') {
        return Some(Url::from_file_path(t).map_or_else(|()| buscar(), String::from));
    }

    // Caso protocolos conocidos
    let t_lower = t.to_lowercase();
    if t_lower.starts_with("http://") || t_lower.starts_with("https://") || t_lower.starts_with("file://") {
        return match Url::parse(t) {
            Ok(u) => Some(u.to_string()),
            Err(_) => Some(buscar()),
        };
    }

    // Si tiene espacios, es búsqueda
    if t.chars().any(|c| c.is_whitespace()) {
        return Some(buscar());
    }

    let autoridad = t.split(['/', '?', '#']).next().unwrap_or("");
    if autoridad.contains('@') {
        return Some(buscar());
    }
    let (host, puerto) = match autoridad.rsplit_once(':') {
        Some((h, p)) if !autoridad.ends_with(']') => (h, Some(p)),
        _ => (autoridad, None),
    };
    if puerto.is_some_and(|p| p.parse::<u16>().is_err()) {
        return Some(buscar());
    }
    let es_ip = host.parse::<std::net::Ipv4Addr>().is_ok() || (host.starts_with('[') && host.ends_with(']'));
    // La última parte de un dominio son letras: "3.14" es una búsqueda.
    let es_dominio = host.trim_end_matches('.').rsplit_once('.').is_some_and(|(antes, fin)| {
        antes.split('.').all(|p| !p.is_empty())
            && ((fin.chars().count() >= 2 && fin.chars().all(char::is_alphabetic)) || fin.starts_with("xn--"))
    });
    let equipo_con_puerto = puerto.is_some()
        && !host.is_empty()
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !(es_ip || es_dominio || equipo_con_puerto || host.eq_ignore_ascii_case("localhost")) {
        return Some(buscar());
    }
    let esquema = if es_local(host) { "http" } else { "https" };
    Some(Url::parse(&format!("{esquema}://{t}")).map_or_else(|_| buscar(), String::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_es_local() {
        let casos = [
            ("localhost", true),
            ("servidor", true),
            ("192.168.1.50", true),
            ("10.0.0.1", true),
            ("172.16.0.1", true),
            ("169.254.1.1", true),
            ("impresora.local", true),
            ("[::1]", true),
            ("172.32.0.1", false),
            ("8.8.8.8", false),
            ("ejemplo.cl", false),
            ("", false),
        ];

        for (entrada, esperado) in casos {
            assert_eq!(es_local(entrada), esperado, "Error con: {}", entrada);
        }
    }

    #[test]
    fn test_limpiar_url() {
        let casos = [
            ("https://ejemplo.com/?utm_source=news", "https://ejemplo.com/"),
            ("https://ejemplo.com/?fbclid=123", "https://ejemplo.com/"),
            ("https://ejemplo.com/?gclid=abc", "https://ejemplo.com/"),
            ("https://ejemplo.com/?id=1&utm_source=x&ref=y&gclid=z", "https://ejemplo.com/?id=1&ref=y"),
            ("https://ejemplo.com/", "https://ejemplo.com/"),
            ("https://ejemplo.com/?utm_source=x#seccion", "https://ejemplo.com/#seccion"),
            ("texto con ? sin formato", "texto con ? sin formato"),
            ("https://ejemplo.com/?nombre=Juan%20Perez", "https://ejemplo.com/?nombre=Juan%20Perez"),
            ("https://ejemplo.com/?a=1%262&solo&utm_id=3", "https://ejemplo.com/?a=1%262&solo"),
        ];

        for (entrada, esperado) in casos {
            assert_eq!(limpiar_url(entrada), esperado, "Error con: {}", entrada);
        }
    }

    #[test]
    fn test_interpretar() {
        let casos = [
            ("ejemplo.cl", "https://ejemplo.cl/", "duckduckgo"),
            ("192.168.1.50", "http://192.168.1.50/", "duckduckgo"),
            ("localhost:3000", "http://localhost:3000/", "duckduckgo"),
            ("servidor:8080/a", "http://servidor:8080/a", "duckduckgo"),
            ("hola mundo", "https://duckduckgo.com/?q=hola%20mundo", "duckduckgo"),
            ("clima", "https://duckduckgo.com/?q=clima", "duckduckgo"),
            ("javascript:alert(1)", "https://duckduckgo.com/?q=javascript%3Aalert(1)", "duckduckgo"),
            ("HTTPS://Ejemplo.cl/A", "https://ejemplo.cl/A", "duckduckgo"),
            ("3.14", "https://duckduckgo.com/?q=3.14", "duckduckgo"),
            ("a.b@c.cl", "https://duckduckgo.com/?q=a.b%40c.cl", "duckduckgo"),
            ("[::1]:80", "http://[::1]/", "duckduckgo"),
            ("C:\\a b\\c.pdf", "file:///C:/a%20b/c.pdf", "duckduckgo"),
            ("brave_test", "https://search.brave.com/search?q=brave_test", "brave"),
        ];

        for (entrada, esperado, buscador) in casos {
            let resultado = interpretar(entrada, buscador);
            assert_eq!(resultado, Some(esperado.to_string()), "Error con: {}", entrada);
        }

        assert_eq!(interpretar("", "duckduckgo"), None);
    }
}
