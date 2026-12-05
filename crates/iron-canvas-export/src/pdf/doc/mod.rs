//! Buffered two-pass PDF document builder.
//!
//! Callers register indirect objects in allocation order (1, 2, 3, ...);
//! `finish()` emits the PDF header, body with tracked byte offsets, the
//! cross-reference table, and the trailer in one pass. The two-pass
//! shape is forced by PDF's xref requirement: every entry is the byte
//! offset of its object, which is only known once every preceding
//! object has been serialised.

pub mod font;
pub mod object;
pub mod page;
pub mod stream;

pub use stream::ContentStream;

/// PDF 1.7 magic + a 4-byte binary marker so naive `file`/transport
/// heuristics tag the output as binary rather than text.
const PDF_HEADER: &[u8] = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n";

pub struct PdfDocument {
    /// Object number, generation, and body in allocation order.
    objects: Vec<(u32, u16, Vec<u8>)>,
}

impl Default for PdfDocument {
    fn default() -> Self {
        Self::new()
    }
}

impl PdfDocument {
    pub fn new() -> Self {
        Self {
            objects: Vec::new(),
        }
    }

    /// Add the next object. Use its number and generation in references to it.
    pub fn add_object(&mut self, num: u32, generation: u16, bytes: Vec<u8>) {
        self.objects.push((num, generation, bytes));
    }

    /// Add the root `/Catalog` object.
    pub fn add_catalog(&mut self, num: u32, pages_num: u32) {
        self.add_object(num, 0, object::catalog_object(pages_num));
    }

    /// Add the root `/Pages` object with one kid.
    pub fn add_pages(&mut self, num: u32, kid_num: u32) {
        self.add_object(num, 0, object::pages_object(kid_num));
    }

    /// Add a `/Page` object.
    pub fn add_page(
        &mut self,
        num: u32,
        parent_num: u32,
        contents_num: u32,
        resources_num: u32,
        width: u32,
        height: u32,
    ) {
        self.add_object(
            num,
            0,
            page::page_object(parent_num, contents_num, resources_num, width, height),
        );
    }

    /// Add a `/Resources` object with Helvetica faces and shadings.
    pub fn add_helvetica_resources(&mut self, num: u32, shadings: &[(String, String)]) {
        self.add_object(num, 0, font::resources_object_with_helvetica(shadings));
    }

    pub fn finish(self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(PDF_HEADER);

        let n = self.objects.len();
        // Object 1 is the catalog. Its trailer reference uses the same generation.
        let root_generation = self.objects.first().map_or(0, |obj| obj.1);
        let mut entries = Vec::with_capacity(n);
        for (num, generation, bytes) in self.objects {
            entries.push((out.len(), generation));
            out.extend_from_slice(format!("{num} {generation} obj\n").as_bytes());
            out.extend_from_slice(&bytes);
            if !bytes.ends_with(b"\n") {
                out.push(b'\n');
            }
            out.extend_from_slice(b"endobj\n");
        }

        let xref_offset = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", n + 1).as_bytes());
        // Object 0 is the head of the free list, generation 65535 by spec.
        out.extend_from_slice(b"0000000000 65535 f \n");
        for (offset, generation) in entries {
            out.extend_from_slice(format!("{offset:010} {generation:05} n \n").as_bytes());
        }

        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 {root_generation} R >>\n",
                n + 1
            )
            .as_bytes(),
        );
        out.extend_from_slice(format!("startxref\n{xref_offset}\n%%EOF").as_bytes());
        out
    }
}
