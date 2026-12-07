//! Tests of the graphql-js port (`hive_federation_composition::graphql_core`), one test binary: the
//! differential tests against graphql-js 17.0.2 (`corpus.json` and `schema-corpus.json`, built by
//! `gen-corpus.mts` and `gen-schema-corpus.mts` in this directory), and the API checks beyond them.

mod differential;
mod robustness;
mod schema;
mod schema_differential;
mod visitor;
