//! The zip container DOCX and XLSX files are.

use std::io::Write;

use zip::write::SimpleFileOptions;

/// Packs `(name, text)` parts into a deflated zip, in order.
pub fn pack(parts: &[(&str, String)]) -> Result<Vec<u8>, String> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        // A fixed date keeps output identical from run to run.
        .last_modified_time(zip::DateTime::default());
    for (name, text) in parts {
        zip.start_file(*name, options).map_err(|e| e.to_string())?;
        zip.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    let cursor = zip.finish().map_err(|e| e.to_string())?;
    Ok(cursor.into_inner())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Read;

    /// Every part of a zip, as text.
    pub fn read_zip(bytes: &[u8]) -> Vec<(String, String)> {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        (0..archive.len())
            .map(|i| {
                let mut file = archive.by_index(i).unwrap();
                let mut text = String::new();
                file.read_to_string(&mut text).unwrap();
                (file.name().to_owned(), text)
            })
            .collect()
    }

    pub fn well_formed(text: &str) -> Result<(), String> {
        roxmltree::Document::parse(text).map(|_| ()).map_err(|e| e.to_string())
    }

    #[test]
    fn packs_and_reads_back() {
        let bytes = super::pack(&[("a.xml", "<a/>".into()), ("b/c.xml", "<c>é</c>".into())]).unwrap();
        let parts = read_zip(&bytes);
        assert_eq!(parts, vec![("a.xml".into(), "<a/>".into()), ("b/c.xml".into(), "<c>é</c>".into())]);
    }
}
