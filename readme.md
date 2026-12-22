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
build.rs                   Copia localizator.conf junto al ejecutable al compilar
localizator.conf           Configuración del servicio (IP/puerto de escucha)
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
PGPASSWORD=Postgres psql -h 127.0.0.1 -U postgres -d dgt -c 'ANALYZE dgt.vehiculo;'
```

## Puesta en marcha del servicio web

El servicio es el binario `target/release/web`. La **IP y el puerto de
escucha se configuran en el fichero `localizator.conf`**, que vive **con
los fuentes** en la raíz del proyecto y **se copia automáticamente junto
al ejecutable** (`target/release/localizator.conf`) al compilar, gracias
al script de build (`build.rs`). Si no existiera, el servicio lo crea
con los valores por defecto:

```ini
# Configuración del servicio Localizator
ip = 0.0.0.0
port = 8008
```

Por defecto el servicio queda en `http://127.0.0.1:8008` y requiere
autenticación básica para cualquier ruta.

### Arranque manual

```bash
cargo build --release          # sólo la primera vez o tras cambiar código
./target/release/web           # lee target/release/localizator.conf
```

Notas sobre el fichero de configuración:
- **Se edita en la raíz del proyecto** (`localizator.conf`, versionado en
  git); `cargo build` lo recopia al directorio del ejecutable.
- Formato `clave = valor`; líneas vacías y las que empiezan por `#` se
  ignoran. Claves admitidas: `ip` (dirección IP de escucha) y `port`
  (puerto TCP). Valores inválidos se ignoran con un aviso por consola
  y se usa el valor por defecto.
- El servicio lo lee del directorio del ejecutable (no del directorio de
  trabajo), así que se comporta igual sea cual sea el directorio desde
  el que se arranque (incluido systemd).
- Tras cambiar `localizator.conf` hay que recompilar (`cargo build
  --release`) para que la copia junto al binario se actualice.

Variables de entorno opcionales (valores por defecto entre paréntesis):

| Variable            | Descripción                          | Defecto        |
|---------------------|--------------------------------------|----------------|
| `LOCALIZATOR_USER`  | Usuario de autenticación básica      | `admin`        |
| `LOCALIZATOR_PASS`  | Contraseña de autenticación básica   | `localizator`  |

Ejemplo con credenciales personalizadas:

```bash
LOCALIZATOR_USER=pepe LOCALIZATOR_PASS=secreto ./target/release/web
```

### Arranque como servicio (systemd)

El servicio **ya está instalado y activado** en esta máquina
(`/etc/systemd/system/localizator.service`): arranca al inicio del sistema
y se reinicia automáticamente si cae.

Comandos útiles:

```bash
sudo systemctl status localizator      # comprobar que está activo
sudo systemctl restart localizator     # reiniciar (p.ej. tras recompilar o cambiar la conf)
sudo systemctl stop localizator        # parar
journalctl -u localizator -f           # ver el log en vivo
```

Contenido de la unit instalada:

```ini
[Unit]
Description=Localizator - buscador DGT
After=network.target postgresql.service

[Service]
Type=simple
User=picaderos
WorkingDirectory=/home/picaderos/projects/localizator
ExecStart=/home/picaderos/projects/localizator/target/release/web
Environment=LOCALIZATOR_USER=admin
Environment=LOCALIZATOR_PASS=localizator
Restart=on-failure
RestartSec=3

[Install]
WantedBy=multi-user.target
```

### Comprobación rápida

```bash
# Debe responder 401 sin credenciales...
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8008/

# ...y 200 con ellas.
curl -s -u admin:localizator -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8008/
```

### Notas de despliegue

- El servidor escucha en `127.0.0.1:8008`; si necesitas acceso desde otras
  máquinas, pon un proxy inverso delante (Nginx/Caddy) que aporte HTTPS y
  redirija al puerto configurado en localizator.conf — la basic auth viaja en claro sin TLS.
- La configuración de la conexión a Postgres está en la constante
  `DATABASE_URL` de `src/main.rs` (ahora
  `postgres://postgres:Postgres@127.0.0.1/dgt`).


# 3. Web en http://127.0.0.1:8008 (IP y puerto de target/release/localizator.conf)
./target/release/web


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





# Datos
## Cómo se sabe si está arrancado el servicio

```sh
pgrep -af 'release/web'        # ¿hay proceso?
ss -tlnp | grep 8008           # ¿en qué IP escucha realmente?
cat /tmp/localizator_web.log   # qué config leyó al arrancar
``` 

## Si cambiamos localizator.conf
__Flujo de trabajo a partir de ahora__: cambias código o `localizator.conf` → 

```sh
cargo build --release
sudo systemctl restart localizator
``` 


## Credenciales
User: admin
Pass: localizator





