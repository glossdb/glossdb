-- What a deployment starts with: the file of the image (--init, GLOSSDB_INIT). This one is for a catalog in
-- PostgreSQL and files in Cloudflare R2. Another store is another secret and another address; see README.
-- Each name in braces is a variable of the environment. The server puts its value there as a SQL string, so it
-- stands without quotes. A start stops where one is not set, and names it. No value is in this file.

-- The extensions are in the image (Dockerfile, EXTENSIONS). One that the data needs is loaded here.
LOAD ducklake;
LOAD postgres;
LOAD httpfs;

CREATE SECRET (TYPE postgres, HOST ${POSTGRES_HOST}, DATABASE ${POSTGRES_DATABASE},
               USER ${POSTGRES_USER}, PASSWORD ${POSTGRES_PASSWORD});
CREATE SECRET (TYPE r2, ACCOUNT_ID ${R2_ACCOUNT_ID}, KEY_ID ${R2_KEY_ID}, SECRET ${R2_SECRET});

ATTACH 'ducklake:postgres:' AS lake (DATA_PATH 'r2://' || ${R2_BUCKET_NAME} || '/');

-- From here a call reaches the bucket and nothing else, and cannot change that ("Securing DuckDB", DuckDB's guide).
SET allowed_directories = ['r2://' || ${R2_BUCKET_NAME} || '/'];
-- The certificate authorities of the image: without them no HTTPS connection to the store can be checked.
SET allowed_paths = ['/etc/ssl/certs/ca-certificates.crt'];
SET enable_external_access = false;
SET lock_configuration = true;
