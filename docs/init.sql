-- The statements the server runs once at a start, before it attaches the lake (--init, GLOSSDB_INIT).
-- This is the file of the image. It holds no secret: the secrets are in a folder or in the environment.
-- The order is DuckDB's, from "Securing DuckDB" (duckdb.org/docs/2.0/operations_manual/securing_duckdb/overview).

-- The secrets: persistent DuckDB secrets in a folder that is filled before the start and mounted read-only
-- (duckdb.org/docs/2.0/configuration/secrets_manager). Made with DuckDB's own shell:
--   duckdb -c "SET secret_directory = '<folder>';
--              CREATE PERSISTENT SECRET store (TYPE s3, KEY_ID '…', SECRET '…', SCOPE 's3://<bucket>/');
--              CREATE PERSISTENT SECRET (TYPE postgres, HOST '…', DATABASE '…', USER '…', PASSWORD '…');"
-- (a PostgreSQL secret without a name is the one a catalog in PostgreSQL connects with)
-- DuckDB reads a secret's file only where its owner alone may read it (mode 400 or 600, owned by the
-- server's user); the folder itself takes no writes.
SET secret_directory = '/secrets';
-- Where the platform gives environment variables and no folder, nothing is written here: the PostgreSQL
-- client reads PGHOST, PGUSER and PGPASSWORD itself for the ATTACH below, and a store's keys come from
-- the AWS variables through  CREATE SECRET (TYPE s3, PROVIDER credential_chain);  (LOAD aws first).
-- A caller reads no variable: the engine has no getenv, and closed it opens no file under /proc.

-- The extensions were installed when the image was built; a start downloads nothing.
SET extension_directories = ['/extensions'];
LOAD ducklake;
-- LOAD httpfs;    -- a lake in a store
-- LOAD postgres;  -- a catalog in PostgreSQL
-- LOAD spatial;   -- what the data of this deployment needs
SET autoload_known_extensions = false;
SET autoinstall_known_extensions = false;
SET allow_community_extensions = false;

-- Where a query larger than memory spills. The engine takes its memory limit and threads from the container;
-- the folder is on the container's own disk and is empty again after each query.
SET temp_directory = '/lake/.tmp';
-- SET max_temp_directory_size = '<what this size of container may use>';  -- default: 90% of the free disk

-- The secrets folder is opened at the first use of a secret: here, while it can be.
SELECT count(*) FROM duckdb_secrets();

-- The lake, attached here under the name the server uses, since a closed engine attaches no catalog in
-- PostgreSQL. A file without the closing lines below leaves this out and is started with --workspace, or
-- --catalog and --data.
ATTACH 'ducklake:/lake/catalog.ducklake' AS lake (DATA_PATH '/lake/warehouse/');
-- ATTACH 'ducklake:postgres:dbname=<name>' AS lake (DATA_PATH 's3://<bucket>/<lake>/');

-- What a call reaches: the places named here and nothing else. A store is named after its extension is loaded.
SET allowed_directories = ['/lake/'];
-- SET allowed_directories = ['s3://<bucket>/'];
SET enable_external_access = false;

-- Nothing above is changed by a call.
SET lock_configuration = true;
