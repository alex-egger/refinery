use super::*;

/// The first bytes of a PNG of `width` by `height`, which is where its size is kept.
fn png(width: u32, height: u32) -> Vec<u8> {
	let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
	bytes.extend_from_slice(&13u32.to_be_bytes());
	bytes.extend_from_slice(b"IHDR");
	bytes.extend_from_slice(&width.to_be_bytes());
	bytes.extend_from_slice(&height.to_be_bytes());
	bytes
}

#[test]
fn an_image_knows_its_kind_and_its_size() {
	assert_eq!(
		ClipboardImage::from_bytes(png(1100, 496))
			.unwrap()
			.describe(),
		"1100×496 png"
	);

	// A JPEG whose frame header comes after a comment segment.
	let mut jpeg = b"\xff\xd8\xff\xfe\x00\x04ab".to_vec();
	jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
	jpeg.extend_from_slice(&480u16.to_be_bytes());
	jpeg.extend_from_slice(&640u16.to_be_bytes());
	assert_eq!(
		ClipboardImage::from_bytes(jpeg).unwrap().describe(),
		"640×480 jpg"
	);

	// A GIF keeps its size as two little-endian pairs after the signature.
	let mut gif = b"GIF89a".to_vec();
	gif.extend_from_slice(&320u16.to_le_bytes());
	gif.extend_from_slice(&200u16.to_le_bytes());
	assert_eq!(
		ClipboardImage::from_bytes(gif).unwrap().describe(),
		"320×200 gif"
	);

	// A WebP with the extended header keeps each way as three bytes, one less than the size.
	let mut webp = b"RIFF\x00\x00\x00\x00WEBPVP8X\x00\x00\x00\x00".to_vec();
	webp.extend_from_slice(&[0x00; 4]); // flags, then three reserved bytes
	webp.extend_from_slice(&[0xFF, 0x03, 0x00]); // 1023, so 1024 wide
	webp.extend_from_slice(&[0xFF, 0x01, 0x00]); // 511, so 512 high
	assert_eq!(
		ClipboardImage::from_bytes(webp).unwrap().describe(),
		"1024×512 webp"
	);
}

#[test]
fn what_is_not_an_image_says_so() {
	assert!(
		ClipboardImage::from_bytes(Vec::new())
			.unwrap_err()
			.to_string()
			.contains("empty")
	);
	assert!(
		ClipboardImage::from_bytes(b"plain text".to_vec())
			.unwrap_err()
			.to_string()
			.contains("png, jpeg, gif and webp")
	);
	assert!(
		ClipboardImage::from_bytes(vec![0xFF; MAX_BYTES + 1])
			.unwrap_err()
			.to_string()
			.contains("more than the 12 MB")
	);
}

#[test]
fn the_image_goes_to_the_model_as_base64_of_its_kind() {
	let UserContent::Image(image) =
		ClipboardImage::from_bytes(png(1, 1)).unwrap().to_content()
	else {
		panic!("not an image");
	};
	assert_eq!(image.media_type, Some(ImageMediaType::PNG));
	assert_eq!(image.data, DocumentSourceKind::Base64(encode(&png(1, 1))));
}
