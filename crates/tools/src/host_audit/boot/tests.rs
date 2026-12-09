use super::*;

#[test]
fn module_lists_are_read_one_name_a_line() {
	let text = "nvidia_drm 122880 1 - Live 0x0000000000000000\n\
			nvidia 6266880 2 nvidia_drm,- Live 0x0000000000000000\n\
			btrfs 1941504 0 - Live 0x0000000000000000\n";
	assert_eq!(loaded_modules(text), ["nvidia_drm", "nvidia", "btrfs"]);
	assert!(loaded_modules("").is_empty());
}
