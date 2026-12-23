//! Localizator: buscador de titulares de vehículos DGT.
//!
//! Formulario con Nombre / Apellido1 / Apellido2 / Matrícula y tabla de
//! resultados (0 o N registros) servida con axum + sqlx + askama.

use askama_axum::Template;
use axum::{
    extract::{Form, Query, Request, State},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde::Deserialize;
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

const DATABASE_URL: &str = "postgres://postgres:Postgres@127.0.0.1/dgt";
const MAX_RESULTADOS: usize = 200;

/// Configuración del servidor, leída del fichero `localizator.conf`
/// situado junto al ejecutable. Claves admitidas: `ip`, `port`.
#[derive(Debug)]
struct Config {
    ip: IpAddr,
    port: u16,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            ip: "127.0.0.1".parse().expect("ip por defecto válida"),
            port: 8008,
        }
    }
}

impl Config {
    /// Ruta esperada del fichero de configuración: junto al ejecutable.
    fn path() -> PathBuf {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("localizator.conf")))
            .unwrap_or_else(|| PathBuf::from("localizator.conf"))
    }

    /// Carga la configuración; si el fichero no existe, lo crea con los
    /// valores por defecto. Las claves desconocidas se ignoran.
    fn load() -> Self {
        let path = Self::path();
        let mut cfg = Config::default();

        let Ok(content) = std::fs::read_to_string(&path) else {
            let def = "# Configuración del servicio Localizator\nip = 127.0.0.1\nport = 8008\n";
            if std::fs::write(&path, def).is_ok() {
                println!("Config no encontrada: creado {} con valores por defecto", path.display());
            } else {
                println!("Config no encontrada y no se puede crear {}; usando valores por defecto", path.display());
            }
            return cfg;
        };

        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            match key {
                "ip" => match value.parse::<IpAddr>() {
                    Ok(ip) => cfg.ip = ip,
                    Err(_) => eprintln!("Config: ip inválida '{value}', se ignora"),
                },
                "port" => match value.parse::<u16>() {
                    Ok(port) => cfg.port = port,
                    Err(_) => eprintln!("Config: port inválido '{value}', se ignora"),
                },
                other => eprintln!("Config: clave desconocida '{other}', se ignora"),
            }
        }
        cfg
    }
}

// Autenticación básica: credenciales SOLO desde entorno, sin valores por defecto.
// La contraseña debe tener al menos MIN_PASS_LEN caracteres (se valida en el arranque).
const MIN_PASS_LEN: usize = 20;

fn credentials() -> anyhow::Result<(String, String)> {
    let user = std::env::var("LOCALIZATOR_USER").map_err(|_| {
        anyhow::anyhow!("Falta LOCALIZATOR_USER: la app no arranca sin credenciales explícitas")
    })?;
    let pass = std::env::var("LOCALIZATOR_PASS").map_err(|_| {
        anyhow::anyhow!("Falta LOCALIZATOR_PASS: la app no arranca sin credenciales explícitas")
    })?;
    if user.is_empty() {
        anyhow::bail!("LOCALIZATOR_USER no puede estar vacío");
    }
    if pass.len() < MIN_PASS_LEN {
        anyhow::bail!(
            "LOCALIZATOR_PASS debe tener al menos {MIN_PASS_LEN} caracteres (tiene {}); genera una larga, p. ej.: openssl rand -base64 24",
            pass.len()
        );
    }
    Ok((user, pass))
}

/// Comparación en tiempo constante para evitar ataques de timing.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

async fn auth(req: Request, next: Next) -> Response {
    let Ok((user, pass)) = credentials() else {
        // No debería ocurrir: main() valida antes de escuchar.
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Credenciales no configuradas.",
        )
            .into_response();
    };
    let expected = format!("Basic {}", B64.encode(format!("{user}:{pass}")));
    let ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|v| ct_eq(v.as_bytes(), expected.as_bytes()))
        .unwrap_or(false);
    if ok {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [("WWW-Authenticate", "Basic realm=\"localizator\"")],
            "Autenticación requerida.",
        )
            .into_response()
    }
}

/// Normaliza texto quitando tildes y diéresis (GARCÍA -> GARCIA, MUÑOZ -> MUNOZ).
fn sin_tildes(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            'Á' | 'À' | 'Ä' | 'Â' | 'Ã' => 'A',
            'É' | 'È' | 'Ë' | 'Ê' => 'E',
            'Í' | 'Ì' | 'Ï' | 'Î' => 'I',
            'Ó' | 'Ò' | 'Ö' | 'Ô' | 'Õ' => 'O',
            'Ú' | 'Ù' | 'Ü' | 'Û' => 'U',
            'Ñ' => 'N',
            'Ç' => 'C',
            c => c,
        })
        .collect()
}

#[derive(Debug, Deserialize, Default)]
struct Busqueda {
    nombre: Option<String>,
    apellido1: Option<String>,
    apellido2: Option<String>,
    matricula: Option<String>,
}

