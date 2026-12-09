use super::super::tests::{
	HULLS, Scratch, YARDS, add, in_workspace, kept_store, workbook, write,
};
use super::*;
use refinery_base::zip::pack;
use refinery_memory::{Origin, TAKEN};

const DOCUMENT: &str = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
<w:p><w:r><w:t>The budget requests twelve hulls.</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">A second </w:t></w:r><w:r><w:t>paragraph.</w:t></w:r></w:p>
<w:p><w:r><w:t/></w:r></w:p></w:body></w:document>"#;

const SLIDE: &str = r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:sp><txBody><a:p><a:r><a:t>Twelve hulls</a:t></a:r></a:p><a:p><a:r><a:t>in the plan</a:t></a:r><a:r><a:t> for 2027</a:t></a:r></a:p></txBody></p:sp></p:spTree></p:cSld></p:sld>"#;

#[tokio::test]
#[allow(
	clippy::await_holding_lock,
	reason = "serializes test access to the one installed file"
)]
async fn each_kind_of_file_is_kept_in_its_own_units() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	let scratch = Scratch::new("add");
	let (book, ..) = super::super::super::pdf::render_text_pdf(
		&format!("Hello PDF\n{}", "line\n".repeat(55)),
		"Round trip",
	)
	.unwrap();
	write(&scratch, "docs/budget.pdf", &book);
	write(
		&scratch,
		"docs/plan.docx",
		&pack(&[("word/document.xml", DOCUMENT.as_bytes(), false)]),
	);
	let changed_slide = SLIDE.replace("Twelve", "Fifteen");
	write(
		&scratch,
		"slides.pptx",
		&pack(&[
			("ppt/slides/slide2.xml", changed_slide.as_bytes(), false),
			("ppt/presentation.xml", b"<p/>", false),
			("ppt/slides/slide1.xml", SLIDE.as_bytes(), false),
		]),
	);
	write(
		&scratch,
		"tables/hulls.xlsx",
		&workbook(&[("Hulls", HULLS), ("Yards", YARDS)]),
	);
	let notes = "First paragraph.\n\nSecond paragraph.\n".repeat(60);
	write(&scratch, "notes.md", notes.as_bytes());
	write(&scratch, "image.png", b"\x89PNG");

	let store = kept_store().await;
	in_workspace(&scratch, async {
			let store = store.as_ref();
			let said = match add_in(&add("image.png"), store).await {
				Ok(kept) => panic!("the call was followed: {kept}"),
				Err(error) => error.to_string(),
			};
			assert!(said.contains("the library takes a pdf, docx, pptx, xlsx, txt or md file"), "{said}");
			assert!(
				add_in(&add("missing.pdf"), store).await.unwrap_err().to_string().contains("is not a file")
			);
			// An Office file of another kind says so.
			write(&scratch, "docs/wrong.docx", &pack(&[("content.xml", b"<x/>", false)]));
			assert!(
				add_in(&add("docs/wrong.docx"), store).await.unwrap_err().to_string().contains("has no word/document.xml")
			);

			assert_eq!(
				add_in(&add("docs/budget.pdf"), store).await.unwrap(),
				"library_add: [S1] budget · docs/budget.pdf · pdf · 2 page(s) · cite it as [S1]\n"
			);
			assert_eq!(
				add_in(&add("docs/plan.docx"), store).await.unwrap(),
				"library_add: [S2] plan · docs/plan.docx · docx · 2 paragraph(s) in 1 block(s) · cite it as [S2]\n"
			);
			assert_eq!(
				add_in(&add("slides.pptx"), store).await.unwrap(),
				"library_add: [S3] slides · slides.pptx · pptx · 2 slide(s) · cite it as [S3]\n"
			);
			assert_eq!(
				add_in(&add("tables/hulls.xlsx"), store).await.unwrap(),
				"library_add: [S4] hulls · tables/hulls.xlsx · xlsx · 2 sheet(s), a row a line, the cells apart with tabs · cite it as [S4]\n"
			);
			assert_eq!(
				add_in(&add("notes.md"), store).await.unwrap(),
				"library_add: [S5] notes · notes.md · text · 1 block(s) · cite it as [S5]\n"
			);
			// The same file again is the same source.
			assert_eq!(
				add_in(&add("docs/budget.pdf"), store).await.unwrap(),
				"library_add: [S1] budget · docs/budget.pdf · pdf · already kept as it is\n"
			);
			// A file that changed is kept again, beside the first.
			write(&scratch, "docs/plan.docx", &pack(&[("word/document.xml", DOCUMENT.replace("twelve", "fifteen").as_bytes(), false)]));
			assert_eq!(
				add_in(&add("docs/plan.docx"), store).await.unwrap(),
				"library_add: [S6] plan · docs/plan.docx · docx · 2 paragraph(s) in 1 block(s) · cite it as [S6]\n"
			);

			// What each kept.
			let slides = store.by_id(3).await.unwrap().unwrap();
			assert_eq!(slides.units[0].label, "slide 1");
			assert_eq!(slides.units[0].text, "Twelve hulls\nin the plan for 2027");
			assert_eq!(slides.units[1].text, "Fifteen hulls\nin the plan for 2027");
			assert_eq!(slides.source.origin, Origin::Library);
			assert_eq!(slides.source.path, "slides.pptx");
			let book = store.by_id(4).await.unwrap().unwrap();
			assert_eq!(book.units[0].label, "sheet 1");
			assert_eq!(book.units[0].text, "[Hulls]\nHull\tCost\tNote\nDDG-1000\t4400000000\t12.5\n\nFFG-62\t1.1\n");
			assert_eq!(book.units[1].text, "[Yards]\nYard\nBath\n");
			let note = store.by_id(5).await.unwrap().unwrap();
			assert_eq!(note.units[0].text.chars().count(), notes.trim().chars().count());
		})
		.await;
	refinery_memory::reset_for_tests();
}
