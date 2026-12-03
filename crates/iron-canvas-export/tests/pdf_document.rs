#![cfg(feature = "pdf")]

use iron_canvas_export::PdfDocument;

fn document() -> Vec<u8> {
    let mut doc = PdfDocument::new();
    doc.add_object(1, 12, b"<< /Type /Catalog /Pages 2 1 R >>".to_vec());
    doc.add_object(2, 1, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec());
    doc.add_object(
        3,
        0,
        b"<< /Type /Page /Parent 2 1 R /MediaBox [0 0 40 20] /Resources << >> >>".to_vec(),
    );
    doc.finish()
}

#[test]
fn cross_reference_entries_match_object_headers() {
    let pdf = document();
    let xref = pdf.windows(5).position(|bytes| bytes == b"xref\n").unwrap();
    let mut lines = std::str::from_utf8(&pdf[xref..]).unwrap().lines();
    assert_eq!(lines.next(), Some("xref"));
    assert_eq!(lines.next(), Some("0 4"));
    assert_eq!(lines.next(), Some("0000000000 65535 f "));
    for (number, generation) in [(1, 12), (2, 1), (3, 0)] {
        let header = format!("{number} {generation} obj\n");
        let offset = pdf
            .windows(header.len())
            .position(|bytes| bytes == header.as_bytes())
            .expect("object header");
        let entry = format!("{offset:010} {generation:05} n ");
        assert_eq!(lines.next(), Some(entry.as_str()));
    }
}

#[test]
fn trailer_references_the_catalog_generation() {
    let pdf = document();
    let text = String::from_utf8_lossy(&pdf);
    let (_, trailer) = text.split_once("trailer\n").unwrap();
    assert!(trailer.contains("/Root 1 12 R"));
}
