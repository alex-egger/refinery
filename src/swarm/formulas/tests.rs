use super::*;
use crate::swarm::convoy::validate_convoy_specs;

#[test]
fn all_builtin_formulas_produce_valid_acyclic_convoys() {
	let targets = vec!["src/a.rs".to_string(), "src/b.rs".to_string()];
	for desc in BUILTIN_FORMULAS {
		let specs =
			instantiate_formula(desc.name, "test objective", &targets, Some("smoke".into()))
				.unwrap();
		validate_convoy_specs(&specs).expect(desc.name);
	}
}
