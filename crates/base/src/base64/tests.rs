use super::*;

#[test]
fn encoding_is_the_standard_one_with_padding() {
	assert_eq!(encode(b""), "");
	assert_eq!(encode(b"f"), "Zg==");
	assert_eq!(encode(b"fo"), "Zm8=");
	assert_eq!(encode(b"foo"), "Zm9v");
	assert_eq!(encode(b"foob"), "Zm9vYg==");
	assert_eq!(encode(b"fooba"), "Zm9vYmE=");
	assert_eq!(encode(b"foobar"), "Zm9vYmFy");
}

#[test]
fn decoding_takes_what_apis_write_and_refuses_what_is_not_base64() {
	assert_eq!(decode("Zm9vYmFy").unwrap(), b"foobar");
	assert_eq!(decode("Zm9vYg==").unwrap(), b"foob");
	assert_eq!(decode("Zm9v\nYg==\n").unwrap(), b"foob");
	assert_eq!(decode("Zm9vYg").unwrap(), b"foob", "padding left off");
	assert_eq!(decode("_w").unwrap(), [0xFF], "the url-safe alphabet");
	assert_eq!(decode("").unwrap(), b"");
	assert_eq!(
		decode(&encode(&[0u8, 1, 2, 253, 254, 255])).unwrap(),
		[0u8, 1, 2, 253, 254, 255]
	);
	assert!(decode("Zm9v!").is_err());
	assert!(decode("Z").is_err());
}
