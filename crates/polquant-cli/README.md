# polquant-cli

Terminal entry point for paper-mode demos, diagnostics, and local public-data
imports. It never connects to live trading venues or broker credentials.

Useful commands:

```bash
cargo run -p polquant-cli -- ingest sample
cargo run -p polquant-cli -- ingest stooq --symbols PKO,KGH --from 2024-01-01 --to 2024-01-31
cargo run -p polquant-cli -- ingest stooq --symbols PKO --from 2024-01-01 --to 2024-01-31 --map PKO=pko.pl
cargo run -p polquant-cli -- inspect instruments
cargo run -p polquant-cli -- inspect bars --symbol PKO
```