#[derive(Debug)]
struct Resultado {
    matricula: String,
    nombre: Option<String>,
    apellido1: Option<String>,
    apellido2: Option<String>,
    marca: Option<String>,
    modelo: Option<String>,
    provincia: Option<String>,
    municipio: Option<String>,
    localidad: Option<String>,
    domicilio_fiscal: Option<String>,
    codigo_postal: Option<String>,
}

#[derive(Template)]
#[template(path = "index.html")]
struct PaginaResultados {
    nombre: String,
    apellido1: String,
    apellido2: String,
    matricula: String,
    resultados: Vec<Resultado>,
    truncado: bool,
    error: Option<String>,
    buscado: bool,
}

fn pagina_vacia(b: &Busqueda, error: Option<String>, buscado: bool) -> PaginaResultados {
    let limpiar = |s: &Option<String>| {
        s.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("").to_string()
    };
    PaginaResultados {
        nombre: limpiar(&b.nombre),
        apellido1: limpiar(&b.apellido1),
        apellido2: limpiar(&b.apellido2),
        matricula: limpiar(&b.matricula),
        resultados: Vec::new(),
        truncado: false,
        error,
        buscado,
    }
}

/// Página inicial: formulario vacío.
async fn index() -> impl IntoResponse {
    pagina_vacia(&Busqueda::default(), None, false)
}

async fn buscar_query(State(pool): State<PgPool>, Query(b): Query<Busqueda>) -> impl IntoResponse {
    render_busqueda(&pool, b).await
}

async fn buscar_form(State(pool): State<PgPool>, Form(b): Form<Busqueda>) -> impl IntoResponse {
    render_busqueda(&pool, b).await
}

async fn render_busqueda(pool: &PgPool, b: Busqueda) -> axum::response::Response {
    let limpiar = |s: &Option<String>| {
        s.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("").to_string()
    };
    let nombre = sin_tildes(&limpiar(&b.nombre));
    let apellido1 = sin_tildes(&limpiar(&b.apellido1));
    let apellido2 = sin_tildes(&limpiar(&b.apellido2));
    let matricula = sin_tildes(&limpiar(&b.matricula));

    if nombre.is_empty() && apellido1.is_empty() && apellido2.is_empty() && matricula.is_empty() {
        let mut page = pagina_vacia(&b, None, false);
        page.error = Some("Introduce al menos un criterio de búsqueda.".into());
        return page.into_response();
    }

    // Consulta parametrizada: sólo se filtra por los criterios rellenados.
    let like = |s: &str| format!("%{s}%");
    let sql = format!(
        "SELECT matricula, nombre, apellido1, apellido2, marca, modelo, \
                provincia, municipio, localidad, domicilio_fiscal, codigo_postal \
         FROM dgt.vehiculo \
         WHERE f_unaccent(nombre) ILIKE $1 AND f_unaccent(apellido1) ILIKE $2 \
           AND f_unaccent(apellido2) ILIKE $3 AND f_unaccent(matricula) ILIKE $4 \
         ORDER BY apellido1, apellido2, nombre, matricula \
         LIMIT {}",
        MAX_RESULTADOS + 1
    );

    let q = sqlx::query_as::<
        _,
        (
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        ),
    >(&sql)
    .bind(like(&nombre))
    .bind(like(&apellido1))
    .bind(like(&apellido2))
    .bind(like(&matricula));

    let page = match q.fetch_all(pool).await {
        Ok(rows) => {
            let truncado = rows.len() > MAX_RESULTADOS;
            let resultados = rows
                .into_iter()
                .take(MAX_RESULTADOS as usize)
                .map(|r| Resultado {
                    matricula: r.0,
                    nombre: r.1,
                    apellido1: r.2,
                    apellido2: r.3,
                    marca: r.4,
                    modelo: r.5,
                    provincia: r.6,
                    municipio: r.7,
                    localidad: r.8,
                    domicilio_fiscal: r.9,
                    codigo_postal: r.10,
                })
                .collect();
            PaginaResultados {
                nombre,
                apellido1,
                apellido2,
                matricula,
                resultados,
                truncado,
                error: None,
                buscado: true,
            }
        }
        Err(e) => pagina_vacia(
            &b,
            Some(format!("Error consultando la base de datos: {e}")),
            true,
        ),
    };

    page.into_response()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cfg = Config::load();
    println!(
        "Config: {}:{} (fichero {})",
        cfg.ip,
        cfg.port,
        Config::path().display()
    );

    // Validar credenciales ANTES de abrir el puerto: si falta o es débil, no arrancar.
    let (user, _pass) = credentials()?;
    println!("Auth: usuario '{}' (contraseña desde LOCALIZATOR_PASS)", user);

    let pool = PgPoolOptions::new().max_connections(5).connect(DATABASE_URL).await?;

    let app = Router::new()
        .route("/", get(index))
        .route("/buscar", get(buscar_query).post(buscar_form))
        .layer(middleware::from_fn(auth))
        .with_state(pool);

    let addr = SocketAddr::new(cfg.ip, cfg.port);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("Localizator escuchando en http://{addr}");
    axum::serve(listener, app).await?;
    Ok(())
}
