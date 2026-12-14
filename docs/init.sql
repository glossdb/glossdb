-- The statements the server runs once at a start, before it attaches the lake (--init, GLOSSDB_INIT).
-- This is the file of the image. It holds no secret and no place of a deployment: both are variables of the
-- environment, each a DuckDB variable while this file runs (getvariable('<NAME>')) and gone after it.
-- The order is DuckDB's, from "Securing DuckDB" (duckdb.org/docs/2.0/operations_manual/securing_duckdb/overview).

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

-- The secrets, from the environment: DuckDB secrets, shown to a caller without their values.
-- CREATE SECRET (TYPE postgres, HOST getvariable('POSTGRES_HOST'), DATABASE getvariable('POSTGRES_DATABASE'),
--                USER getvariable('POSTGRES_USER'), PASSWORD getvariable('POSTGRES_PASSWORD'));
-- CREATE SECRET (TYPE r2, KEY_ID getvariable('R2_KEY_ID'), SECRET getvariable('R2_SECRET'),
--                ACCOUNT_ID getvariable('R2_ACCOUNT_ID'));

-- The lake, attached here under the name the server uses, since a closed engine attaches no catalog in
-- PostgreSQL. A file without the closing lines below leaves this out and is started with --workspace, or
-- --catalog and --data.
ATTACH 'ducklake:/lake/catalog.ducklake' AS lake (DATA_PATH '/lake/warehouse/');
-- ATTACH 'ducklake:postgres:' AS lake (DATA_PATH 'r2://' || getvariable('R2_BUCKET') || '/');

-- What a call reaches: the places named here and nothing else. A store is named after its extension is loaded.
SET allowed_directories = ['/lake/'];
-- SET allowed_directories = ['r2://' || getvariable('R2_BUCKET') || '/', '/lake/'];
SET enable_external_access = false;

-- Nothing above is changed by a call.
SET lock_configuration = true;
