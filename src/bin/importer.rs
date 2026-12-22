//! Importador de `DISTINTIVO_DGT_*.json` a Postgres.
//!
//! Uso: cargo run --release --bin importer -- data/DISTINTIVO_DGT_*.json
//!
//! Estrategia:
//!   1. Lee el JSON en streaming (objeto a objeto, sin cargar los GB en RAM).
//!   2. Hace COPY de los registros en una tabla de staging (sin restricciones).
//!   3. Mueve los datos a `dgt.vehiculo` resolviendo duplicados por matrícula.
//!
//! El script es re-ejecutable: vacía las tablas al empezar.

use anyhow::{bail, Context, Result};
use postgres::{Client, NoTls};
use serde::Deserialize;
use std::io::{BufRead, BufReader, Write};
use std::time::Instant;

const CONN: &str = "postgres://postgres:Postgres@127.0.0.1/dgt";

/// Sólo mapeamos los campos que interesan; serde ignora el resto de los 45.
#[derive(Debug, Deserialize)]
struct Registro {
    #[serde(rename = "MATRICULA")]
    matricula: Option<String>,
    #[serde(rename = "NOMBRE")]
    nombre: Option<String>,
    #[serde(rename = "APELLIDO1")]
    apellido1: Option<String>,
    #[serde(rename = "APELLIDO2")]
    apellido2: Option<String>,
    #[serde(rename = "DOI_TITULAR")]
    doi_titular: Option<String>,
    #[serde(rename = "MARCA")]
    marca: Option<String>,
    #[serde(rename = "MODELO")]
    modelo: Option<String>,
    #[serde(rename = "PROVINCIA")]
    provincia: Option<String>,
    #[serde(rename = "MUNICIPIO")]
    municipio: Option<String>,
    #[serde(rename = "LOCALIDAD")]
    localidad: Option<String>,
    #[serde(rename = "DOMICILIO_FISCAL")]
    domicilio_fiscal: Option<String>,
    #[serde(rename = "CODIGO_POSTAL")]
    codigo_postal: Option<String>,
    #[serde(rename = "FECHA_MATRICULACION")]
    fecha_matriculacion: Option<String>,
}

// --- Streaming del JSON -------------------------------------------------

/// Iterator perezoso sobre los objetos JSON dentro del array principal.
/// Extrae cada objeto por balanceo de llaves (respetando strings escapados).
struct ObjectReader<R: BufRead> {
    inner: R,
    started: bool,
    done: bool,
}

impl<R: BufRead> ObjectReader<R> {
    fn new(inner: R) -> Self {
        Self { inner, started: false, done: false }
    }

    /// Localiza el '[' inicial del array.
    fn skip_until_array(&mut self) -> Result<()> {
        loop {
            let mut buf = [0u8; 1];
            if self.inner.read_exact(&mut buf).is_err() {
                bail!("no se encontró el array JSON inicial");
            }
            if buf[0] == b'[' {
                return Ok(());
            }
        }
    }
}

impl<R: BufRead> Iterator for ObjectReader<R> {
    type Item = Result<String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        if !self.started {
            self.started = true;
            if let Err(e) = self.skip_until_array() {
                self.done = true;
                return Some(Err(e));
            }
        }

        // Saltar whitespace y comas hasta el siguiente '{' o el ']' final.
        loop {
            let mut buf = [0u8; 1];
            match self.inner.read_exact(&mut buf) {
                Ok(_) => match buf[0] {
                    b'{' => break,
                    b']' => {
                        self.done = true;
                        return None;
                    }
                    _ => continue,
                },
                Err(_) => {
                    self.done = true;
                    return None;
                }
            }
        }

        // Dentro de un objeto: acumular hasta balancear llaves.
        let mut obj = Vec::with_capacity(2048);
        obj.push(b'{');
        let mut depth = 1i32;
        let mut in_string = false;
        let mut escaped = false;

