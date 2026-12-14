-- The statements the server runs once at a start, before it attaches the lake (--init, GLOSSDB_INIT).
-- This is the file of the image. It holds no secret: it says where the secrets are.

-- The secrets of this deployment: files in a folder that is filled before the start and mounted read-only.
-- Made with the engine's own shell of the same release:
--   duckdb -c "SET secret_directory = '<folder>';
--              CREATE PERSISTENT SECRET store (TYPE s3, KEY_ID '…', SECRET '…', SCOPE 's3://<bucket>/');
--              CREATE PERSISTENT SECRET catalog (TYPE postgres, HOST '…', DATABASE '…', USER '…', PASSWORD '…');"
SET secret_directory = '/secrets';

-- The extensions were installed when the image was built; a start downloads nothing.
SET extension_directories = ['/extensions'];
SET autoinstall_known_extensions = false;
LOAD ducklake;
-- LOAD httpfs;    -- a lake in a store: --data s3://<bucket>/<lake>/
-- LOAD postgres;  -- a catalog in PostgreSQL: --catalog postgres:dbname=<name>
-- LOAD spatial;   -- what the data of this deployment needs

-- What a call may reach. Without these lines a call reads and writes whatever the server's user can: any
-- file, the folder of secrets (a secret is stored as plain bytes), the web. With them it reaches the places
-- named and nothing else, and no call can undo it. A closed engine loads no extension and opens no folder of
-- secrets any more: so every LOAD stands above, and the secrets are read here first.
-- SELECT count(*) FROM duckdb_secrets();
-- SET allowed_directories = ['/lake/', '<where files are delivered>/', 's3://<bucket>/'];
-- SET allowed_paths = ['/etc/ssl/certs/ca-certificates.crt'];
-- SET enable_external_access = false;
