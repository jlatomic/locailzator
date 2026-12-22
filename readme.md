# Localizator

Buscador web de titulares de vehículos (DISTINTIVO DGT) sobre PostgreSQL.
Stack: **Rust + axum + sqlx + askama** (web) y **Rust + postgres + COPY** (importador).

## Estructura

```
data/                      JSON original de la DGT (~3 GB)
sql/schema.sql             Esquema, tabla dgt.vehiculo (+ staging) e índices
src/main.rs                Web (axum): form Nombre/Apellido1/Apellido2/Matrícula
src/bin/importer.rs        Importador: streaming JSON -> COPY -> dgt.vehiculo
templates/index.html       Plantilla askama de formulario + resultados
```

## Puesta en marcha

```bash
# 1. BD y esquema
PGPASSWORD=Postgres psql -h 127.0.0.1 -U postgres -d postgres \
  -c 'CREATE DATABASE dgt;'
PGPASSWORD=Postgres psql -h 127.0.0.1 -U postgres -d dgt -f sql/schema.sql

# 2. Importar el JSON (re-ejecutable: vacía y recarga)
cargo build --release
./target/release/importer data/DISTINTIVO_DGT_202110041413.json

# 3. Web en http://127.0.0.1:8000
./target/release/web
```

## Notas

- **Autenticación básica**: usuario `admin` / contraseña `localizator`
  (configurables con las variables de entorno `LOCALIZATOR_USER` y
  `LOCALIZATOR_PASS`).
- **Tolerancia a tildes**: las búsquedas ignoran acentos y diéresis
  (GARCÍA = GARCIA, MUÑOZ = MUNOZ) mediante `f_unaccent()` en servidor
  (envoltorio IMMUTABLE de la extensión `unaccent`) y normalización del
  criterio en el cliente. Los índices trigram están construidos sobre
  `f_unaccent(col)` para que la búsqueda siga usando índices.
- El importador procesa el JSON en streaming (objeto a objeto) y usa `COPY`
  sobre una tabla staging; tras la carga resuelve duplicados de matrícula.
- Carga completa de referencia: 2.432.568 registros en ~4 min.
- Búsquedas con índices trigram (`pg_trgm`): ~15-200 ms sobre 2,4 M registros.
- Tras una carga masiva conviene ejecutar `ANALYZE dgt.vehiculo;`.
- El resultado se limita a 200 filas por consulta.
- Los datos incluyen datos personales (RGPD): la app ya exige autenticación
  básica, pero no exponerla a Internet sin HTTPS (la basic auth viaja en
  claro sin TLS).


