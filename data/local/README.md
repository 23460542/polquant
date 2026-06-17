# Local Data Directory

This directory is mounted into the Docker server container at
`/var/lib/polquant`.

It is reserved for local-only development artifacts such as future DuckDB files
or Parquet exports. Nothing here is required for the current synthetic sample
workflow, and generated data should not be committed.

- `duckdb/`: optional local DuckDB database files
- `parquet/`: optional local Parquet datasets
