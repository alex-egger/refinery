use super::*;

#[test]
fn the_packages_files_are_the_paths_their_lists_carry() {
	let listing =
		"sudo 1.9.16-2\n/usr/bin/sudo\n/usr/lib/libsudo.so\nbin 132-1\n/usr/bin/bash\n";
	let files = read_package_files(listing);
	assert!(files.contains("/usr/bin/sudo"));
	assert!(files.contains("/usr/lib/libsudo.so"));
	assert_eq!(files.len(), 3, "package header lines are not paths");
}
