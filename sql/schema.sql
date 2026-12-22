-- Esquema y tabla principal de vehículos (DISTINTIVO DGT).
CREATE SCHEMA IF NOT EXISTS dgt;

-- Sólo los campos de interés para la búsqueda y la ficha.
CREATE TABLE IF NOT EXISTS dgt.vehiculo (
    matricula           TEXT PRIMARY KEY,
    nombre              TEXT,
    apellido1           TEXT,
    apellido2           TEXT,
    doi_titular         TEXT,
    marca               TEXT,
    modelo              TEXT,
    provincia           TEXT,
    municipio           TEXT,
    localidad           TEXT,
    domicilio_fiscal    TEXT,
    codigo_postal       TEXT,
    fecha_matriculacion TEXT
);

-- Tabla temporal de carga (usada por scripts/importer.rs, sin restricciones).
CREATE TABLE IF NOT EXISTS dgt.vehiculo_stage (
    LIKE dgt.vehiculo INCLUDING DEFAULTS
);

CREATE INDEX IF NOT EXISTS idx_vehiculo_nombre
    ON dgt.vehiculo (nombre);
CREATE INDEX IF NOT EXISTS idx_vehiculo_apellido1
    ON dgt.vehiculo (apellido1);
CREATE INDEX IF NOT EXISTS idx_vehiculo_apellido2
    ON dgt.vehiculo (apellido2);
CREATE INDEX IF NOT EXISTS idx_vehiculo_apellidos_nombre
    ON dgt.vehiculo (apellido1, apellido2, nombre);

-- Índices trigram para búsquedas ILIKE '%...%' (requiere pg_trgm).
-- Se indexa la versión sin tildes (f_unaccent) para tolerar
-- búsquedas con o sin acentos (MUÑOZ/MUNOZ, GARCÍA/GARCIA...).
CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE EXTENSION IF NOT EXISTS unaccent;

-- Envoltorio IMMUTABLE de unaccent (requerido para indexar).
CREATE OR REPLACE FUNCTION f_unaccent(text) RETURNS text
LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
AS 'SELECT public.unaccent(''public.unaccent''::regdictionary, $1)';

DROP INDEX IF EXISTS trgm_vehiculo_nombre;
DROP INDEX IF EXISTS trgm_vehiculo_apellido1;
DROP INDEX IF EXISTS trgm_vehiculo_apellido2;
DROP INDEX IF EXISTS trgm_vehiculo_matricula;

CREATE INDEX IF NOT EXISTS trgm_vehiculo_nombre
    ON dgt.vehiculo USING gin (f_unaccent(nombre) gin_trgm_ops);
CREATE INDEX IF NOT EXISTS trgm_vehiculo_apellido1
    ON dgt.vehiculo USING gin (f_unaccent(apellido1) gin_trgm_ops);
CREATE INDEX IF NOT EXISTS trgm_vehiculo_apellido2
    ON dgt.vehiculo USING gin (f_unaccent(apellido2) gin_trgm_ops);
CREATE INDEX IF NOT EXISTS trgm_vehiculo_matricula
    ON dgt.vehiculo USING gin (f_unaccent(matricula) gin_trgm_ops);
