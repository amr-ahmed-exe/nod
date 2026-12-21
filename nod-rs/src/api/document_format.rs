const ZIP: &[u8] = b"PK\x03\x04";
const OLE: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
const PDF_MARKER: &[u8] = b"%PDF-";
const PDF_WINDOW: usize = 1024;

const KINDS: [(&str, &str); 4] = [
    (".pdf", "PDF"),
    (".docx", "Word"),
    (".xlsx", "Excel"),
    (".pptx", "PowerPoint"),
];

fn matches(extension: &str, bytes: &[u8]) -> bool {
    if extension == ".pdf" {
        let head = &bytes[..bytes.len().min(PDF_WINDOW + PDF_MARKER.len() - 1)];
        return head
            .windows(PDF_MARKER.len())
            .position(|window| window == PDF_MARKER)
            .is_some_and(|at| at < PDF_WINDOW);
    }
    bytes.starts_with(ZIP) || bytes.starts_with(OLE)
}

pub fn check(names: &[&str], bytes: &[u8]) -> Result<(), String> {
    for name in names {
        let lower = name.to_ascii_lowercase();
        let Some((extension, label)) = KINDS
            .iter()
            .find(|(extension, _)| lower.ends_with(extension))
        else {
            continue;
        };
        if !matches(extension, bytes) {
            let shown = name.rsplit('/').next().unwrap_or(name);
            return Err(format!(
                "{shown} is not a real {label} file: its content does not match the {extension} extension. Write the text with workspace_write to a path ending {extension} and Nod makes the finished file. If that is refused, offer a .docx instead."
            ));
        }
    }
    Ok(())
}
