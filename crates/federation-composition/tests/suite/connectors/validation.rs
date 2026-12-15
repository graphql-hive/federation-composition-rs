use hive_federation_composition::{compose_services, ServiceDefinition};
use std::fs::{read_dir, read_to_string};
use std::path::Path;

#[test]
fn rover_2_14_1_validation_codes() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/connectors/validation");
    let mut failures = Vec::new();
    let mut checked = 0;
    for group in read_dir(dir).unwrap() {
        let path = group.unwrap().path();
        if !path.is_dir() {
            assert_ne!(
                path.extension().and_then(|s| s.to_str()),
                Some("graphql"),
                "run capture.mts for {path:?}"
            );
            continue;
        }
        for case in read_dir(path).unwrap() {
            let path = case.unwrap().path();
            if path.extension().and_then(|s| s.to_str()) != Some("graphql") {
                continue;
            }
            let name = path.file_stem().unwrap().to_str().unwrap();
            let sdl = read_to_string(&path).unwrap();
            let line = sdl.lines().next().unwrap().strip_prefix("# rover 2.14.1: ").unwrap();
            let rover: Vec<&str> = serde_json::from_str(line).unwrap();
            let expected = match name {
                // rover failed internally during expansion, not a validation outcome
                "key_marks_seen" | "typename_oneof" => {
                    assert_eq!(rover, ["INTERNAL_ERROR"]);
                    vec!["SATISFIABILITY_ERROR"]
                }
                "batch_null"
                | "entity_null"
                | "id_null"
                | "oneof_two_bad"
                | "type_conn_scalar_sel_v0_3"
                | "typeconn_lit_v0_3"
                | "typeconn_lit_v0_4" => {
                    assert_eq!(rover, ["INTERNAL_ERROR"]);
                    vec![]
                }
                // rover silently upgrades federation. hive requires a compatible declared version.
                "below_minimum_federation_v0_1"
                | "below_minimum_federation_v0_2"
                | "below_minimum_federation_v0_3"
                | "below_minimum_federation_v0_4" => {
                    assert!(rover.is_empty());
                    vec!["INVALID_LINK_DIRECTIVE_USAGE"]
                }
                _ => rover,
            };
            let result = compose_services(&[ServiceDefinition::new("s", sdl.as_str())]).unwrap();
            let errors = result.errors().unwrap_or_default();
            let codes: Vec<_> = errors.iter().map(|e| e.code().unwrap()).collect();
            if expected != codes {
                failures.push(format!("{name}: expected {expected:?}, got {codes:?}: {errors:?}"));
            }
            checked += 1;
        }
    }
    assert!(checked > 0);
    assert!(
        failures.is_empty(),
        "{} of {checked} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
