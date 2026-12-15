-- What a deployment starts with: the file of the image (--init, GLOSSDB_INIT). This one is for a catalog in
-- PostgreSQL and files in a store that speaks S3: R2, S3, Google Cloud Storage, SeaweedFS.
-- Each name in braces is a variable of the environment. The server puts its value there as a SQL string, so it
-- stands without quotes. A start stops where one is not set, and names it. No value is in this file.

-- The extensions are in the image (Dockerfile, EXTENSIONS). One that the data needs is loaded here.
LOAD ducklake;
LOAD postgres;
LOAD httpfs;

CREATE SECRET (TYPE postgres, HOST ${POSTGRES_HOST}, DATABASE ${POSTGRES_DATABASE},
               USER ${POSTGRES_USER}, PASSWORD ${POSTGRES_PASSWORD});
CREATE SECRET (TYPE s3, ENDPOINT ${S3_ENDPOINT}, REGION ${S3_REGION}, URL_STYLE 'path',
               KEY_ID ${S3_KEY_ID}, SECRET ${S3_SECRET});

ATTACH 'ducklake:postgres:' AS lake (DATA_PATH 's3://' || ${S3_BUCKET} || '/');

-- From here a call reaches the bucket and nothing else, and cannot change that ("Securing DuckDB", DuckDB's guide).
SET allowed_directories = ['s3://' || ${S3_BUCKET} || '/'];
-- The certificate authorities of the image: without them no HTTPS connection to the store can be checked.
SET allowed_paths = ['/etc/ssl/certs/ca-certificates.crt'];
SET enable_external_access = false;
SET lock_configuration = true;