        loop {
            let mut buf = [0u8; 1];
            if self.inner.read_exact(&mut buf).is_err() {
                self.done = true;
                return Some(Err(anyhow::anyhow!("JSON truncado a mitad de objeto")));
            }
            let b = buf[0];
            obj.push(b);

            if escaped {
                escaped = false;
            } else if in_string {
                match b {
                    b'\\' => escaped = true,
                    b'"' => in_string = false,
                    _ => {}
                }
            } else {
                match b {
                    b'"' => in_string = true,
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(Ok(String::from_utf8_lossy(&obj).into_owned()));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

// --- COPY ---------------------------------------------------------------

/// Escapa un valor para el formato texto de COPY. NULL -> \N.
fn copy_field(v: &Option<String>, out: &mut Vec<u8>) {
    match v {
        None => out.extend_from_slice(b"\\N"),
        Some(s) => {
            for c in s.trim().chars() {
                match c {
                    '\\' => out.extend_from_slice(b"\\\\"),
                    '\t' => out.extend_from_slice(b"\\t"),
                    '\n' => out.extend_from_slice(b"\\n"),
                    '\r' => out.extend_from_slice(b"\\r"),
                    _ => {
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                    }
                }
            }
        }
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 2 {
        bail!("uso: importer <ruta/DISTINTIVO_DGT_*.json>");
    }
    let path = &args[1];
    let t0 = Instant::now();

    let file = std::fs::File::open(path).with_context(|| format!("abriendo {path}"))?;
    // Buffer grande: el fichero es de 3 GB.
    let reader = BufReader::with_capacity(1 << 20, file);

    let mut client = Client::connect(CONN, NoTls).context("conectando a Postgres")?;

    client
        .batch_execute("TRUNCATE dgt.vehiculo_stage; TRUNCATE dgt.vehiculo;")
        .context("truncando tablas")?;

    let mut copy = client
        .copy_in(
            "COPY dgt.vehiculo_stage \
             (matricula, nombre, apellido1, apellido2, doi_titular, \
              marca, modelo, provincia, municipio, localidad, \
              domicilio_fiscal, codigo_postal, fecha_matriculacion) \
             FROM STDIN WITH (FORMAT text)",
        )
        .context("iniciando COPY")?;

    let mut count: u64 = 0;
    let mut line: Vec<u8> = Vec::with_capacity(256);
    for obj in ObjectReader::new(reader) {
        let obj = obj?;
        let reg: Registro = serde_json::from_str(&obj)
            .with_context(|| format!("parseando registro nº {}", count + 1))?;

        line.clear();
        for field in [
            &reg.matricula,
            &reg.nombre,
            &reg.apellido1,
            &reg.apellido2,
            &reg.doi_titular,
            &reg.marca,
            &reg.modelo,
            &reg.provincia,
            &reg.municipio,
            &reg.localidad,
            &reg.domicilio_fiscal,
            &reg.codigo_postal,
            &reg.fecha_matriculacion,
        ] {
            copy_field(field, &mut line);
            line.push(b'\t');
        }
        line.pop(); // tab final -> fin de fila
        line.push(b'\n');
        copy.write_all(&line)?;
        count += 1;
        if count % 500_000 == 0 {
            eprintln!("  ... {} registros enviados ({:.1}s)", count, t0.elapsed().as_secs_f32());
        }
    }
    copy.finish().context("finalizando COPY")?;

    // Duplicados por matrícula: el último gana (UPDATE del ON CONFLICT).
    client
        .batch_execute(
            "INSERT INTO dgt.vehiculo \
             SELECT * FROM dgt.vehiculo_stage \
             ON CONFLICT (matricula) DO UPDATE SET nombre = EXCLUDED.nombre;",
        )
        .context("moviendo datos a dgt.vehiculo")?;
    client
        .batch_execute("TRUNCATE dgt.vehiculo_stage;")
        .context("limpiando staging")?;

    println!(
        "OK: {} registros procesados en {:.1}s",
        count,
        t0.elapsed().as_secs_f32()
    );
    Ok(())
}
